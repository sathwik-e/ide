//! Language Server Protocol client. QStar finds language servers already
//! installed on your machine (rust-analyzer, pyright, typescript-language-
//! server, gopls, clangd, sourcekit-lsp, …) and wires them into the editor:
//! completions, hover docs, go to definition, find references, rename,
//! quick fixes, parameter hints and live diagnostics.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Stdio},
    rc::Rc,
    str::FromStr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicI32, AtomicU64, Ordering},
    },
    time::Duration,
};

use anyhow::{Result, anyhow};
use gpui_kit::component::input::{
    CodeActionProvider, CompletionProvider, DefinitionProvider, DocumentRangeSemanticTokensProvider, EditorState, HoverProvider, Rope,
    RopeExt,
};
use gpui_kit::{App, AppContext as _, Entity, SharedString, Task, Window};
use lsp_types::{
    CodeAction, CodeActionOrCommand, CompletionContext, CompletionResponse, GotoDefinitionResponse, Hover,
    LocationLink, TextEdit, WorkspaceEdit,
};
use serde_json::{Value, json};

/// A language server QStar knows how to start.
pub struct ServerSpec {
    pub name: &'static str,
    pub command: &'static str,
    pub args: &'static [&'static str],
}

const fn spec(name: &'static str, command: &'static str, args: &'static [&'static str]) -> ServerSpec {
    ServerSpec { name, command, args }
}

/// Candidate servers per editor language, best first.
fn candidates(language: &str) -> &'static [ServerSpec] {
    const RUST: &[ServerSpec] = &[spec("rust-analyzer", "rust-analyzer", &[])];
    const PY: &[ServerSpec] = &[
        spec("basedpyright", "basedpyright-langserver", &["--stdio"]),
        spec("pyright", "pyright-langserver", &["--stdio"]),
        spec("pylsp", "pylsp", &[]),
        spec("jedi", "jedi-language-server", &[]),
    ];
    const TS: &[ServerSpec] = &[
        // It brings the TypeScript it was made for; typescript-language-server
        // needs one with tsserver, which TypeScript 7 no longer has.
        spec("vtsls", "vtsls", &["--stdio"]),
        spec("typescript", "typescript-language-server", &["--stdio"]),
    ];
    const GO: &[ServerSpec] = &[spec("gopls", "gopls", &[])];
    const C: &[ServerSpec] = &[spec("clangd", "clangd", &[])];
    const SWIFT: &[ServerSpec] = &[spec("sourcekit-lsp", "sourcekit-lsp", &[])];
    const HTML: &[ServerSpec] = &[spec("html", "vscode-html-language-server", &["--stdio"])];
    const CSS: &[ServerSpec] = &[spec("css", "vscode-css-language-server", &["--stdio"])];
    const JSON: &[ServerSpec] = &[spec("json", "vscode-json-language-server", &["--stdio"])];
    const LUA: &[ServerSpec] = &[spec("lua-ls", "lua-language-server", &[])];
    const ZIG: &[ServerSpec] = &[spec("zls", "zls", &[])];
    const SH: &[ServerSpec] = &[spec("bash-ls", "bash-language-server", &["start"])];
    const JAVA: &[ServerSpec] = &[spec("jdtls", "jdtls", &[])];
    const RUBY: &[ServerSpec] = &[spec("ruby-lsp", "ruby-lsp", &[]), spec("solargraph", "solargraph", &["stdio"])];
    const PHP: &[ServerSpec] = &[spec("intelephense", "intelephense", &["--stdio"])];
    const YAML: &[ServerSpec] = &[spec("yaml-ls", "yaml-language-server", &["--stdio"])];
    const TOML: &[ServerSpec] = &[spec("taplo", "taplo", &["lsp", "stdio"])];
    const KOTLIN: &[ServerSpec] = &[spec("kotlin-ls", "kotlin-language-server", &[])];
    const DART: &[ServerSpec] = &[spec("dart", "dart", &["language-server"])];
    const SVELTE: &[ServerSpec] = &[spec("svelte", "svelteserver", &["--stdio"])];
    const CSHARP: &[ServerSpec] = &[spec("csharp-ls", "csharp-ls", &[])];
    const HASKELL: &[ServerSpec] = &[spec("hls", "haskell-language-server-wrapper", &["--lsp"])];
    const ELIXIR: &[ServerSpec] = &[spec("elixir-ls", "elixir-ls", &[])];
    match language {
        "rust" => RUST,
        "python" => PY,
        "javascript" | "typescript" | "tsx" => TS,
        "go" => GO,
        "c" | "cpp" | "objectivec" | "m" | "mm" => C,
        "swift" => SWIFT,
        "html" => HTML,
        "css" | "scss" | "less" => CSS,
        "json" => JSON,
        "lua" => LUA,
        "zig" => ZIG,
        "bash" => SH,
        "java" => JAVA,
        "ruby" => RUBY,
        "php" => PHP,
        "yaml" => YAML,
        "toml" => TOML,
        "kotlin" => KOTLIN,
        "dart" => DART,
        "svelte" => SVELTE,
        "csharp" => CSHARP,
        "hs" | "haskell" => HASKELL,
        "elixir" => ELIXIR,
        _ => &[],
    }
}

/// LSP language identifier for an editor language.
pub fn language_id(language: &str, path: &Path) -> String {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    match language {
        "tsx" => "typescriptreact".into(),
        "javascript" if ext == "jsx" => "javascriptreact".into(),
        "bash" => "shellscript".into(),
        "cpp" => "cpp".into(),
        other => other.into(),
    }
}

