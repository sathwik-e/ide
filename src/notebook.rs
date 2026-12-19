//! Running Jupyter notebooks: a small Python kernel (one process per
//! notebook, globals kept between cells) and the notebook-format work of
//! reading cells and writing their outputs back.

use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{Arc, Mutex},
};

use serde_json::{Value, json};

/// The kernel: reads one JSON request per line, runs the code in shared
/// globals, answers one JSON line. Output goes to the real stdout only as
/// answers.
const DRIVER: &str = r#"
import sys, io, json, ast, base64, traceback, contextlib, os
out_channel = sys.stdout
g = {"__name__": "__main__"}
def figures():
    plt = sys.modules.get("matplotlib.pyplot")
    if not plt:
        return []
    images = []
    for n in plt.get_fignums():
        b = io.BytesIO()
        plt.figure(n).savefig(b, format="png", bbox_inches="tight")
        images.append(base64.b64encode(b.getvalue()).decode())
    plt.close("all")
    return images
def run(code):
    out, err = io.StringIO(), io.StringIO()
    result, error, images = None, None, []
    try:
        tree = ast.parse(code, "<cell>", "exec")
        last = None
        if tree.body and isinstance(tree.body[-1], ast.Expr):
            last = ast.Expression(tree.body.pop().value)
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            exec(compile(tree, "<cell>", "exec"), g)
            if last is not None:
                value = eval(compile(last, "<cell>", "eval"), g)
                if value is not None:
                    g["_"] = value
                    result = repr(value)
            images = figures()
    except BaseException as e:
        lines = traceback.format_exception(type(e), e, e.__traceback__)
        lines = [l for l in lines if 'File "<string>"' not in l]
        error = {"ename": type(e).__name__, "evalue": str(e), "traceback": [l.rstrip("\n") for l in lines]}
    return {"stdout": out.getvalue(), "stderr": err.getvalue(), "result": result, "images": images, "error": error}
sys.stdin = io.TextIOWrapper(sys.stdin.buffer, encoding="utf-8")
for line in sys.stdin:
    req = json.loads(line)
    saved = sys.stdin
    sys.stdin = io.StringIO("")
    answer = run(req["code"])
    sys.stdin = saved
    out_channel.write(json.dumps(answer) + "\n")
    out_channel.flush()
"#;

/// What a cell printed and returned.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct CellResult {
    pub stdout: String,
    pub stderr: String,
    pub result: Option<String>,
    pub images: Vec<String>,
    pub error: Option<(String, String, Vec<String>)>,
}

impl CellResult {
    pub fn from_json(v: &Value) -> Self {
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        Self {
            stdout: s("stdout"),
            stderr: s("stderr"),
            result: v.get("result").and_then(|x| x.as_str()).map(str::to_string),
            images: v.get("images").and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|i| i.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            error: v.get("error").filter(|e| !e.is_null()).map(|e| {
                let s = |k: &str| e.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
                let tb = e.get("traceback").and_then(|t| t.as_array()).map(|a| a.iter().filter_map(|l| l.as_str().map(str::to_string)).collect()).unwrap_or_default();
                (s("ename"), s("evalue"), tb)
            }),
        }
    }

    pub fn failed(&self) -> bool {
        self.error.is_some()
    }
}

/// A Python process running one notebook's cells.
pub struct Kernel {
    child: Child,
    io: Arc<Mutex<(ChildStdin, BufReader<ChildStdout>)>>,
}

impl Kernel {
    /// The Python for a notebook: the project's virtual environment if it
    /// has one, else `python3`.
    pub fn python(root: Option<&Path>, notebook: &Path) -> PathBuf {
        let mut dirs: Vec<PathBuf> = notebook.ancestors().skip(1).map(Path::to_path_buf).collect();
        if let Some(r) = root {
            dirs.push(r.to_path_buf());
        }
        for d in dirs {
            for venv in [".venv", "venv", "env"] {
                let py = d.join(venv).join("bin").join("python3");
                if py.is_file() {
                    return py;
                }
            }
            if root.is_some_and(|r| d == r) {
                break;
            }
        }
        PathBuf::from("python3")
    }

