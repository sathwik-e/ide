//! The real thing: download a language's tools, then run, complete, format
//! and debug a starter project with them. `script/try-kits.sh` runs these on
//! a Mac with its own tools hidden, one process for each kit and step.
use crate::dap::{self, Incoming};
use crate::debug::{self, Adapter};
use crate::kits::{self, Kit};
use crate::lsp::{self, Document, LspClient, ServerEvent};
use crate::runner::RunPlan;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The kit and the folder for its projects, if this step was asked for.
fn asked(step: &str) -> Option<(&'static Kit, PathBuf)> {
    if std::env::var("QSTAR_REAL_STEP").ok()? != step {
        return None;
    }
    let id = std::env::var("QSTAR_REAL_KIT").expect("QSTAR_REAL_KIT names a kit");
    assert!(std::env::var_os("QSTAR_CONFIG_DIR").is_some(), "never with your own settings");
    let kit = kits::all().find(|k| k.id == id).expect("a kit this computer can have");
    let dir = std::env::temp_dir().join(format!("My {id} project"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Some((kit, lsp::real_path(dir)))
}

/// Where `tool` is, unless that's macOS's stand-in for it.
fn mine(tool: &'static str) -> Option<PathBuf> {
    let find = |t: &str| crate::formatter::find_tool(t);
    crate::runner::missing_tool(tool, Path::new("a"), find).map_or(find(tool), |_| None)
}

/// What went wrong is collected, so one failure doesn't hide the next.
#[derive(Default)]
struct Report(Vec<String>);

impl Report {
    fn check(&mut self, what: &str, started: Instant, result: Result<String, String>) {
        let took = started.elapsed().as_secs_f32();
        match result {
            Ok(note) => println!("  ok    {took:6.1} s  {what}{}{note}", if note.is_empty() { "" } else { ": " }),
            Err(e) => {
                println!("  FAIL  {took:6.1} s  {what}: {e}");
                self.0.push(format!("{what}: {e}"));
            }
        }
    }

    fn end(self) {
        assert!(self.0.is_empty(), "{} failed:\n{}", self.0.len(), self.0.join("\n"));
    }
}

#[core::prelude::v1::test]
#[ignore = "downloads a language's tools: see script/try-kits.sh"]
fn install() {
    let Some((kit, _)) = asked("install") else { return };
    println!("{}: {} MB", kit.name, kit.size() / 1_000_000);
    // Your own tools would make every later check pass without the kit's.
    for tool in kit.tools {
        let found = mine(tool);
        assert!(kit.id == "c" || found.as_ref().is_none_or(|p| p.starts_with(kits::root())), "this computer's own {tool} isn't hidden: {found:?}");
    }
    assert!(!kit.installed(), "it's there already");
    if kit.removable() {
        println!("  carrying on with a set-up that didn't finish");
    }
    let started = Instant::now();
    let job = kits::start(kit);
    let (mut stage, mut since, mut downloading) = (String::new(), Instant::now(), Duration::ZERO);
    let result = loop {
        let now = job.progress().split(" 1").next().unwrap().split(char::is_numeric).next().unwrap().trim().to_string();
        if now != stage {
            if stage.starts_with("Downloading") {
                downloading += since.elapsed();
            }
            (stage, since) = (now, Instant::now());
        }
        if let Some(r) = job.result() {
            break r;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    println!("  {:.1} s, {:.1} s of it downloading files", started.elapsed().as_secs_f32(), downloading.as_secs_f32());
    assert_eq!(result, Ok(()));
    // The editor's part may fail while the language works.
    assert_eq!(job.note(), None);
    assert!(kit.installed() && !kit.outdated() && kit.removable());
    for tool in kit.tools.iter().filter(|t| **t != "python3-venv") {
        let found = crate::formatter::find_tool(tool);
        assert!(found.as_ref().is_some_and(|p| p.starts_with(kits::root())), "{tool} is {found:?}");
    }
}

#[core::prelude::v1::test]
#[ignore = "removes a kit: see script/try-kits.sh"]
fn remove() {
    let Some((kit, _)) = asked("remove") else { return };
    assert!(kit.installed());
    assert_eq!(kit.remove(), Ok(()));
    crate::util::forget_tools();
    assert!(!kit.removable() && !kit.installed());
    assert!(kit.folders().iter().all(|f| !f.exists()));
    assert!(kit.tools.iter().all(|t| mine(t).is_none()));
}

fn write(dir: &Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        let p = dir.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
}

/// Press Run on `file` with `dir` open, and look for `want`.
fn run(dir: &Path, file: &str, want: &str) -> Result<String, String> {
    let planned = crate::runner::plan_here(&dir.join(file), Some(dir), &Default::default()).ok_or("nothing to run it with")?;
    let RunPlan::Command(command) = planned.plan else { return Err("no command".into()) };
    if let Some(tool) = planned.tool {
        crate::formatter::find_tool(tool).ok_or(format!("{tool} counts as missing"))?;
    }
    if let Some(p) = planned.prepare {
        return Err(format!("asks to get packages first: {}", p.command));
    }
    // As the terminal does it: a login shell that becomes an interactive
    // one, with the command typed in.
    let shell = std::env::var("SHELL").unwrap();
    let (args, path) = crate::terminal::with_kits(&shell).ok_or("the terminal doesn't know this shell")?;
    let mut child = crate::util::cmd(&shell)
        .args(args)
        .current_dir(planned.dir.as_deref().unwrap_or(dir))
        .env(crate::terminal::KIT_PATH, path)
        .envs(kits::env())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), format!("{command}\nexit\n").as_bytes()).map_err(|e| e.to_string())?;
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let (text, errors) = (String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned());
    if !text.contains(want) {
        return Err(format!("`{command}` printed\n{text}\n{errors}"));
    }
    // A first run that greets, warns or asks isn't "it just works".
    let extra: Vec<&str> = text.lines().filter(|l| !l.contains(want) && !l.trim().is_empty()).collect();
    Ok(if extra.is_empty() { command } else { format!("{command}\n        also printed: {}", extra.join(" | ")) })
}

fn wait<T>(secs: u64, f: impl Future<Output = Option<T>>) -> Option<T> {
    smol::block_on(smol::future::or(f, async {
        smol::Timer::after(Duration::from_secs(secs)).await;
        None
    }))
}

/// Open `file`, whose text holds a mistake, and complete at `|`. Finds
/// `mistake` in the errors (none expected if empty) and `item` in the list.
fn complete(dir: &Path, file: &str, language: &str, text: &str, mistake: &str, item: &str) -> Result<String, String> {
    let (spec, bin) = lsp::resolve(language).ok_or("no language server")?;
    if !bin.starts_with(kits::root()) {
        return Err(format!("the server isn't the kit's: {}", bin.display()));
    }
    let at = text.find('|').unwrap();
    let text = text.replacen('|', "", 1);
    let path = dir.join(file);
    write(dir, &[(file, &text)]);
    let (tx, rx) = smol::channel::unbounded();
    let started = Instant::now();
    let client = LspClient::start(spec, &bin, dir, &[], tx).map_err(|e| e.to_string())?;
    let doc = Document::open(client.clone(), &path, &lsp::language_id(language, &path), &text);
    let mut seen = Vec::new();
    if !mistake.is_empty() {
        let found = wait(60, async {
            while let Ok(event) = rx.recv().await {
                let ServerEvent::Diagnostics { uri, diagnostics } = event else { continue };
                if lsp::uri_to_path(&uri).is_some_and(|p| lsp::real_path(p) == path) {
                    seen = diagnostics.iter().map(|d| d.message.clone()).collect::<Vec<_>>();
                    if seen.iter().any(|m| m.contains(mistake)) {
                        return Some(());
                    }
                }
            }
            None
        });
        found.ok_or_else(|| format!("no error about {mistake}; last: {seen:?}"))?;
    }
    let first = started.elapsed();
    if item.is_empty() {
        return Ok(format!("{}, error after {:.1} s", spec.name, first.as_secs_f32()));
    }
    // Some servers answer with nothing until they've read the project.
    loop {
        let params = doc.at(&text, at);
        let reply = wait(60, async { client.clone().request("textDocument/completion", params).await.ok() }).unwrap_or_default();
        let items = reply.get("items").cloned().unwrap_or(reply);
        let labels: Vec<String> = items.as_array().into_iter().flatten().filter_map(|i| i["label"].as_str()).map(|l| l.trim().to_string()).collect();
        if labels.iter().any(|l| l.starts_with(item)) {
            return Ok(format!("{}, error after {:.1} s, {} completions", spec.name, first.as_secs_f32(), labels.len()));
        }
        if started.elapsed() > Duration::from_secs(60) {
            return Err(format!("no completion {item}: {:?}", &labels[..labels.len().min(12)]));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn format(dir: &Path, file: &str, before: &str, after: &str) -> Result<String, String> {
    let path = dir.join(file);
    let text = crate::formatter::format(&path, before)?;
    if text != after {
        return Err(format!("{text:?}"));
    }
    crate::formatter::formatter_name(&path).ok_or_else(|| "no name".into())
}

/// Stop at `line` of `file`, see `name` hold `value`, and run on to the end.
fn stop_at(dir: &Path, file: &str, language: &str, line: u64, name: &str, value: &str) -> Result<String, String> {
    let path = dir.join(file);
    let plan = debug::plan(&path, language, Some(dir)).map_err(|m| m.message())?;
    let (log, lines) = smol::channel::unbounded();
    let (tx, rx) = smol::channel::unbounded();
    let mut config = plan.config.clone();
    let mut _server = None;
    let mut _java = None;
    let client = match &plan.adapter {
        Adapter::Stdio { program, args } => dap::Client::spawn(1, program, args, Some(&plan.cwd), tx, log).map_err(|e| e.to_string())?,
        Adapter::Server { program, args } => {
            let port = dap::free_port().unwrap();
            let args: Vec<String> = args.iter().map(|a| a.replace("{port}", &port.to_string())).collect();
            let (quiet, _rx) = smol::channel::unbounded();
            _server = Some(dap::Client::spawn(0, program, &args, Some(&plan.cwd), quiet, log).map_err(|e| e.to_string())?);
            dap::Client::connect(1, port, tx).map_err(|e| e.to_string())?
        }
        Adapter::Jdtls { java, project, file } => {
            let session = crate::java_debug::start(java, project, file, &log)?;
            for (k, v) in session.launch.as_object().unwrap() {
                config[k] = v.clone();
            }
            let port = session.port;
            _java = Some(session);
            dap::Client::connect(1, port, tx).map_err(|e| e.to_string())?
        }
    };
    let ask = |command: &str, arguments: Value| -> Result<Value, String> {
        let reply = client.request(command, arguments);
        wait(60, async { reply.recv().await.ok() }).ok_or(format!("{command}: no answer"))?.map_err(|e| format!("{command}: {e}"))
    };
    let mut output = String::new();
    let mut event = |wanted: &[&str]| -> Result<Value, String> {
        let got = wait(90, async {
            while let Ok((_, m)) = rx.recv().await {
                match m {
                    Incoming::Event { event, body } if event == "output" => output.push_str(body["output"].as_str().unwrap_or_default()),
                    Incoming::Event { event, body } if wanted.contains(&event.as_str()) => return Some(Ok(body)),
                    Incoming::Request { seq, command, .. } => client.respond(seq, &command, true, json!({})),
                    Incoming::Closed => return Some(Err("the debugger ended")),
                    _ => {}
                }
            }
            None
        });
        let said: Vec<String> = std::iter::from_fn(|| lines.try_recv().ok()).collect();
        got.unwrap_or(Err("nothing came")).map_err(|e| format!("waiting for {wanted:?}: {e}\n{output}\n{}", said.join("\n")))
    };
    ask("initialize", json!({"clientID": "qstar", "adapterID": plan.adapter_id, "linesStartAt1": true, "columnsStartAt1": true, "pathFormat": "path"}))?;
    let launched = client.request(plan.request, config);
    event(&["initialized"])?;
    ask("setBreakpoints", json!({"source": {"path": path}, "breakpoints": [{"line": line}]}))?;
    ask("configurationDone", json!({}))?;
    let stopped = event(&["stopped"])?;
    wait(60, async { launched.recv().await.ok() }).ok_or("launch: no answer")?.map_err(|e| format!("launch: {e}"))?;
    let thread = stopped["threadId"].clone();
    let frames = ask("stackTrace", json!({"threadId": thread, "startFrame": 0, "levels": 5}))?;
    let top = &frames["stackFrames"][0];
    if top["line"] != line {
        return Err(format!("stopped at {top}"));
    }
    let scopes = ask("scopes", json!({"frameId": top["id"]}))?;
    let mut found = None;
    for s in scopes["scopes"].as_array().into_iter().flatten() {
        let vars = ask("variables", json!({"variablesReference": s["variablesReference"]}))?;
        found = found.or(vars["variables"].as_array().into_iter().flatten().find(|v| v["name"] == name).map(|v| v["value"].to_string()));
    }
    if !found.as_ref().is_some_and(|v| v.contains(value)) {
        return Err(format!("{name} is {found:?}"));
    }
    ask("continue", json!({"threadId": thread}))?;
    event(&["terminated", "exited"])?;
    let _ = ask("disconnect", json!({"terminateDebuggee": true}));
    Ok(plan.name.to_string())
}

#[core::prelude::v1::test]
#[ignore = "needs a kit: see script/try-kits.sh"]
fn check() {
    let Some((kit, dir)) = asked("check") else { return };
    println!("{}:", kit.name);
    assert!(kit.installed(), "not set up");
    let mut r = Report::default();
    macro_rules! check {
        ($what:expr, $e:expr) => {{
            let started = Instant::now();
            let result = $e;
            r.check($what, started, result);
        }};
    }
    match kit.id {
        "node" => {
            write(&dir, &[
                ("package.json", "{\n  \"name\": \"starter\",\n  \"type\": \"module\",\n  \"scripts\": { \"start\": \"node app.js\" }\n}\n"),
                ("app.js", "import { greet } from './greet.js';\nconsole.log(greet('world'));\n"),
                ("greet.js", "export const greet = (name) => `Hello, ${name}`;\n"),
                ("solo/tool.ts", "const greet = (name: string): string => `Hello, ${name}`;\nenum Size { Small = 1 }\nconsole.log(greet('types'), Size.Small);\n"),
                ("solo/run.sh", "#!/bin/bash\necho \"Hello, shell\"\n"),
            ]);
            check!("run app.js", run(&dir, "app.js", "Hello, world"));
            check!("run package.json", run(&dir, "package.json", "Hello, world"));
            check!("run tool.ts", run(&dir, "solo/tool.ts", "Hello, types 1"));
            check!("complete JavaScript", complete(&dir, "a.js", "javascript", "const words = ['a'];\nwords.|\n", "", "forEach"));
            check!("complete TypeScript", complete(&dir, "a.ts", "typescript", "const n: number = 'x';\nconst words = ['a'];\nwords.|\n", "not assignable", "forEach"));
            check!("complete TSX", complete(&dir, "a.tsx", "tsx", "const n: number = 'x';\nconst words = ['a'];\nwords.|\n", "not assignable", "forEach"));
            check!("complete HTML", complete(&dir, "a.html", "html", "<!DOCTYPE html>\n<html><body><|</body></html>\n", "", "article"));
            check!("errors in HTML's styles", complete(&dir, "b.html", "html", "<style>p { colr: red; }</style>|\n", "nknown property", ""));
            check!("errors in HTML's scripts", complete(&dir, "c.html", "html", "<script>let a = ;</script>|\n", "xpression expected", ""));
            check!("complete CSS", complete(&dir, "a.css", "css", "p { colr: red; }\nb { col| }\n", "nknown property", "color"));
            check!("complete SCSS", complete(&dir, "a.scss", "scss", "$x: red;\nb { col| }\n", "", "color"));
            check!("errors in JSON", complete(&dir, "a.json", "json", "{ \"a\": 1,, \"b\": | }\n", "xpected", ""));
            check!("complete shell", complete(&dir, "a.sh", "bash", "greet() { echo hi; }\ngre|\n", "", "greet"));
            check!("errors in YAML", complete(&dir, "a.yaml", "yaml", "a: 1\na: 2\nb: |\n", "unique", ""));
            check!("complete Svelte", complete(&dir, "a.svelte", "svelte", "<script>\n  const words = ['a'];\n  words.|\n</script>\n", "", "forEach"));
            check!("format JavaScript", format(&dir, "b.js", "const a={b:1}", "const a = { b: 1 };\n"));
            check!("format CSS", format(&dir, "b.css", "p{color:red}", "p {\n  color: red;\n}\n"));
            check!("format JSON", format(&dir, "b.json", "{\"a\":1}", "{ \"a\": 1 }\n"));
        }
        "python" => {
            write(&dir, &[
                ("app.py", "from greet import greet\n\nname = \"world\"\nprint(greet(name))\n"),
                ("greet.py", "def greet(name: str) -> str:\n    text = f\"Hello, {name}\"\n    return text\n"),
                ("env/requirements.txt", "# nothing yet\n"),
                ("env/app.py", "import sys\nprint('Hello, venv', sys.prefix != sys.base_prefix)\n"),
            ]);
            check!("run app.py", run(&dir, "app.py", "Hello, world"));
            let env = dir.join("env");
            check!("make its environment", {
                let p = crate::runner::plan_here(&env.join("app.py"), Some(&env), &Default::default()).and_then(|p| p.prepare).ok_or("not offered".to_string());
                p.and_then(|p| {
                    let out = crate::util::cmd("/bin/bash").args(["-c", &p.command]).current_dir(&env).env("PATH", crate::util::login_path()).output().map_err(|e| e.to_string())?;
                    if out.status.success() { Ok(p.what) } else { Err(String::from_utf8_lossy(&out.stderr).into_owned()) }
                })
            });
            check!("run in it", run(&env, "app.py", "Hello, venv True"));
            check!("complete", complete(&dir, "a.py", "python", "import greet\n\nn: int = \"x\"\ngreet.|\n", "not assignable", "greet"));
            check!("complete the standard library", complete(&dir, "b.py", "python", "import json\n\njson.|\n", "", "dumps"));
            check!("format", format(&dir, "c.py", "x = {  'a':1 }\n", "x = {\"a\": 1}\n"));
            check!("debug", stop_at(&dir, "app.py", "python", 4, "name", "world"));
        }
        "go" => {
            write(&dir, &[
                ("go.mod", "module example.com/starter\n\ngo 1.24\n"),
                ("main.go", "package main\n\nimport \"fmt\"\n\nfunc main() {\n\tname := \"world\"\n\tfmt.Println(greet(name))\n}\n"),
                ("greet.go", "package main\n\nfunc greet(name string) string {\n\treturn \"Hello, \" + name\n}\n"),
                ("solo/tool.go", "package main\n\nimport (\n\t\"fmt\"\n\t\"net/http\"\n)\n\nfunc main() { fmt.Println(\"Hello,\", http.StatusText(200)) }\n"),
            ]);
            check!("run main.go", run(&dir, "main.go", "Hello, world"));
            check!("run tool.go", run(&dir, "solo/tool.go", "Hello, OK"));
            check!("format", format(&dir, "a.go", "package main\nfunc a( ){}\n", "package main\n\nfunc a() {}\n"));
            check!("debug", stop_at(&dir, "main.go", "go", 7, "name", "world"));
            check!("complete", complete(&dir, "b.go", "go", "package main\n\nimport \"strings\"\n\nvar n int = \"x\"\n\nfunc b() {\n\t_ = strings.|Contains(\"a\", \"b\")\n}\n", "cannot use", "Contains"));
        }
        "java" => {
            write(&dir, &[
                ("src/app/Main.java", "package app;\n\npublic class Main {\n    public static void main(String[] args) {\n        String name = \"world\";\n        System.out.println(Greet.greet(name));\n    }\n}\n"),
                ("src/app/Greet.java", "package app;\n\nclass Greet {\n    static String greet(String name) { return \"Hello, \" + name; }\n}\n"),
                ("solo/Tool.java", "public class Tool {\n    public static void main(String[] args) {\n        String name = \"tool\";\n        System.out.println(\"Hello, \" + name);\n    }\n}\n"),
            ]);
            check!("run Main.java", run(&dir, "src/app/Main.java", "Hello, world"));
            check!("run Tool.java", run(&dir.join("solo"), "Tool.java", "Hello, tool"));
            check!("complete", complete(&dir.join("solo"), "A.java", "java", "public class A {\n    int n = \"x\";\n    void a() {\n        \"b\".|\n    }\n}\n", "mismatch", "length"));
            let _ = std::fs::remove_file(dir.join("solo/A.java"));
            check!("debug Tool.java", stop_at(&dir.join("solo"), "Tool.java", "java", 4, "name", "tool"));
        }
        "dotnet" => {
            write(&dir, &[
                ("Starter.csproj", "<Project Sdk=\"Microsoft.NET.Sdk\">\n  <PropertyGroup>\n    <OutputType>Exe</OutputType>\n    <TargetFramework>net10.0</TargetFramework>\n    <ImplicitUsings>enable</ImplicitUsings>\n    <Nullable>enable</Nullable>\n  </PropertyGroup>\n</Project>\n"),
                ("Program.cs", "var name = \"world\";\nConsole.WriteLine(Greeter.Greet(name));\n"),
                ("Greeter.cs", "static class Greeter\n{\n    public static string Greet(string name) => $\"Hello, {name}\";\n}\n"),
            ]);
            let alone = dir.with_file_name("My single file");
            write(&alone, &[("tool.cs", "Console.WriteLine(\"Hello, file\");\n")]);
            check!("run Program.cs", run(&dir, "Program.cs", "Hello, world"));
            check!("run it again", run(&dir, "Program.cs", "Hello, world"));
            check!("run tool.cs", run(&alone, "tool.cs", "Hello, file"));
            check!("complete", complete(&dir, "Extra.cs", "csharp", "class Extra\n{\n    int n = \"x\";\n    int A() { return \"b\".|Length; }\n}\n", "annot implicitly convert", "Length"));
        }
        "rust" => {
            write(&dir, &[
                ("Cargo.toml", "[package]\nname = \"starter\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
                ("src/main.rs", "mod greet;\n\nfn main() {\n    let name = \"world\";\n    println!(\"{}\", greet::greet(name));\n}\n"),
                ("src/greet.rs", "pub fn greet(name: &str) -> String {\n    format!(\"Hello, {name}\")\n}\n"),
                ("solo/tool.rs", "fn main() {\n    println!(\"Hello, file\");\n}\n"),
            ]);
            check!("run main.rs", run(&dir, "src/main.rs", "Hello, world"));
            check!("run tool.rs", run(&dir.join("solo"), "tool.rs", "Hello, file"));
            check!("format", format(&dir, "src/a.rs", "fn a( ){}\n", "fn a() {}\n"));
            check!("complete", complete(&dir, "src/greet.rs", "rust", "pub fn greet(name: &str) -> String {\n    let _n: u32 = \"x\";\n    name.|;\n    format!(\"Hello, {name}\")\n}\n", "xpected", "len"));
            write(&dir, &[("src/greet.rs", "pub fn greet(name: &str) -> String {\n    format!(\"Hello, {name}\")\n}\n")]);
            check!("clippy", {
                let out = crate::util::cmd("/bin/bash").args(["-c", "cargo clippy --offline"]).current_dir(&dir).env("PATH", crate::util::login_path()).output().unwrap();
                if out.status.success() { Ok(String::new()) } else { Err(String::from_utf8_lossy(&out.stderr).into_owned()) }
            });
        }
        "powershell" => {
            write(&dir, &[("hello.ps1", "param([string]$Name = 'world')\nWrite-Output \"Hello, $Name\"\n")]);
            check!("run hello.ps1", run(&dir, "hello.ps1", "Hello, world"));
        }
        "lua" => {
            check!("complete", complete(&dir, "a.lua", "lua", "local greeting = 1\nprint(greetin)\nstring.|\n", "ndefined global", "format"));
        }
        id => panic!("no checks for {id}"),
    }
    r.end();
}