fn find_on_path(bin: &str) -> Option<PathBuf> {
    for candidate in crate::util::path_candidates(bin) {
        // A kit's servers run on the kit's own runtime: see `kits::server`.
        if candidate.is_file() && !crate::util::is_apple_stand_in(&candidate) && !candidate.starts_with(crate::kits::root()) {
            // rustup installs a rust-analyzer proxy even when the component
            // isn't installed; make sure it actually runs.
            if bin == "rust-analyzer" {
                let ok = crate::util::cmd(&candidate)
                    .arg("--version")
                    .env("PATH", crate::util::login_path())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
                if !ok {
                    continue;
                }
            }
            return Some(candidate);
        }
    }
    // Xcode ships clangd and sourcekit-lsp.
    if matches!(bin, "clangd" | "sourcekit-lsp") && crate::util::MAC && crate::util::apple_tools() {
        let out = crate::util::cmd("/usr/bin/xcrun").args(["--find", bin]).output().ok()?;
        if out.status.success() {
            let p = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

type Resolved = (&'static ServerSpec, PathBuf);
struct Entry {
    at: std::time::Instant,
    found: Option<Resolved>,
    refreshing: bool,
}
static CACHE: std::sync::OnceLock<Mutex<HashMap<String, Entry>>> = std::sync::OnceLock::new();

/// A cache miss and a known missing server are different. Never run a
/// command or access PATH while drawing the status bar.
pub fn cached(language: &str) -> Option<Option<Resolved>> {
    if candidates(language).is_empty() {
        return Some(None);
    }
    CACHE.get()?.lock().ok()?.get(language).map(|e| e.found.clone())
}

/// The first installed server for this language. Cold calls may run a
/// toolchain executable, so workspace attachment calls this on a worker.
pub fn resolve(language: &str) -> Option<Resolved> {
    fn look(language: &str) -> Option<(&'static ServerSpec, PathBuf)> {
        let yours = candidates(language).iter().find_map(|s| find_on_path(s.command).map(|p| (s, p)));
        yours.or_else(|| candidates(language).iter().find_map(|s| crate::kits::server(s.name).map(|(p, _)| (s, p)))).or_else(|| {
            // The Java debugger's language server also completes.
            let java = crate::java_debug::launcher().and_then(|_| crate::java_debug::find_java(crate::java_debug::MIN_JAVA));
            java.filter(|_| language == "java").map(|java| (&candidates(language)[0], java))
        })
    }
    let cache = CACHE.get_or_init(Default::default);
    if let Ok(mut map) = cache.lock()
        && let Some(entry) = map.get_mut(language)
    {
        if entry.at.elapsed() >= Duration::from_secs(30) && !entry.refreshing {
            entry.refreshing = true;
            let language = language.to_string();
            let _ = std::thread::Builder::new().name("lsp-resolve".into()).spawn(move || {
                let found = look(&language);
                if let Ok(mut map) = cache.lock() {
                    map.insert(language, Entry { at: std::time::Instant::now(), found, refreshing: false });
                }
            });
        }
        return entry.found.clone();
    }
    let found = look(language);
    if let Ok(mut map) = cache.lock() {
        map.insert(language.to_string(), Entry { at: std::time::Instant::now(), found: found.clone(), refreshing: false });
    }
    found
}

/// See [`crate::util::forget_tools`].
pub fn forget_servers() {
    if let Some(mut map) = CACHE.get().and_then(|c| c.lock().ok()) {
        map.clear();
    }
}

pub fn path_to_uri(path: &Path) -> String {
    path_to_uri_for(&path.to_string_lossy(), cfg!(windows))
}

/// `file://` + the path, percent-encoded. A Windows path `C:\a\b` becomes
/// `file:///C:/a/b`, and `\\server\share\x` becomes `file://server/share/x`.
fn path_to_uri_for(path: &str, windows: bool) -> String {
    let body = if windows {
        let slashed = path.replace('\\', "/");
        match slashed.strip_prefix("//") {
            Some(unc) => unc.to_string(),
            None => format!("/{slashed}"),
        }
    } else {
        path.to_string()
    };
    let mut out = String::from("file://");
    for b in body.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) || (windows && b == b':') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    uri_to_path_for(uri, cfg!(windows)).map(PathBuf::from)
}

fn uri_to_path_for(uri: &str, windows: bool) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()).ok_or(()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    let path = String::from_utf8_lossy(&out).into_owned();
    if !windows {
        return Some(path);
    }
    // `/c:/a/b` (servers may send either case, and `%3A`) → `C:\a\b`;
    // `server/share/x` (no leading slash: a host) → `\\server\share\x`.
    let b = path.as_bytes();
    Some(if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
        format!("{}{}", (b[1] as char).to_ascii_uppercase(), path[2..].replace('/', "\\"))
    } else if let Some(local) = path.strip_prefix('/') {
        format!("\\{}", local.replace('/', "\\"))
    } else {
        format!("\\\\{}", path.replace('/', "\\"))
    })
}

/// Messages the server sends that the UI cares about.
pub enum ServerEvent {
    Diagnostics { uri: String, diagnostics: Vec<lsp_types::Diagnostic> },
    /// The server asked QStar to change files (`workspace/applyEdit`),
    /// usually while running a quick fix's command.
    ApplyEdit(WorkspaceEdit),
    /// The server would give other colors (`colors`) or type hints now, say
    /// because it finished loading the project or another file changed.
    Refresh { client: std::sync::Weak<LspClient>, colors: bool },
}

type Pending = Arc<Mutex<HashMap<u64, smol::channel::Sender<Result<Value, String>>>>>;

pub struct LspClient {
    #[allow(dead_code)]
    pub name: &'static str,
    stdin: Mutex<ChildStdin>,
    next_id: AtomicU64,
    pending: Pending,
    child: Mutex<Child>,
    /// What the server said it can do, in its initialize answer.
    pub caps: std::sync::OnceLock<Value>,
    /// The server says it is still loading the project (rust-analyzer's
    /// `serverStatus`): until then "nothing" may only mean "not yet".
    pub loading: std::sync::atomic::AtomicBool,
}

impl Drop for LspClient {
    fn drop(&mut self) {
        let _ = self.notify("exit", json!(null));
        if let Ok(mut c) = self.child.lock() {
            let _ = c.kill();
        }
    }
}

fn write_message(w: &mut impl Write, value: &Value) -> std::io::Result<()> {
    let body = value.to_string();
    write!(w, "Content-Length: {}\r\n\r\n{}", body.len(), body)?;
    w.flush()
}

/// What a server gets when it asks for the settings in `section`. QStar has
/// none, which is `null`; but the CSS and HTML servers read on inside it, and
/// then report no errors at all.
fn setting(server: &str, section: &str) -> Value {
    match (server, section) {
        ("html", "js/ts") => json!({ "implicitProjectConfig": {} }),
        ("css" | "html", _) => json!({}),
        _ => Value::Null,
    }
}

/// Largest message a language server may send (diagnostics and semantic
/// tokens for huge files stay far below this).
const MAX_MESSAGE: usize = 128 * 1024 * 1024;

impl LspClient {
    /// The server takes changes as edits to ranges (`TextDocumentSyncKind`
    /// 2) rather than the whole text each time.
    pub fn incremental_sync(&self) -> bool {
        let Some(sync) = self.caps.get().and_then(|c| c.get("textDocumentSync")) else { return false };
        sync.as_u64().or_else(|| sync.get("change").and_then(Value::as_u64)) == Some(2)
    }

    /// Start a server and complete the initialize handshake. Blocking: run
    /// it on a background thread. `extra_args` follow the spec's own (an
    /// Unreal project's clangd flags, say).
    pub fn start(
        spec: &'static ServerSpec,
        bin: &Path,
        root: &Path,
        extra_args: &[String],
        events: smol::channel::Sender<ServerEvent>,
    ) -> Result<Arc<Self>> {
        Self::start_with(spec, bin, root, extra_args, Value::Null, events)
    }

    /// [`Self::start`] with `initializationOptions` for the server.
    pub fn start_with(
        spec: &'static ServerSpec,
        bin: &Path,
        root: &Path,
        extra_args: &[String],
        init_options: Value,
        events: smol::channel::Sender<ServerEvent>,
    ) -> Result<Arc<Self>> {
        let mut command = crate::util::cmd(bin);
        // A kit's server is a script for its runtime.
        let lead = if spec.name == "jdtls" && bin.file_stem().is_some_and(|n| n == "java") {
            crate::java_debug::launcher().map(|l| crate::java_debug::server_args(&l, root, "-editor")).unwrap_or_default()
        } else {
            crate::kits::server(spec.name).filter(|(program, _)| program == bin).map(|(_, args)| args).unwrap_or_default()
        };
        command
            .args(lead)
            .args(spec.args)
            .args(extra_args)
            .current_dir(root)
            .env("PATH", crate::util::login_path())
            .envs(crate::kits::env())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // macOS's allocator can favor memory over a little time, as it does on
        // iPhones. rust-analyzer then needs half the memory (180 MB instead of
        // 360 MB with a 12,000-line file open) for 3% more processor time.
        // Only for language servers, and never over the user's own setting.
        #[cfg(target_os = "macos")]
        if std::env::var_os("MallocSpaceEfficient").is_none() {
            command.env("MallocSpaceEfficient", "1");
        }
        let mut child = command
            .spawn()
            .map_err(|e| anyhow!("{}: {e}", spec.command))?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
        let stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));

        let client = Arc::new(Self {
            name: spec.name,
            stdin: Mutex::new(stdin),
            next_id: AtomicU64::new(1),
            pending: pending.clone(),
            child: Mutex::new(child),
            caps: std::sync::OnceLock::new(),
            loading: Default::default(),
        });

        // Reader: route responses to waiters, answer server requests,
        // forward diagnostics to the UI.
        let weak = Arc::downgrade(&client);
        std::thread::Builder::new()
            .name(format!("lsp-{}", spec.name))
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                // When the server exits, fail every outstanding request at once.
                struct FailPending(Pending);
                impl Drop for FailPending {
                    fn drop(&mut self) {
                        if let Ok(mut p) = self.0.lock() {
                            for (_, tx) in p.drain() {
                                let _ = tx.try_send(Err("language server exited".into()));
                            }
                        }
                    }
                }
                let _guard = FailPending(pending.clone());
                loop {
                    let mut len = 0usize;
                    let mut line = String::new();
                    loop {
                        line.clear();
                        match reader.read_line(&mut line) {
                            Ok(0) | Err(_) => return,
                            Ok(_) => {}
                        }
                        let l = line.trim();
                        if l.is_empty() {
                            break;
                        }
                        if let Some(v) = l.strip_prefix("Content-Length:") {
                            len = v.trim().parse().unwrap_or(0);
                        }
                    }
                    // A length no real message has: stop rather than
                    // allocate it (the stream can't be resynchronised).
                    if len > MAX_MESSAGE {
                        log::warn!("lsp: {} sent a {len}-byte message; disconnecting", spec.name);
                        return;
                    }
                    let mut buf = vec![0u8; len];
                    if reader.read_exact(&mut buf).is_err() {
                        return;
                    }
                    let Ok(msg) = serde_json::from_slice::<Value>(&buf) else { continue };
                    let method = msg.get("method").and_then(|m| m.as_str());
                    let id = msg.get("id").cloned();
                    match (method, id) {
                        (None, Some(id)) => {
                            let Some(id) = id.as_u64() else { continue };
                            let tx = pending.lock().ok().and_then(|mut p| p.remove(&id));
                            if let Some(tx) = tx {
                                let result = if let Some(err) = msg.get("error") {
                                    Err(err.get("message").and_then(|m| m.as_str()).unwrap_or("error").to_string())
                                } else {
                                    Ok(msg.get("result").cloned().unwrap_or(Value::Null))
                                };
                                let _ = tx.try_send(result);
                            }
                        }
                        (Some(method), Some(id)) => {
                            // Server → client request: reply so it doesn't stall.
                            let result = match method {
                                "workspace/configuration" => {
                                    let items = msg.pointer("/params/items").and_then(Value::as_array);
                                    items.map_or(json!([null]), |i| i.iter().map(|i| setting(spec.name, i["section"].as_str().unwrap_or_default())).collect())
                                }
                                "workspace/applyEdit" => {
                                    let edit = msg
                                        .pointer("/params/edit")
                                        .cloned()
                                        .and_then(|e| serde_json::from_value::<WorkspaceEdit>(e).ok());
                                    let sent = edit.is_some_and(|e| events.try_send(ServerEvent::ApplyEdit(e)).is_ok());
                                    json!({ "applied": sent })
                                }
                                "workspace/semanticTokens/refresh" | "workspace/inlayHint/refresh" => {
                                    let colors = method == "workspace/semanticTokens/refresh";
                                    let _ = events.try_send(ServerEvent::Refresh { client: weak.clone(), colors });
                                    Value::Null
                                }
                                _ => Value::Null,
                            };
                            if let Some(client) = weak.upgrade() {
                                if let Ok(mut w) = client.stdin.lock() {
                                    let _ = write_message(&mut *w, &json!({"jsonrpc": "2.0", "id": id, "result": result}));
                                }
                            }
                        }
                        (Some("experimental/serverStatus"), None) => {
                            if let (Some(client), Some(ready)) = (weak.upgrade(), msg.pointer("/params/quiescent").and_then(Value::as_bool)) {
                                client.loading.store(!ready, Ordering::Relaxed);
                            }
                        }
                        (Some("textDocument/publishDiagnostics"), None) => {
                            if let Some(params) = msg.get("params") {
                                let uri = params.get("uri").and_then(|u| u.as_str()).unwrap_or("").to_string();
                                let diagnostics = params
                                    .get("diagnostics")
                                    .cloned()
                                    .and_then(|d| serde_json::from_value(d).ok())
                                    .unwrap_or_default();
                                let _ = events.try_send(ServerEvent::Diagnostics { uri, diagnostics });
                            }
                        }
                        _ => {}
                    }
                }
            })?;

        let root_uri = path_to_uri(root);
        let mut params = json!({
                "processId": std::process::id(),
                "rootUri": root_uri,
                "rootPath": root.to_string_lossy(),
                "workspaceFolders": [{ "uri": root_uri, "name": root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default() }],
                "clientInfo": { "name": "QStar", "version": env!("CARGO_PKG_VERSION") },
                "capabilities": {
                    "experimental": { "serverStatusNotification": true },
                    "general": { "positionEncodings": ["utf-16"] },
                    "workspace": {
                        "configuration": true,
                        "workspaceFolders": true,
                        "applyEdit": true,
                        "workspaceEdit": { "documentChanges": true },
                        "symbol": {},
                        "inlayHint": { "refreshSupport": true },
                        "semanticTokens": { "refreshSupport": true },
                        "fileOperations": { "willRename": true, "didRename": true }
                    },
                    "textDocument": {
                        "synchronization": { "didSave": true, "dynamicRegistration": false },
                        "completion": {
                            "completionItem": {
                                "snippetSupport": true,
                                "documentationFormat": ["markdown", "plaintext"],
                                "insertReplaceSupport": true
                            },
                            "contextSupport": true
                        },
                        "hover": { "contentFormat": ["markdown", "plaintext"] },
                        "definition": { "linkSupport": true },
                        "implementation": { "linkSupport": true },
                        "typeDefinition": { "linkSupport": true },
                        "references": {},
                        "documentHighlight": {},
                        "rangeFormatting": {},
                        "callHierarchy": {},
                        "typeHierarchy": {},
                        "semanticTokens": {
                            "requests": { "range": true, "full": true },
                            "tokenTypes": ["namespace", "type", "class", "enum", "interface", "struct", "typeParameter", "parameter",
                                           "variable", "property", "enumMember", "event", "function", "method", "macro", "keyword",
                                           "modifier", "comment", "string", "number", "regexp", "operator", "decorator"],
                            "tokenModifiers": ["declaration", "definition", "readonly", "static", "deprecated", "abstract",
                                               "async", "modification", "documentation", "defaultLibrary"],
                            "formats": ["relative"],
                            "multilineTokenSupport": false,
                            "overlappingTokenSupport": false
                        },
                        "inlayHint": {},
                        "signatureHelp": {
                            "signatureInformation": {
                                "documentationFormat": ["markdown", "plaintext"],
                                "parameterInformation": { "labelOffsetSupport": true },
                                "activeParameterSupport": true
                            }
                        },
                        "rename": { "prepareSupport": true },
                        "codeAction": {
                            "codeActionLiteralSupport": {
                                "codeActionKind": {
                                    "valueSet": ["", "quickfix", "refactor", "refactor.extract", "refactor.inline",
                                                 "refactor.rewrite", "source", "source.organizeImports", "source.fixAll"]
                                }
                            },
                            "isPreferredSupport": true,
                            "disabledSupport": true,
                            "dataSupport": true,
                            "resolveSupport": { "properties": ["edit"] }
                        },
                        "publishDiagnostics": { "relatedInformation": false }
                    }
                }
            });
        if !init_options.is_null() {
            params["initializationOptions"] = init_options;
        }
        let init = client.request_blocking("initialize", params, Duration::from_secs(60))?;
        let _ = client.caps.set(init.get("capabilities").cloned().unwrap_or(Value::Null));
        client.notify("initialized", json!({}))?;
        Ok(client)
    }

    pub fn notify(&self, method: &str, params: Value) -> Result<()> {
        let mut w = self.stdin.lock().map_err(|_| anyhow!("poisoned"))?;
        write_message(&mut *w, &json!({"jsonrpc": "2.0", "method": method, "params": params}))?;
        Ok(())
    }

    fn send_request(&self, method: &str, params: Value) -> Result<(u64, smol::channel::Receiver<Result<Value, String>>)> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = smol::channel::bounded(1);
        self.pending.lock().map_err(|_| anyhow!("poisoned"))?.insert(id, tx);
        let mut w = self.stdin.lock().map_err(|_| anyhow!("poisoned"))?;
        write_message(&mut *w, &json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        Ok((id, rx))
    }

    pub fn request_blocking(&self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        let (_, rx) = self.send_request(method, params)?;
        smol::block_on(async {
            smol::future::or(
                async { rx.recv().await.map_err(|e| anyhow!("{e}"))?.map_err(|e| anyhow!(e)) },
                async {
                    smol::Timer::after(timeout).await;
                    Err(anyhow!("{method} timed out"))
                },
            )
            .await
        })
    }

    pub async fn request(self: Arc<Self>, method: &'static str, params: Value) -> Result<Value> {
        let (id, rx) = self.send_request(method, params)?;
        // An edit or another request often drops this one before the answer:
        // tell the server, or it works the whole answer out for nobody.
        let _cancel = CancelOnDrop { client: self.clone(), id };
        smol::future::or(
            async { rx.recv().await.map_err(|e| anyhow!("{e}"))?.map_err(|e| anyhow!(e)) },
            async {
                smol::Timer::after(Duration::from_secs(10)).await;
                Err(anyhow!("{method} timed out"))
            },
        )
        .await
    }
}