    pub fn start(python: &Path, cwd: &Path) -> std::io::Result<Self> {
        let mut child = Command::new(python)
            .args(["-u", "-c", DRIVER])
            .current_dir(cwd)
            .env("MPLBACKEND", "Agg")
            .env("PYTHONIOENCODING", "utf-8")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdin = child.stdin.take().ok_or_else(|| std::io::Error::other("no stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| std::io::Error::other("no stdout"))?;
        Ok(Self { child, io: Arc::new(Mutex::new((stdin, BufReader::new(stdout)))) })
    }

    /// A handle that runs code; blocking, so call it off the main thread.
    pub fn runner(&self) -> Runner {
        Runner(self.io.clone())
    }

    /// Stop the running cell (it ends with KeyboardInterrupt).
    pub fn interrupt(&self) {
        unsafe {
            libc::kill(self.child.id() as i32, libc::SIGINT);
        }
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Kernel {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Clone)]
pub struct Runner(Arc<Mutex<(ChildStdin, BufReader<ChildStdout>)>>);

impl Runner {
    pub fn run(&self, code: &str) -> Result<CellResult, String> {
        let mut io = self.0.lock().map_err(|_| "the kernel is busy".to_string())?;
        let line = json!({ "code": prepare(code) }).to_string();
        io.0.write_all(line.as_bytes()).and_then(|_| io.0.write_all(b"\n")).and_then(|_| io.0.flush()).map_err(|_| "the kernel stopped".to_string())?;
        let mut answer = String::new();
        match io.1.read_line(&mut answer) {
            Ok(0) | Err(_) => Err("the kernel stopped".into()),
            Ok(_) => serde_json::from_str::<Value>(&answer).map(|v| CellResult::from_json(&v)).map_err(|_| "the kernel sent something unreadable".into()),
        }
    }
}

/// Notebook shorthand the plain kernel doesn't know: `%magics` are left
/// out, `!command` runs in a shell.
pub fn prepare(code: &str) -> String {
    code.lines()
        .map(|l| {
            let t = l.trim_start();
            let pad = &l[..l.len() - t.len()];
            if t.starts_with('%') {
                format!("{pad}pass  # {t}")
            } else if let Some(cmd) = t.strip_prefix('!') {
                format!("{pad}__import__('subprocess').run({cmd:?}, shell=True)")
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A cell's source, joined.
pub fn joined(v: &Value) -> String {
    match v {
        Value::Array(a) => a.iter().filter_map(|x| x.as_str()).collect(),
        Value::String(s) => s.clone(),
        _ => String::new(),
    }
}

/// The notebook's language (from its metadata), lowercased.
pub fn language(nb: &Value) -> String {
    nb.pointer("/metadata/kernelspec/language")
        .or_else(|| nb.pointer("/metadata/language_info/name"))
        .and_then(|v| v.as_str())
        .unwrap_or("python")
        .to_lowercase()
}

/// Indices of the code cells, in order.
pub fn code_cells(nb: &Value) -> Vec<usize> {
    nb.get("cells")
        .and_then(|c| c.as_array())
        .map(|cells| cells.iter().enumerate().filter(|(_, c)| c.get("cell_type").and_then(|t| t.as_str()) == Some("code")).map(|(i, _)| i).collect())
        .unwrap_or_default()
}

pub fn source(nb: &Value, cell: usize) -> Option<String> {
    nb.get("cells")?.get(cell).map(|c| joined(c.get("source").unwrap_or(&Value::Null)))
}

/// Split text into notebook lines (each keeps its newline).
fn nb_lines(text: &str) -> Value {
    Value::Array(text.split_inclusive('\n').map(|l| Value::String(l.to_string())).collect())
}

/// Write a cell's result into the notebook as nbformat outputs.
pub fn set_outputs(nb: &mut Value, cell: usize, count: u64, r: &CellResult) {
    let Some(c) = nb.get_mut("cells").and_then(|c| c.get_mut(cell)) else { return };
    let mut outputs = Vec::new();
    if !r.stdout.is_empty() {
        outputs.push(json!({ "output_type": "stream", "name": "stdout", "text": nb_lines(&r.stdout) }));
    }
    if !r.stderr.is_empty() {
        outputs.push(json!({ "output_type": "stream", "name": "stderr", "text": nb_lines(&r.stderr) }));
    }
    for png in &r.images {
        outputs.push(json!({ "output_type": "display_data", "data": { "image/png": png, "text/plain": ["<Figure>"] }, "metadata": {} }));
    }
    if let Some(v) = &r.result {
        outputs.push(json!({ "output_type": "execute_result", "execution_count": count, "data": { "text/plain": nb_lines(v) }, "metadata": {} }));
    }
    if let Some((ename, evalue, tb)) = &r.error {
        outputs.push(json!({ "output_type": "error", "ename": ename, "evalue": evalue, "traceback": tb }));
    }
    c["outputs"] = Value::Array(outputs);
    c["execution_count"] = json!(count);
}

/// Remove every output and execution count.
pub fn clear_outputs(nb: &mut Value) {
    if let Some(cells) = nb.get_mut("cells").and_then(|c| c.as_array_mut()) {
        for c in cells.iter_mut().filter(|c| c.get("cell_type").and_then(|t| t.as_str()) == Some("code")) {
            c["outputs"] = json!([]);
            c["execution_count"] = Value::Null;
        }
    }
}

/// Save a notebook the way Jupyter does: one-space indent, newline at
/// the end.
pub fn save(path: &Path, nb: &Value) -> std::io::Result<()> {
    let mut buf = Vec::new();
    let fmt = serde_json::ser::PrettyFormatter::with_indent(b" ");
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, fmt);
    serde::Serialize::serialize(nb, &mut ser).map_err(std::io::Error::other)?;
    buf.push(b'\n');
    // Through a temporary file, so a crash never leaves half a notebook.
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.saving-{}", std::process::id()));
    let result = std::fs::write(&tmp, &buf).and_then(|_| {
        if let Ok(meta) = std::fs::metadata(path) {
            let _ = std::fs::set_permissions(&tmp, meta.permissions());
        }
        std::fs::rename(&tmp, path)
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Cells the notebook page asked to run (its ▶ links), as (notebook, cell).
static REQUESTS: Mutex<Vec<(PathBuf, usize)>> = Mutex::new(Vec::new());

pub fn request(path: PathBuf, cell: usize) {
    if let Ok(mut q) = REQUESTS.lock() {
        q.push((path, cell));
    }
}

pub fn take_requests() -> Vec<(PathBuf, usize)> {
    REQUESTS.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn magics_and_shell_lines() {
        assert_eq!(prepare("%matplotlib inline\nx = 1"), "pass  # %matplotlib inline\nx = 1");
        assert_eq!(prepare("if 1:\n    !ls -la"), "if 1:\n    __import__('subprocess').run(\"ls -la\", shell=True)");
    }

    #[core::prelude::v1::test]
    fn outputs_in_notebook_format() {
        let mut nb = json!({ "cells": [
            { "cell_type": "markdown", "source": ["# T"] },
            { "cell_type": "code", "source": ["print(1)\n", "2"], "outputs": [], "execution_count": null }
        ] });
        assert_eq!(code_cells(&nb), vec![1]);
        assert_eq!(source(&nb, 1).as_deref(), Some("print(1)\n2"));
        let r = CellResult { stdout: "1\n".into(), result: Some("2".into()), ..Default::default() };
        set_outputs(&mut nb, 1, 3, &r);
        let c = &nb["cells"][1];
        assert_eq!(c["execution_count"], 3);
        assert_eq!(c["outputs"][0]["name"], "stdout");
        assert_eq!(c["outputs"][0]["text"], json!(["1\n"]));
        assert_eq!(c["outputs"][1]["output_type"], "execute_result");
        assert_eq!(c["outputs"][1]["data"]["text/plain"], json!(["2"]));
        clear_outputs(&mut nb);
        assert_eq!(nb["cells"][1]["outputs"], json!([]));
        assert!(nb["cells"][1]["execution_count"].is_null());
    }

    #[core::prelude::v1::test]
    fn reads_kernel_answers() {
        let v = json!({ "stdout": "", "stderr": "", "result": null, "images": [], "error": { "ename": "ZeroDivisionError", "evalue": "division by zero", "traceback": ["Traceback", "ZeroDivisionError: division by zero"] } });
        let r = CellResult::from_json(&v);
        assert!(r.failed());
        assert_eq!(r.error.as_ref().unwrap().0, "ZeroDivisionError");
    }

    #[core::prelude::v1::test]
    #[ignore = "needs python3"]
    fn kernel_keeps_state_between_cells() {
        let dir = std::env::temp_dir();
        let k = Kernel::start(Path::new("python3"), &dir).unwrap();
        let run = k.runner();
        assert_eq!(run.run("x = 20").unwrap(), CellResult::default());
        let r = run.run("print('hi')\nx * 2").unwrap();
        assert_eq!((r.stdout.as_str(), r.result.as_deref()), ("hi\n", Some("40")));
        assert!(run.run("1/0").unwrap().failed());
    }
}