/// Tells the server to stop working on a request once nobody waits for it.
struct CancelOnDrop {
    client: Arc<LspClient>,
    id: u64,
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        // Answered requests are no longer pending.
        let waiting = self.client.pending.lock().is_ok_and(|mut p| p.remove(&self.id).is_some());
        if waiting {
            let _ = self.client.notify("$/cancelRequest", json!({"id": self.id}));
        }
    }
}

/// One open document on one server.
pub struct Document {
    pub client: Arc<LspClient>,
    pub uri: String,
    version: AtomicI32,
    last_synced: Mutex<String>,
    /// The server's latest diagnostics for this file, sent back with quick
    /// fix requests so the server knows what to fix.
    pub(crate) diagnostics: Mutex<Vec<lsp_types::Diagnostic>>,
}

impl Document {
    pub fn open(client: Arc<LspClient>, path: &Path, language_id: &str, text: &str) -> Rc<Self> {
        let uri = path_to_uri(path);
        let _ = client.notify(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": uri, "languageId": language_id, "version": 1, "text": text}}),
        );
        Rc::new(Self {
            client,
            uri,
            version: AtomicI32::new(1),
            last_synced: Mutex::new(text.to_string()),
            diagnostics: Mutex::new(Vec::new()),
        })
    }

    /// Tell the server about the text if it changed since the last sync:
    /// only the changed part when the server takes incremental changes (most
    /// do), so a keystroke in a long file doesn't send, and have the server
    /// re-read, the whole file.
    pub fn sync(&self, text: &str) {
        let mut last = match self.last_synced.lock() {
            Ok(l) => l,
            Err(_) => return,
        };
        if *last == text {
            return;
        }
        let change = if self.client.incremental_sync() {
            let (old, new) = changed_span(&last, text);
            let start = to_position(&last, old.start);
            let end = if old.is_empty() { start } else { to_position(&last, old.end) };
            let inserted = &text[new];
            last.replace_range(old, inserted);
            json!({ "range": { "start": start, "end": end }, "text": inserted })
        } else {
            last.replace_range(.., text);
            json!({ "text": text })
        };
        let version = self.version.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.client.notify(
            "textDocument/didChange",
            json!({"textDocument": {"uri": self.uri, "version": version}, "contentChanges": [change]}),
        );
    }

    pub fn saved(&self) {
        let _ = self
            .client
            .notify("textDocument/didSave", json!({"textDocument": {"uri": self.uri}}));
    }

    pub fn close(&self) {
        let _ = self
            .client
            .notify("textDocument/didClose", json!({"textDocument": {"uri": self.uri}}));
    }

    pub fn set_diagnostics(&self, diagnostics: &[lsp_types::Diagnostic]) {
        if let Ok(mut d) = self.diagnostics.lock() {
            *d = diagnostics.to_vec();
        }
    }

    /// Sync `text`, then the request parameters for the byte `offset` in it.
    pub fn at(&self, text: &str, offset: usize) -> Value {
        self.sync(text);
        let pos = to_position(text, offset);
        json!({"textDocument": {"uri": self.uri}, "position": {"line": pos.line, "character": pos.character}})
    }

    fn position_params(&self, rope: &Rope, offset: usize) -> Value {
        self.sync(&rope.to_string());
        let pos = rope.offset_to_position(offset);
        json!({"textDocument": {"uri": self.uri}, "position": {"line": pos.line, "character": pos.character}})
    }
}

/// Editor-facing provider backed by a [`Document`].
pub struct Provider(pub Rc<Document>);

/// The theme's name for a language server's semantic token type: what the
/// editor colors it as. Empty: leave it to the syntax highlighter
/// (punctuation, and names the server couldn't resolve).
pub fn semantic_name(server: &str) -> &'static str {
    match server {
        "namespace" | "type" | "class" | "interface" | "struct" | "typeParameter" | "typeAlias" | "union" | "builtinType" | "concept" => "type",
        "enum" => "enum",
        "enumMember" => "variant",
        "parameter" | "variable" => "variable",
        "selfKeyword" | "selfTypeKeyword" => "variable.special",
        "property" | "event" => "property",
        "function" | "method" | "builtinFunction" => "function",
        "macro" | "procMacro" => "function.macro",
        "keyword" | "modifier" | "controlFlow" => "keyword",
        "comment" => "comment",
        "string" => "string",
        "number" => "number",
        "boolean" => "boolean",
        "regexp" => "string.regex",
        "escapeSequence" | "formatSpecifier" | "invalidEscapeSequence" => "string.escape",
        "operator" => "operator",
        "decorator" | "attribute" | "derive" | "deriveHelper" | "builtinAttribute" | "toolModule" => "attribute",
        "label" | "lifetime" => "label",
        "const" | "static" | "constParameter" => "constant",
        _ => "",
    }
}

/// Semantic highlighting from the language server: what each name *is*
/// (a parameter, a type, a macro), which the syntax highlighter can't know.
pub struct SemanticTokens {
    pub doc: Rc<Document>,
    legend: lsp_types::SemanticTokensLegend,
    range: bool,
}

impl SemanticTokens {
    /// For a server that offers semantic tokens.
    pub fn for_doc(doc: Rc<Document>) -> Option<Self> {
        let caps = doc.client.caps.get()?.get("semanticTokensProvider")?.clone();
        let legend = caps.get("legend")?;
        let types: Vec<lsp_types::SemanticTokenType> = legend
            .get("tokenTypes")?
            .as_array()?
            .iter()
            .map(|t| lsp_types::SemanticTokenType::new(semantic_name(t.as_str().unwrap_or(""))))
            .collect();
        let range = caps.get("range").is_some_and(|r| r.as_bool().unwrap_or(true) && !r.is_null());
        let full = caps.get("full").is_some_and(|f| !f.is_null() && f.as_bool() != Some(false));
        if !range && !full {
            return None;
        }
        Some(Self { doc, legend: lsp_types::SemanticTokensLegend { token_types: types, token_modifiers: Vec::new() }, range })
    }
}

impl DocumentRangeSemanticTokensProvider for SemanticTokens {
    fn answers_parts(&self) -> bool {
        self.range
    }

    fn legend(&self) -> lsp_types::SemanticTokensLegend {
        self.legend.clone()
    }

    fn semantic_tokens(&self, rope: &Rope, range: std::ops::Range<usize>, _: &mut Window, cx: &mut App) -> Task<Result<lsp_types::SemanticTokens>> {
        self.doc.sync(&rope.to_string());
        let client = self.doc.client.clone();
        let uri = self.doc.uri.clone();
        let (method, params) = if self.range {
            let a = rope.offset_to_position(range.start);
            let b = rope.offset_to_position(range.end);
            ("textDocument/semanticTokens/range", json!({"textDocument": {"uri": uri}, "range": {"start": a, "end": b}}))
        } else {
            ("textDocument/semanticTokens/full", json!({"textDocument": {"uri": uri}}))
        };
        cx.background_spawn(async move {
            let value = client.request(method, params).await?;
            if value.is_null() {
                return Ok(lsp_types::SemanticTokens::default());
            }
            Ok(serde_json::from_value(value)?)
        })
    }
}

impl CompletionProvider for Provider {
    fn completions(
        &self,
        rope: &Rope,
        offset: usize,
        trigger: CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<CompletionResponse>> {
        let mut params = self.0.position_params(rope, offset);
        params["context"] = serde_json::to_value(&trigger).unwrap_or(json!({"triggerKind": 1}));
        let client = self.0.client.clone();
        cx.background_spawn(async move {
            let value = client.request("textDocument/completion", params).await?;
            if value.is_null() {
                return Ok(CompletionResponse::Array(vec![]));
            }
            Ok(serde_json::from_value(value)?)
        })
    }

    fn is_completion_trigger(&self, _offset: usize, new_text: &str, _: &mut App) -> bool {
        new_text
            .chars()
            .last()
            .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | ':' | '>' | '/' | '@' | '<' | '"' | '\''))
    }
}

impl HoverProvider for Provider {
    fn hover(&self, rope: &Rope, offset: usize, _: &mut Window, cx: &mut App) -> Task<Result<Option<Hover>>> {
        let params = self.0.position_params(rope, offset);
        let client = self.0.client.clone();
        cx.background_spawn(async move {
            let value = client.request("textDocument/hover", params).await?;
            if value.is_null() {
                return Ok(None);
            }
            Ok(serde_json::from_value(value).ok())
        })
    }
}

/// The web address under byte `offset`, as a definition: holding Cmd
/// (Ctrl) underlines it and a click opens it in the browser, in any file.
pub fn url_at(rope: &Rope, offset: usize) -> Option<LocationLink> {
    let row = rope.offset_to_point(offset).row;
    let start = rope.line_start_offset(row);
    let line = rope.slice_line(row).to_string();
    let col = offset.checked_sub(start)?;
    let (range, url) = crate::term_links::links(&line, |_| false).into_iter().find_map(|(r, link)| match link {
        crate::term_links::Link::Url(url) if r.start <= col && col < r.end => Some((r, url)),
        _ => None,
    })?;
    let uri: lsp_types::Uri = url.parse().ok()?;
    let origin = lsp_types::Range::new(rope.offset_to_position(start + range.start), rope.offset_to_position(start + range.end));
    Some(LocationLink { origin_selection_range: Some(origin), target_uri: uri, target_range: Default::default(), target_selection_range: Default::default() })
}

/// Web addresses only, for files without a language server.
pub struct Links;

impl DefinitionProvider for Links {
    fn definitions(&self, rope: &Rope, offset: usize, _: &mut Window, _: &mut App) -> Task<Result<Vec<LocationLink>>> {
        Task::ready(Ok(url_at(rope, offset).into_iter().collect()))
    }
}

impl DefinitionProvider for Provider {
    fn definitions(
        &self,
        rope: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<LocationLink>>> {
        if let Some(link) = url_at(rope, offset) {
            return Task::ready(Ok(vec![link]));
        }
        let params = self.0.position_params(rope, offset);
        let client = self.0.client.clone();
        let word = rope.word_range(offset).map(|r| {
            let a = rope.offset_to_position(r.start);
            let b = rope.offset_to_position(r.end);
            lsp_types::Range::new(a, b)
        });
        cx.background_spawn(async move {
            let value = client.request("textDocument/definition", params).await?;
            if value.is_null() {
                return Ok(vec![]);
            }
            let resp: GotoDefinitionResponse = serde_json::from_value(value)?;
            Ok(match resp {
                GotoDefinitionResponse::Scalar(loc) => vec![LocationLink {
                    origin_selection_range: word,
                    target_uri: loc.uri,
                    target_range: loc.range,
                    target_selection_range: loc.range,
                }],
                GotoDefinitionResponse::Array(locs) => locs
                    .into_iter()
                    .map(|loc| LocationLink {
                        origin_selection_range: word,
                        target_uri: loc.uri,
                        target_range: loc.range,
                        target_selection_range: loc.range,
                    })
                    .collect(),
                GotoDefinitionResponse::Link(links) => links,
            })
        })
    }
}

/// The part of `old` that differs from `new`, and what replaces it in `new`:
/// what's left between their common start and common end. Both ends are on
/// character boundaries and never between a `\r` and its `\n`, so they make
/// valid LSP positions.
pub fn changed_span(old: &str, new: &str) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
    let (o, n) = (old.as_bytes(), new.as_bytes());
    // Slice equality skips long runs in blocks, leaving at most one
    // partial block to examine byte by byte on either side of the edit.
    const BLOCK: usize = 256;
    let blocks = o.chunks_exact(BLOCK).zip(n.chunks_exact(BLOCK)).take_while(|(a,b)| a == b).count();
    let mut start = blocks * BLOCK;
    start += o[start..].iter().zip(&n[start..]).take_while(|(a,b)| a == b).count();
    while start > 0 && (!old.is_char_boundary(start) || !new.is_char_boundary(start) || o[start - 1] == b'\r') {
        start -= 1;
    }
    let room = o.len().min(n.len()) - start;
    let blocks = o.rchunks_exact(BLOCK).zip(n.rchunks_exact(BLOCK)).take(room / BLOCK).take_while(|(a,b)| a == b).count();
    let mut end = blocks * BLOCK;
    end += o[..o.len()-end].iter().rev().zip(n[..n.len()-end].iter().rev()).take(room-end).take_while(|(a,b)| a == b).count();
    while end > 0
        && (!old.is_char_boundary(o.len() - end)
            || !new.is_char_boundary(n.len() - end)
            || (o[o.len() - end] == b'\n' && o.len() - end > 0 && o[o.len() - end - 1] == b'\r'))
    {
        end -= 1;
    }
    (start..o.len() - end, start..n.len() - end)
}

/// The LSP position of byte `offset` in `text`. Columns count UTF-16 code
/// units, the encoding QStar announces to every server.
pub fn to_position(text: &str, offset: usize) -> lsp_types::Position {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let before = &text[..offset];
    let line = before.matches('\n').count();
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let character: usize = text[line_start..offset].chars().map(char::len_utf16).sum();
    lsp_types::Position::new(line as u32, character as u32)
}

/// The byte offset of an LSP position in `text`. A column past the end of
/// its line (or a line past the end of the text) is clamped.
pub fn to_offset(text: &str, pos: lsp_types::Position) -> usize {
    let mut start = 0;
    for _ in 0..pos.line {
        match text[start..].find('\n') {
            Some(i) => start += i + 1,
            None => return text.len(),
        }
    }
    let end = text[start..].find('\n').map_or(text.len(), |i| start + i);
    let line = &text[start..end];
    let line = line.strip_suffix('\r').unwrap_or(line);
    let mut units = 0usize;
    for (i, c) in line.char_indices() {
        if units >= pos.character as usize {
            return start + i;
        }
        units += c.len_utf16();
    }
    start + line.len()
}

/// `edits` as byte ranges into `text`, sorted, with no two starting at the
/// same place: inserts the server stacked on one spot are joined in the
/// order it sent them (the order the protocol says they go in).
pub fn edit_ranges(text: &str, edits: &[TextEdit]) -> Vec<(std::ops::Range<usize>, String)> {
    let mut ranges: Vec<(usize, std::ops::Range<usize>, &str)> = edits
        .iter()
        .enumerate()
        .map(|(ix, e)| {
            let a = to_offset(text, e.range.start);
            let b = to_offset(text, e.range.end).max(a);
            (ix, a..b, e.new_text.as_str())
        })
        .collect();
    ranges.sort_by_key(|(ix, r, _)| (r.start, *ix));
    let mut out: Vec<(std::ops::Range<usize>, String)> = Vec::with_capacity(ranges.len());
    for (_, range, new) in ranges {
        match out.last_mut() {
            Some((last, joined)) if last.start == range.start => {
                last.end = last.end.max(range.end);
                joined.push_str(new);
            }
            _ => out.push((range, new.to_string())),
        }
    }
    out
}

/// `text` with `edits` applied.
pub fn apply_edits(text: &str, edits: &[TextEdit]) -> String {
    let mut out = text.to_string();
    for (range, new) in edit_ranges(text, edits).into_iter().rev() {
        out.replace_range(range, &new);
    }
    out
}

/// A file's real path (symlinks resolved), or the path as given when it
/// doesn't exist.
pub fn real_path(path: PathBuf) -> PathBuf {
    use crate::util::Canonical as _;
    path.canon().unwrap_or(path)
}

/// The text edits in a workspace edit, grouped by file in the order the
/// server listed them. A file a server names twice (clangd reports both
/// `/var/…` and `/private/var/…` on macOS) is one file, and an edit it
/// repeats is applied once. File creates, renames and deletes are not asked
/// for (QStar doesn't announce `resourceOperations`), so they're skipped.
pub fn file_edits(edit: &WorkspaceEdit) -> Vec<(PathBuf, Vec<TextEdit>)> {
    use lsp_types::{DocumentChangeOperation, DocumentChanges, OneOf};
    let mut out: Vec<(PathBuf, Vec<TextEdit>)> = Vec::new();
    let mut push = |uri: &lsp_types::Uri, edits: Vec<TextEdit>| {
        let Some(path) = uri_to_path(uri.as_str()).map(real_path) else { return };
        let list = match out.iter_mut().position(|(p, _)| *p == path) {
            Some(ix) => &mut out[ix].1,
            None => {
                out.push((path, Vec::new()));
                &mut out.last_mut().unwrap().1
            }
        };
        for e in edits {
            if !list.contains(&e) {
                list.push(e);
            }
        }
    };
    let plain = |edits: &[OneOf<TextEdit, lsp_types::AnnotatedTextEdit>]| -> Vec<TextEdit> {
        edits
            .iter()
            .map(|e| match e {
                OneOf::Left(t) => t.clone(),
                OneOf::Right(a) => a.text_edit.clone(),
            })
            .collect()
    };
    // `documentChanges` wins over `changes` when a server sends both.
    match &edit.document_changes {
        Some(DocumentChanges::Edits(docs)) => {
            for d in docs {
                push(&d.text_document.uri, plain(&d.edits));
            }
        }
        Some(DocumentChanges::Operations(ops)) => {
            for op in ops {
                if let DocumentChangeOperation::Edit(d) = op {
                    push(&d.text_document.uri, plain(&d.edits));
                }
            }
        }
        None => {
            if let Some(changes) = &edit.changes {
                // A map has no order; sort so the result is stable.
                let mut changes: Vec<_> = changes.iter().collect();
                changes.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
                for (uri, edits) in changes {
                    push(uri, edits.clone());
                }
            }
        }
    }
    out
}

/// A `textDocument/codeAction` answer as code actions: bare commands become
/// actions that run them, actions the server marks disabled are dropped,
/// and the server's preferred fixes go first.
pub fn code_actions_from(value: Value) -> Vec<CodeAction> {
    let list: Vec<CodeActionOrCommand> = serde_json::from_value(value).unwrap_or_default();
    let mut actions: Vec<CodeAction> = list
        .into_iter()
        .map(|item| match item {
            CodeActionOrCommand::CodeAction(a) => a,
            CodeActionOrCommand::Command(c) => CodeAction { title: c.title.clone(), command: Some(c), ..Default::default() },
        })
        .filter(|a| a.disabled.is_none())
        .collect();
    actions.sort_by_key(|a| a.is_preferred != Some(true));
    actions
}

/// `text` with Markdown's special characters escaped.
fn md_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\`*_[]<>#|~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn doc_text(doc: &lsp_types::Documentation) -> String {
    match doc {
        lsp_types::Documentation::String(s) => s.trim().to_string(),
        lsp_types::Documentation::MarkupContent(m) => m.value.trim().to_string(),
    }
}

/// Signature help as Markdown for the hover popup: the active signature
/// with the parameter being typed in bold, then that parameter's and the
/// function's docs. `None` when the server has nothing to show.
pub fn signature_markdown(help: &lsp_types::SignatureHelp) -> Option<String> {
    let count = help.signatures.len();
    let index = (help.active_signature.unwrap_or(0) as usize).min(count.checked_sub(1)?);
    let sig = &help.signatures[index];
    let label = sig.label.as_str();
    let param_ix = sig.active_parameter.or(help.active_parameter).unwrap_or(0) as usize;
    let param = sig.parameters.as_ref().and_then(|p| p.get(param_ix));
    // Where the parameter sits in the label, in bytes.
    let span = param.and_then(|p| match &p.label {
        lsp_types::ParameterLabel::Simple(name) if !name.is_empty() => {
            let after = label.find('(').map_or(0, |i| i + 1);
            label[after..].find(name.as_str()).map(|i| after + i..after + i + name.len()).or_else(|| label.find(name.as_str()).map(|i| i..i + name.len()))
        }
        lsp_types::ParameterLabel::LabelOffsets([a, b]) => {
            let byte = |units: u32| {
                let mut n = 0u32;
                for (i, c) in label.char_indices() {
                    if n >= units {
                        return Some(i);
                    }
                    n += c.len_utf16() as u32;
                }
                (n >= units).then_some(label.len())
            };
            Some(byte(*a)?..byte(*b)?).filter(|r| r.start < r.end)
        }
        _ => None,
    });
    let mut out = String::new();
    if count > 1 {
        out.push_str(&format!("{} of {count}  ", index + 1));
    }
    match span {
        Some(r) => out.push_str(&format!("{}**{}**{}", md_escape(&label[..r.start]), md_escape(&label[r.clone()]), md_escape(&label[r.end..]))),
        None => out.push_str(&md_escape(label)),
    }
    if let Some(doc) = param.and_then(|p| p.documentation.as_ref()).map(doc_text).filter(|d| !d.is_empty()) {
        out.push_str("\n\n");
        out.push_str(&doc);
    }
    if let Some(doc) = sig.documentation.as_ref().map(doc_text).filter(|d| !d.is_empty()) {
        let doc: String = if doc.chars().count() > 700 { doc.chars().take(700).chain(['…']).collect() } else { doc };
        out.push_str("\n\n");
        out.push_str(&doc);
    }
    Some(out)
}

/// Applies a workspace edit to open tabs and files on disk (the workspace
/// supplies it).
pub type ApplyEdit = Rc<dyn Fn(WorkspaceEdit, &mut Window, &mut App)>;

/// Quick fixes and refactorings (⌘. / Ctrl+.) from the language server.
pub struct QuickFixes {
    pub doc: Rc<Document>,
    pub apply: ApplyEdit,
}

impl CodeActionProvider for QuickFixes {
    fn id(&self) -> SharedString {
        "lsp".into()
    }

    fn code_actions(
        &self,
        state: Entity<EditorState>,
        range: std::ops::Range<usize>,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<CodeAction>>> {
        let text = state.read(cx).value().to_string();
        self.doc.sync(&text);
        let start = to_position(&text, range.start);
        let end = to_position(&text, range.end);
        // The diagnostics on the lines in question tell the server what to fix.
        let diagnostics: Vec<lsp_types::Diagnostic> = self
            .doc
            .diagnostics
            .lock()
            .map(|d| {
                d.iter()
                    .filter(|d| d.range.start.line <= end.line && d.range.end.line >= start.line)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let params = json!({
            "textDocument": {"uri": self.doc.uri},
            "range": {"start": start, "end": end},
            "context": {"diagnostics": diagnostics, "triggerKind": 1}
        });
        let client = self.doc.client.clone();
        cx.background_spawn(async move {
            let value = client.request("textDocument/codeAction", params).await?;
            Ok(code_actions_from(value))
        })
    }

    fn perform_code_action(
        &self,
        _: Entity<EditorState>,
        action: CodeAction,
        _: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<()>> {
        let client = self.doc.client.clone();
        let apply = self.apply.clone();
        window.spawn(cx, async move |cx| {
            let mut action = action;
            // Servers may leave the edit out of the list and fill it in on request.
            if action.edit.is_none() && action.command.is_none() && action.data.is_some() {
                let value = client.clone().request("codeAction/resolve", serde_json::to_value(&action)?).await?;
                action = serde_json::from_value(value)?;
            }
            if let Some(edit) = action.edit.take() {
                cx.update(|window, cx| apply(edit, window, cx))?;
            }
            if let Some(command) = action.command {
                // The server answers with `workspace/applyEdit` when the
                // command changes files.
                client
                    .request(
                        "workspace/executeCommand",
                        json!({"command": command.command, "arguments": command.arguments.unwrap_or_default()}),
                    )
                    .await?;
            }
            Ok(())
        })
    }
}

#[allow(dead_code)]
fn parse_uri(s: &str) -> Option<lsp_types::Uri> {
    lsp_types::Uri::from_str(s).ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn css_and_html_servers_get_settings_they_can_read() {
        // On `null` both stop checking, and show no errors: see `setting`.
        assert_eq!(super::setting("css", "css"), serde_json::json!({}));
        assert_eq!(super::setting("html", "css"), serde_json::json!({}));
        assert!(super::setting("html", "js/ts")["implicitProjectConfig"].is_object());
        assert!(super::setting("basedpyright", "python").is_null());
    }

    #[test]
    fn web_addresses_under_the_cursor() {
        let rope = super::Rope::from("fn a() {}\n// see https://example.com/docs/a_(b). and more\n");
        let text = rope.to_string();
        let at = text.find("example").unwrap();
        let link = super::url_at(&rope, at).expect("a link");
        assert_eq!(link.target_uri.as_str(), "https://example.com/docs/a_(b)");
        let r = link.origin_selection_range.unwrap();
        assert_eq!((r.start.line, r.start.character, r.end.character), (1, 7, 37));
        // The trailing period and the words after aren't part of it.
        assert!(super::url_at(&rope, text.find("). and").unwrap() + 1).is_none());
        assert!(super::url_at(&rope, text.find("more").unwrap()).is_none());
        assert!(super::url_at(&rope, 2).is_none());
        // The first character and the last one count.
        assert!(super::url_at(&rope, text.find("https").unwrap()).is_some());
        assert!(super::url_at(&rope, text.find("). and").unwrap()).is_some());
    }

    #[test]
    fn semantic_names_are_theme_names() {
        for (server, theme) in [("parameter", "variable"), ("class", "type"), ("macro", "function.macro"), ("enumMember", "variant"), ("method", "function"), ("unknownThing", "")] {
            assert_eq!(super::semantic_name(server), theme, "{server}");
        }
    }
    use super::*;

    #[test]
    fn percent_before_multibyte_char_does_not_panic() {
        assert_eq!(uri_to_path_for("file:///tmp/%a€.txt", false).unwrap(), "/tmp/%a€.txt");
    }

    #[test]
    fn windows_uris() {
        assert_eq!(path_to_uri_for("C:\\Users\\me\\my app\\main.rs", true), "file:///C:/Users/me/my%20app/main.rs");
        assert_eq!(path_to_uri_for("\\\\server\\share\\a.c", true), "file://server/share/a.c");
        let back = |u: &str| uri_to_path_for(u, true).unwrap();
        assert_eq!(back("file:///C:/Users/me/my%20app/main.rs"), "C:\\Users\\me\\my app\\main.rs");
        // As servers send them: lower-case drive, encoded colon.
        assert_eq!(back("file:///c%3A/Users/me/a.rs"), "C:\\Users\\me\\a.rs");
        assert_eq!(back("file://server/share/a.c"), "\\\\server\\share\\a.c");
        assert_eq!(path_to_uri_for("/tmp/my dir/main.rs", false), "file:///tmp/my%20dir/main.rs");
    }

    #[test]
    #[cfg(unix)]
    fn uri_round_trip() {
        let p = Path::new("/tmp/my dir/main.rs");
        let uri = path_to_uri(p);
        assert_eq!(uri, "file:///tmp/my%20dir/main.rs");
        assert_eq!(uri_to_path(&uri).unwrap(), p);
    }

    /// Real round trip against clangd when it's installed (Xcode ships it).
    #[test]
    fn clangd_reports_diagnostics_and_completes() {
        let Some((spec, bin)) = resolve("c") else {
            eprintln!("clangd not installed; skipping");
            return;
        };
        let dir = std::env::temp_dir().join(format!("qstar-lsp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("main.c");
        let text = "int main(void) {\n  int value = 1;\n  return undefined_name;\n}\n";
        std::fs::write(&file, text).unwrap();
        let (tx, rx) = smol::channel::unbounded();
        let client = LspClient::start(spec, &bin, &dir, &[], tx).expect("clangd starts");
        let _doc = Document::open(client.clone(), &file, "c", text);
        let got = smol::block_on(async {
            smol::future::or(
                async {
                    while let Ok(event) = rx.recv().await {
                        if let ServerEvent::Diagnostics { uri, diagnostics } = event
                            && uri.ends_with("main.c")
                            && !diagnostics.is_empty()
                        {
                            return Some(diagnostics);
                        }
                    }
                    None
                },
                // Generous: clangd's first start on a busy Windows runner
                // can take a while. It returns as soon as they arrive.
                async {
                    smol::Timer::after(Duration::from_secs(60)).await;
                    None
                },
            )
            .await
        });
        let diagnostics = got.expect("diagnostics from clangd");
        assert!(diagnostics.iter().any(|d| d.message.contains("undefined_name")));

        // Completion at "  return " + "va" should offer `value`.
        let completion = smol::block_on(client.clone().request(
            "textDocument/completion",
            json!({"textDocument": {"uri": path_to_uri(&file)}, "position": {"line": 1, "character": 6}}),
        ));
        assert!(completion.is_ok(), "completion request failed: {completion:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Real round trip against a Python server when one is installed.
    #[test]
    fn python_server_reports_diagnostics_and_hover() {
        let Some((spec, bin)) = resolve("python") else {
            eprintln!("no Python language server installed; skipping");
            return;
        };
        let dir = std::env::temp_dir().join(format!("qstar-py-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("app.py");
        let text = "def greet(name: str) -> str:\n    return 'hi ' + name\n\nprint(greet('a'))\nprint(undefined_name)\n";
        std::fs::write(&file, text).unwrap();
        let (tx, rx) = smol::channel::unbounded();
        let client = LspClient::start(spec, &bin, &dir, &[], tx).expect("python server starts");
        let _doc = Document::open(client.clone(), &file, "python", text);
        let diagnostics = smol::block_on(async {
            smol::future::or(
                async {
                    while let Ok(event) = rx.recv().await {
                        if let ServerEvent::Diagnostics { uri, diagnostics } = event
                            && uri.ends_with("app.py")
                            && !diagnostics.is_empty()
                        {
                            return Some(diagnostics);
                        }
                    }
                    None
                },
                async {
                    smol::Timer::after(Duration::from_secs(30)).await;
                    None
                },
            )
            .await
        })
        .expect("diagnostics from the Python server");
        assert!(diagnostics.iter().any(|d| d.message.contains("undefined_name")), "{diagnostics:?}");

        // Hover over `greet` on line 4 should describe the function.
        let hover = smol::block_on(client.clone().request(
            "textDocument/hover",
            json!({"textDocument": {"uri": path_to_uri(&file)}, "position": {"line": 3, "character": 7}}),
        ))
        .expect("hover response");
        assert!(hover.to_string().contains("greet"), "{hover}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Replays the change `sync` would send onto `old` the way a server
    /// does (positions to offsets), checking it gives `new`.
    fn apply_sync(old: &str, new: &str) -> String {
        let (o, n) = changed_span(old, new);
        let (start, end) = (to_position(old, o.start), to_position(old, o.end));
        let (a, b) = (to_offset(old, start), to_offset(old, end));
        format!("{}{}{}", &old[..a], &new[n], &old[b..])
    }

    #[test]
    fn incremental_changes_rebuild_the_new_text() {
        let cases = [
            ("let x = 1;\nlet y = 2;\n", "let x = 1;\nlet yy = 2;\n"),
            ("abc", "abcd"),
            ("abcd", "abc"),
            ("", "hello\n"),
            ("hello\n", ""),
            ("aaaa", "aaaaaa"),
            ("é😀a\n", "é😀😀a\n"),
            ("x = \"中文\";\n", "x = \"中文字\";\n"),
            ("a\r\nb\r\n", "a\r\nc\r\nb\r\n"),
            ("a\r\nb", "ab"),
            ("a\nb", "a\r\nb"),
            ("😀", "😁"),
        ];
        for (old, new) in cases {
            assert_eq!(apply_sync(old, new), new, "{old:?} -> {new:?}");
        }
        for size in [255, 256, 257, 511, 512, 513, 600_000] {
            let prefix = "x".repeat(size);
            let suffix = "y".repeat(size);
            let a = format!("{prefix}😀\r\n{suffix}");
            let b = format!("{prefix}😁中\r\n{suffix}");
            assert_eq!(apply_sync(&a, &b), b);
            assert_eq!(apply_sync(&b, &a), a);
        }
        // Random edits on a text with multibyte characters and CRLF lines.
        let mut seed = 7u64;
        let mut next = |m: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % m as u64) as usize
        };
        // (No lone `\r`: QStar's positions, like most editors', break lines
        // only at `\n`.)
        let pieces = ["a", "é", "😀", "\n", "\r\n", " ", "中"];
        for _ in 0..2000 {
            let old: String = (0..next(12)).map(|_| pieces[next(pieces.len())]).collect();
            let mut new = old.clone();
            let cut: Vec<usize> = (0..=new.len()).filter(|&i| new.is_char_boundary(i)).collect();
            let (x, y) = (cut[next(cut.len())], cut[next(cut.len())]);
            let insert: String = (0..next(4)).map(|_| pieces[next(pieces.len())]).collect();
            new.replace_range(x.min(y)..x.max(y), &insert);
            assert_eq!(apply_sync(&old, &new), new, "{old:?} -> {new:?}");
        }
    }

    #[test]
    fn positions_count_utf16_units() {
        let text = "a\n😀b = 1\r\nlast";
        // 😀 is two UTF-16 units and four bytes.
        let b = text.find('b').unwrap();
        assert_eq!(to_position(text, b), lsp_types::Position::new(1, 2));
        assert_eq!(to_offset(text, lsp_types::Position::new(1, 2)), b);
        // Columns past the end clamp before the line break (and the \r).
        assert_eq!(to_offset(text, lsp_types::Position::new(1, 99)), text.find('\r').unwrap());
        assert_eq!(to_offset(text, lsp_types::Position::new(9, 0)), text.len());
        assert_eq!(to_position(text, text.len()), lsp_types::Position::new(2, 4));
        // An offset inside a character backs up to its start.
        assert_eq!(to_position(text, 3), lsp_types::Position::new(1, 0));
        // Every place a cursor can be survives the round trip (a line
        // break's own position isn't one).
        for (i, c) in text.char_indices().filter(|(_, c)| *c != '\n') {
            assert_eq!(to_offset(text, to_position(text, i)), i, "offset {i} ({c:?})");
        }
    }

    fn edit(l0: u32, c0: u32, l1: u32, c1: u32, new: &str) -> TextEdit {
        TextEdit::new(lsp_types::Range::new(lsp_types::Position::new(l0, c0), lsp_types::Position::new(l1, c1)), new.into())
    }

    #[test]
    fn edits_apply_from_the_end_and_keep_insert_order() {
        let text = "let a = 1;\nprint(a);\n";
        let edits = vec![edit(1, 6, 1, 7, "count"), edit(0, 4, 0, 5, "count")];
        assert_eq!(apply_edits(text, &edits), "let count = 1;\nprint(count);\n");
        // Two inserts at one spot go in the order they were sent.
        let edits = vec![edit(0, 0, 0, 0, "use a;\n"), edit(0, 0, 0, 0, "use b;\n")];
        assert_eq!(apply_edits(text, &edits), "use a;\nuse b;\nlet a = 1;\nprint(a);\n");
        let ranges = edit_ranges(text, &edits);
        assert_eq!(ranges, vec![(0..0, "use a;\nuse b;\n".to_string())]);
        // An insert followed by a replacement at the same start.
        let edits = vec![edit(0, 4, 0, 4, "mut "), edit(0, 4, 0, 5, "b")];
        assert_eq!(apply_edits(text, &edits), "let mut b = 1;\nprint(a);\n");
    }

    #[test]
    fn workspace_edits_group_by_file() {
        let value = json!({
            "changes": {
                "file:///tmp/b.rs": [{"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}}, "newText": "B"}],
                "file:///tmp/a.rs": [{"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}}, "newText": "A"}]
            }
        });
        let edit: WorkspaceEdit = serde_json::from_value(value).unwrap();
        let files = file_edits(&edit);
        assert_eq!(files.len(), 2);
        assert!(files[0].0.ends_with("a.rs") && files[1].0.ends_with("b.rs"));

        // documentChanges wins, annotated edits included, same file merged.
        let value = json!({
            "changes": {"file:///tmp/ignored.rs": []},
            "documentChanges": [
                {"textDocument": {"uri": "file:///tmp/a.rs", "version": 3},
                 "edits": [{"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}}, "newText": "X", "annotationId": "r"}]},
                {"textDocument": {"uri": "file:///tmp/a.rs", "version": 3},
                 "edits": [{"range": {"start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 1}}, "newText": "Y"}]}
            ]
        });
        let edit: WorkspaceEdit = serde_json::from_value(value).unwrap();
        let files = file_edits(&edit);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].1.iter().map(|e| e.new_text.as_str()).collect::<Vec<_>>(), ["X", "Y"]);
    }

    #[test]
    fn signature_help_marks_the_active_parameter() {
        let help: lsp_types::SignatureHelp = serde_json::from_value(json!({
            "signatures": [{
                "label": "add(a_num: int, b: int) -> int",
                "documentation": "Adds two numbers.",
                "parameters": [{"label": "a_num: int"}, {"label": [16, 22], "documentation": {"kind": "markdown", "value": "The second one."}}]
            }],
            "activeSignature": 0,
            "activeParameter": 1
        }))
        .unwrap();
        assert_eq!(
            signature_markdown(&help).unwrap(),
            "add(a\\_num: int, **b: int**) -\\> int\n\nThe second one.\n\nAdds two numbers."
        );
        // A parameter named like the function is found inside the brackets.
        let help: lsp_types::SignatureHelp = serde_json::from_value(json!({
            "signatures": [{"label": "f(f)", "parameters": [{"label": "f"}]}, {"label": "f()"}],
            "activeParameter": 0
        }))
        .unwrap();
        assert_eq!(signature_markdown(&help).unwrap(), "1 of 2  f(**f**)");
        let none: lsp_types::SignatureHelp = serde_json::from_value(json!({"signatures": []})).unwrap();
        assert_eq!(signature_markdown(&none), None);
    }

    #[test]
    fn code_action_lists() {
        let value = json!([
            {"title": "Run command", "command": "x.run", "arguments": [1]},
            {"title": "Not here", "disabled": {"reason": "no"}},
            {"title": "Best fix", "kind": "quickfix", "isPreferred": true, "edit": {"changes": {}}},
            {"title": "Extract", "kind": "refactor.extract", "data": 7}
        ]);
        let actions = code_actions_from(value);
        let titles: Vec<_> = actions.iter().map(|a| a.title.as_str()).collect();
        assert_eq!(titles, ["Best fix", "Run command", "Extract"]);
        assert_eq!(actions[1].command.as_ref().map(|c| c.command.as_str()), Some("x.run"));
        assert!(code_actions_from(Value::Null).is_empty());
    }

    /// Wait for `uri_end`'s first non-empty diagnostics.
    fn first_diagnostics(rx: &smol::channel::Receiver<ServerEvent>, uri_end: &str, secs: u64) -> Option<Vec<lsp_types::Diagnostic>> {
        smol::block_on(async {
            smol::future::or(
                async {
                    while let Ok(event) = rx.recv().await {
                        if let ServerEvent::Diagnostics { uri, diagnostics } = event {
                            if uri.ends_with(uri_end) && !diagnostics.is_empty() {
                                return Some(diagnostics);
                            }
                        }
                    }
                    None
                },
                async {
                    smol::Timer::after(Duration::from_secs(secs)).await;
                    None
                },
            )
            .await
        })
    }

    /// References, rename and quick fixes against clangd (Xcode ships it).
    #[test]
    fn clangd_references_rename_and_quick_fix() {
        let Some((spec, bin)) = resolve("c") else {
            eprintln!("clangd not installed; skipping");
            return;
        };
        let dir = std::env::temp_dir().join(format!("qstar-lsp-code-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // As QStar opens folders: by their real path.
        let dir = real_path(dir);
        let file = dir.join("main.c");
        let text = "int add(int a, int b) { return a + b; }\nint main(void) {\n  int total = add(1, 2);\n  total = add(total, 3)\n  return total;\n}\n";
        std::fs::write(&file, text).unwrap();
        let (tx, rx) = smol::channel::unbounded();
        let client = LspClient::start(spec, &bin, &dir, &[], tx).expect("clangd starts");
        let doc = Document::open(client.clone(), &file, "c", text);
        let diagnostics = first_diagnostics(&rx, "main.c", 60).expect("diagnostics from clangd");
        doc.set_diagnostics(&diagnostics);

        // Every use of `add`, declaration included.
        let at_add = text.find("add(1").unwrap();
        let mut params = doc.at(text, at_add);
        params["context"] = json!({"includeDeclaration": true});
        let refs: Vec<lsp_types::Location> =
            serde_json::from_value(smol::block_on(client.clone().request("textDocument/references", params)).unwrap()).unwrap();
        let mut places: Vec<_> = refs
            .iter()
            .map(|r| (uri_to_path(r.uri.as_str()).map(real_path), r.range.start.line, r.range.start.character))
            .collect();
        places.sort();
        places.dedup();
        assert_eq!(places.len(), 3, "{refs:?}");

        // Rename `total` everywhere.
        let at_total = text.find("total").unwrap() + 2;
        let prepared = smol::block_on(client.clone().request("textDocument/prepareRename", doc.at(text, at_total))).unwrap();
        assert!(!prepared.is_null(), "prepareRename: {prepared}");
        let mut params = doc.at(text, at_total);
        params["newName"] = json!("sum");
        let edit: WorkspaceEdit =
            serde_json::from_value(smol::block_on(client.clone().request("textDocument/rename", params)).unwrap()).unwrap();
        let files = file_edits(&edit);
        assert_eq!(files.len(), 1);
        let renamed = apply_edits(text, &files[0].1);
        assert_eq!(renamed.matches("sum").count(), 4, "{renamed}");
        assert!(!renamed.contains("total"), "{renamed}");

        // The missing `;` after line 4 has a fix, offered with the cursor on
        // its squiggle (clangd puts that on the next line's `return`).
        let squiggle = diagnostics.iter().find(|d| d.message.contains("';'")).expect("a missing-; error").range;
        let cursor = squiggle.start.line;
        let fixes: Vec<_> = diagnostics.iter().filter(|d| d.range.start.line <= cursor && d.range.end.line >= cursor).cloned().collect();
        let at = to_offset(text, squiggle.start) + 1;
        let value = smol::block_on(client.clone().request(
            "textDocument/codeAction",
            json!({
                "textDocument": {"uri": doc.uri},
                "range": {"start": to_position(text, at), "end": to_position(text, at)},
                "context": {"diagnostics": fixes, "triggerKind": 1}
            }),
        ))
        .unwrap();
        let actions = code_actions_from(value);
        let fix = actions.iter().find(|a| a.edit.is_some()).unwrap_or_else(|| panic!("no fix with an edit: {actions:?}"));
        let fixed = apply_edits(text, &file_edits(fix.edit.as_ref().unwrap())[0].1);
        assert!(fixed.contains("add(total, 3);"), "{}: {fixed}", fix.title);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// References and rename across two files with a Python server.
    #[test]
    fn python_server_renames_across_files() {
        let Some((spec, bin)) = resolve("python") else {
            eprintln!("no Python language server installed; skipping");
            return;
        };
        let dir = std::env::temp_dir().join(format!("qstar-py-code-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let lib = dir.join("lib.py");
        let app = dir.join("app.py");
        let lib_text = "def greet(name: str) -> str:\n    return 'hi ' + name\n";
        let app_text = "from lib import greet\n\nprint(greet('a'))\nprint(greet('b'))\n";
        std::fs::write(&lib, lib_text).unwrap();
        std::fs::write(&app, app_text).unwrap();
        let (tx, _rx) = smol::channel::unbounded();
        let client = LspClient::start(spec, &bin, &dir, &[], tx).expect("python server starts");
        let doc = Document::open(client.clone(), &app, "python", app_text);
        let at = app_text.find("greet('a')").unwrap();
        // The server may still be indexing: ask until the other file shows up.
        let mut refs: Vec<lsp_types::Location> = Vec::new();
        for _ in 0..30 {
            let mut params = doc.at(app_text, at);
            params["context"] = json!({"includeDeclaration": true});
            refs = serde_json::from_value(smol::block_on(client.clone().request("textDocument/references", params)).unwrap()).unwrap_or_default();
            if refs.iter().any(|r| r.uri.as_str().ends_with("lib.py")) {
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        assert!(refs.len() >= 4, "{refs:?}");
        let mut params = doc.at(app_text, at);
        params["newName"] = json!("welcome");
        let edit: WorkspaceEdit =
            serde_json::from_value(smol::block_on(client.clone().request("textDocument/rename", params)).unwrap()).unwrap();
        let files = file_edits(&edit);
        let new_lib = files.iter().find(|(p, _)| p.ends_with("lib.py")).map(|(_, e)| apply_edits(lib_text, e)).expect("lib.py edited");
        let new_app = files.iter().find(|(p, _)| p.ends_with("app.py")).map(|(_, e)| apply_edits(app_text, e)).expect("app.py edited");
        assert!(new_lib.starts_with("def welcome(name"), "{new_lib}");
        // Signature help inside a call.
        let typed = format!("{app_text}print(greet(");
        let sig = smol::block_on(client.clone().request("textDocument/signatureHelp", doc.at(&typed, typed.len()))).unwrap();
        let help: lsp_types::SignatureHelp = serde_json::from_value(sig).expect("signature help parses");
        assert!(signature_markdown(&help).unwrap().contains("**name: str**"), "{help:?}");
        assert_eq!(new_app, "from lib import welcome\n\nprint(welcome('a'))\nprint(welcome('b'))\n");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn known_languages_have_candidates() {
        for l in ["rust", "python", "typescript", "go", "cpp", "swift"] {
            assert!(!candidates(l).is_empty(), "{l}");
        }
        assert!(candidates("text").is_empty());
    }
}
