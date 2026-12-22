//! The real `saule-lsp` binary, driven over stdio the way an editor drives it.
//!
//! The other suites call the analysis directly, which cannot see the failures
//! this one exists for: a file changing underneath the server, an importer
//! left showing yesterday's errors, a request answered from a stale buffer.
//! Those live in the handlers and the invalidation between them.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tower_lsp_server::ls_types::Uri;

const CREATED: i32 = 1;
const CHANGED: i32 = 2;
const DELETED: i32 = 3;

struct Server {
    child: Child,
    stdin: ChildStdin,
    incoming: Receiver<Value>,
    next_id: i64,
    versions: HashMap<String, i64>,
    diagnostics: HashMap<String, Vec<Value>>,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Built by the URL crate rather than by hand: a Windows path is not a URI
/// with `file://` in front of it, and `canonicalize` hands back `\\?\C:\…`.
fn uri(path: &Path) -> String {
    Uri::from_file_path(path)
        .expect("test paths are absolute")
        .to_string()
}

impl Server {
    fn start(root: Option<&Path>) -> Server {
        let mut child = Command::new(env!("CARGO_BIN_EXE_saule-lsp"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("start saule-lsp");
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, incoming) = channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let line = line.trim();
                    if line.is_empty() {
                        break;
                    }
                    if let Some(n) = line.strip_prefix("Content-Length:") {
                        length = n.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                if reader.read_exact(&mut body).is_err() {
                    return;
                }
                if tx.send(serde_json::from_slice(&body).unwrap()).is_err() {
                    return;
                }
            }
        });
        let mut server = Server {
            child,
            stdin,
            incoming,
            next_id: 1,
            versions: HashMap::new(),
            diagnostics: HashMap::new(),
        };
        let root_uri = root.map(uri);
        server.request(
            "initialize",
            json!({
                "processId": null,
                "rootUri": root_uri,
                "capabilities": {
                    "workspace": {"didChangeWatchedFiles": {"dynamicRegistration": true}},
                },
            }),
        );
        server.notify("initialized", json!({}));
        server.settle();
        server
    }

    fn send(&mut self, message: &Value) {
        let body = message.to_string();
        write!(self.stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        self.stdin.flush().unwrap();
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    /// Take in one message, answering anything the server asks of us.
    fn handle(&mut self, message: Value) -> Option<Value> {
        if message.get("method").is_some() && message.get("id").is_some() {
            let id = message["id"].clone();
            self.send(&json!({"jsonrpc": "2.0", "id": id, "result": null}));
            return None;
        }
        if message["method"] == "textDocument/publishDiagnostics" {
            let params = &message["params"];
            self.diagnostics.insert(
                params["uri"].as_str().unwrap().to_string(),
                params["diagnostics"].as_array().unwrap().clone(),
            );
            return None;
        }
        message.get("id").is_some().then_some(message)
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            let Ok(message) = self.incoming.recv_timeout(Duration::from_millis(200)) else {
                continue;
            };
            if let Some(response) = self.handle(message)
                && response["id"] == id
            {
                return response["result"].clone();
            }
        }
        panic!("no response to {method}");
    }

    /// Everything already sent has been handled once this much silence has
    /// passed. Notifications carry no acknowledgement to wait on instead.
    fn settle(&mut self) {
        while let Ok(message) = self.incoming.recv_timeout(Duration::from_millis(400)) {
            self.handle(message);
        }
    }

    fn open(&mut self, path: &Path) {
        let text = std::fs::read_to_string(path).unwrap();
        self.open_text(path, &text);
    }

    fn open_text(&mut self, path: &Path, text: &str) {
        self.versions.insert(uri(path), 1);
        self.notify(
            "textDocument/didOpen",
            json!({"textDocument": {
                "uri": uri(path), "languageId": "saule", "version": 1, "text": text,
            }}),
        );
        self.settle();
    }

    /// [`Self::open`], waiting for this file's answer rather than for silence,
    /// which is the difference between seconds and minutes over a whole corpus.
    fn errors_on_opening(&mut self, path: &Path) -> Vec<String> {
        let text = std::fs::read_to_string(path).unwrap();
        self.diagnostics.remove(&uri(path));
        self.versions.insert(uri(path), 1);
        self.notify(
            "textDocument/didOpen",
            json!({"textDocument": {
                "uri": uri(path), "languageId": "saule", "version": 1, "text": text,
            }}),
        );
        let deadline = Instant::now() + Duration::from_secs(30);
        while !self.diagnostics.contains_key(&uri(path)) {
            assert!(Instant::now() < deadline, "no diagnostics for {path:?}");
            if let Ok(message) = self.incoming.recv_timeout(Duration::from_millis(100)) {
                self.handle(message);
            }
        }
        let errors = self.errors(path);
        self.notify(
            "textDocument/didClose",
            json!({"textDocument": {"uri": uri(path)}}),
        );
        errors
    }

    fn change(&mut self, path: &Path, text: &str) {
        let version = self.versions.entry(uri(path)).or_insert(1);
        *version += 1;
        let version = *version;
        self.notify(
            "textDocument/didChange",
            json!({
                "textDocument": {"uri": uri(path), "version": version},
                "contentChanges": [{"text": text}],
            }),
        );
        self.settle();
    }

    fn close(&mut self, path: &Path) {
        self.notify(
            "textDocument/didClose",
            json!({"textDocument": {"uri": uri(path)}}),
        );
        self.settle();
    }

    fn disk_event(&mut self, path: &Path, kind: i32) {
        self.notify(
            "workspace/didChangeWatchedFiles",
            json!({"changes": [{"uri": uri(path), "type": kind}]}),
        );
        self.settle();
    }

    /// What the editor is showing for `path`, as messages.
    fn errors(&self, path: &Path) -> Vec<String> {
        self.diagnostics
            .get(&uri(path))
            .map(|all| {
                all.iter()
                    .map(|d| d["message"].as_str().unwrap().to_string())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn hover(&mut self, path: &Path, line: u32, character: u32) -> String {
        let result = self.request(
            "textDocument/hover",
            json!({
                "textDocument": {"uri": uri(path)},
                "position": {"line": line, "character": character},
            }),
        );
        result["contents"]["value"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    fn definition_exists(&mut self, path: &Path, line: u32, character: u32) -> bool {
        let result = self.request(
            "textDocument/definition",
            json!({
                "textDocument": {"uri": uri(path)},
                "position": {"line": line, "character": character},
            }),
        );
        !result.is_null()
    }
}

/// A throwaway project on disk.
struct Project(PathBuf);

impl Project {
    fn new(files: &[(&str, &str)]) -> Project {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "saule-lsp-live-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        std::fs::write(
            dir.join("saule.config"),
            "name: \"t\"\nversion: \"0.1.0\"\nsrc_dirs: [\".\"]\n",
        )
        .unwrap();
        for (name, text) in files {
            std::fs::write(dir.join(name), text).unwrap();
        }
        Project(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.path(name), text).unwrap();
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const LIB_INT: &str = "export class Lib\n  static fn value() -> integer\n    return 1\n  end\nend\n";
const LIB_STR: &str = "export class Lib\n  static fn value() -> string\n    return \"x\"\n  end\nend\n";
const MAIN: &str = "from \"lib\" import Lib\nlocal n: integer = Lib.value()\nprintln(n)\n";

#[test]
fn an_edit_shows_and_clears_an_error() {
    let project = Project::new(&[("a.sau", "local a: integer = 1\n")]);
    let file = project.path("a.sau");
    let mut server = Server::start(Some(&project.0));
    server.open(&file);
    assert!(server.errors(&file).is_empty());
    server.change(&file, "local a: integer = \"x\"\n");
    assert!(!server.errors(&file).is_empty());
    server.change(&file, "local a: integer = 2\n");
    assert!(server.errors(&file).is_empty());
}

#[test]
fn an_unsaved_edit_reaches_importers_and_closing_takes_it_back() {
    let project = Project::new(&[("lib.sau", LIB_INT), ("main.sau", MAIN)]);
    let (lib, main) = (project.path("lib.sau"), project.path("main.sau"));
    let mut server = Server::start(Some(&project.0));
    server.open(&main);
    server.open(&lib);
    assert!(server.errors(&main).is_empty());

    server.change(&lib, LIB_STR);
    assert!(
        !server.errors(&main).is_empty(),
        "edit should reach importer"
    );

    server.close(&lib);
    assert!(
        server.errors(&main).is_empty(),
        "closing without saving puts the disk's text back"
    );
}

#[test]
fn a_change_on_disk_reaches_importers_open_or_closed() {
    let project = Project::new(&[("lib.sau", LIB_INT), ("main.sau", MAIN)]);
    let (lib, main) = (project.path("lib.sau"), project.path("main.sau"));
    let mut server = Server::start(Some(&project.0));
    assert!(server.errors(&main).is_empty());

    project.write("lib.sau", LIB_STR);
    server.disk_event(&lib, CHANGED);
    assert!(!server.errors(&main).is_empty(), "closed importer");

    server.open(&main);
    project.write("lib.sau", LIB_INT);
    server.disk_event(&lib, CHANGED);
    assert!(server.errors(&main).is_empty(), "open importer");
}

/// A name asked of a file that does not export it is an error at the
/// `import`, as it is to `saule run`. Before this was checked the editor
/// showed nothing when a function was renamed in the file it lived in, and
/// the first to say so was the program, when it was started.
#[test]
fn a_test_imports_helpers_kept_beside_the_tests_and_the_program_does_not() {
    let project = Project::new(&[]);
    project.write(
        "saule.config",
        "name: \"t\"\nversion: \"0.1.0\"\nsrc_dirs: [\"src\"]\n",
    );
    for folder in ["src", "tests/support", "tests/model"] {
        std::fs::create_dir_all(project.path(folder)).unwrap();
    }
    const HELPER: &str = "export fn twice(n: integer) -> integer\n  return n * 2\nend\n";
    const USES: &str = "from support.Twice import twice\nprintln(twice(2))\n";
    project.write("tests/support/Twice.sau", HELPER);
    project.write("tests/model/twice_test.sau", USES);
    project.write("src/main.sau", USES);
    let (test, main) = (project.path("tests/model/twice_test.sau"), project.path("src/main.sau"));
    let mut server = Server::start(Some(&project.0));
    server.open(&test);
    assert_eq!(server.errors(&test), Vec::<String>::new());
    server.open(&main);
    let errors = server.errors(&main);
    assert!(errors.iter().any(|e| e.contains("support.Twice")), "{errors:?}");
}

#[test]
fn an_import_of_a_name_the_module_does_not_export_is_an_error() {
    const TOOLS: &str = "export fn twice(n: integer) -> integer\n  return n * 2\nend\n";
    const USES: &str = "from \"tools\" import twice\nprintln(twice(21))\n";
    let project = Project::new(&[("tools.sau", TOOLS), ("main.sau", USES)]);
    let (tools, main) = (project.path("tools.sau"), project.path("main.sau"));
    let mut server = Server::start(Some(&project.0));
    server.open(&main);
    assert_eq!(server.errors(&main), Vec::<String>::new());

    let missing = format!(
        "import error: `twice` is not exported from `{}`",
        saule_project::user_path(&tools.canonicalize().unwrap())
    );

    // Renamed on disk, by another program or a `git checkout`.
    project.write("tools.sau", &TOOLS.replace("twice", "thrice"));
    server.disk_event(&tools, CHANGED);
    assert_eq!(server.errors(&main), std::slice::from_ref(&missing));
    project.write("tools.sau", TOOLS);
    server.disk_event(&tools, CHANGED);
    assert_eq!(server.errors(&main), Vec::<String>::new());

    // Still there, and no longer exported: an edit not yet saved.
    server.open(&tools);
    server.change(&tools, &TOOLS.replace("export fn", "fn"));
    assert_eq!(server.errors(&main), std::slice::from_ref(&missing));
    server.change(&tools, TOOLS);
    assert_eq!(server.errors(&main), Vec::<String>::new());

    // The error is on the line of the `import`, all of it.
    server.change(&tools, &TOOLS.replace("twice", "thrice"));
    let range = &server.diagnostics[&uri(&main)][0]["range"];
    assert_eq!(range["start"], json!({"line": 0, "character": 0}));
    assert_eq!(range["end"]["line"], 0);

    // One name of several: only the missing one is reported, and what the
    // others bind still checks.
    server.change(
        &tools,
        &format!("{TOOLS}export fn half(n: integer) -> integer\n  return n / 2\nend\n"),
    );
    server.change(
        &main,
        "from \"tools\" import twice, half, quarter\nlocal s: string = half(2)\n",
    );
    let errors = server.errors(&main);
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors[0].contains("`quarter` is not exported"), "{errors:?}");
    assert!(errors[1].contains("integer"), "{errors:?}");
}

#[test]
fn a_module_closed_after_editing_still_follows_the_disk() {
    let project = Project::new(&[("lib.sau", LIB_INT), ("main.sau", MAIN)]);
    let (lib, main) = (project.path("lib.sau"), project.path("main.sau"));
    let mut server = Server::start(Some(&project.0));
    server.open(&main);
    server.open(&lib);
    server.close(&lib);

    project.write("lib.sau", LIB_STR);
    server.disk_event(&lib, CHANGED);
    assert!(!server.errors(&main).is_empty());
}

#[test]
fn creating_and_deleting_a_module_updates_its_importers() {
    let project = Project::new(&[("main.sau", MAIN)]);
    let (lib, main) = (project.path("lib.sau"), project.path("main.sau"));
    let mut server = Server::start(Some(&project.0));
    server.open(&main);
    assert!(!server.errors(&main).is_empty(), "nothing to import yet");

    project.write("lib.sau", LIB_INT);
    server.disk_event(&lib, CREATED);
    assert!(
        server.errors(&main).is_empty(),
        "{:?}",
        server.errors(&main)
    );

    std::fs::remove_file(&lib).unwrap();
    server.disk_event(&lib, DELETED);
    assert!(!server.errors(&main).is_empty());
    assert!(server.errors(&lib).is_empty(), "nothing left to report on");
}

#[test]
fn a_saule_config_change_rechecks_open_files() {
    let project = Project::new(&[("main.sau", MAIN)]);
    std::fs::create_dir(project.path("vendor")).unwrap();
    project.write("vendor/lib.sau", LIB_INT);
    let main = project.path("main.sau");
    let mut server = Server::start(Some(&project.0));
    server.open(&main);
    assert!(!server.errors(&main).is_empty());

    project.write(
        "saule.config",
        "name: \"t\"\nversion: \"0.1.0\"\nsrc_dirs: [\".\", \"vendor\"]\n",
    );
    server.disk_event(&project.path("saule.config"), CHANGED);
    assert!(
        server.errors(&main).is_empty(),
        "{:?}",
        server.errors(&main)
    );
}

#[test]
fn a_change_reaches_files_that_only_import_it_indirectly() {
    let base = |ret: &str, value: &str| {
        format!("export class Base\n  fn value() -> {ret}\n    return {value}\n  end\nend\n")
    };
    let project = Project::new(&[
        ("base.sau", &base("integer", "1")),
        (
            "mid.sau",
            "from \"base\" import Base\nexport class Mid\n  static fn make() -> Base\n    return Base()\n  end\nend\n",
        ),
        (
            "top.sau",
            "from \"mid\" import Mid\nfrom \"base\" import Base\nlocal a: integer = Mid.make().value()\nprintln(a)\n",
        ),
    ]);
    let (base_file, top) = (project.path("base.sau"), project.path("top.sau"));
    let mut server = Server::start(Some(&project.0));
    server.open(&top);
    server.open(&project.path("mid.sau"));
    server.open(&base_file);
    assert!(server.errors(&top).is_empty(), "{:?}", server.errors(&top));

    server.change(&base_file, &base("string", "\"x\""));
    assert!(!server.errors(&top).is_empty());
}

/// A project opened through a symlink: the editor names every file through
/// the link, as VS Code does for one under `/var` or `/tmp` on macOS, which
/// lead into `/private`. The server keys its files by their real paths, so a
/// change on disk has to reach the open importer under the name the editor
/// knows it by, and nothing may be published under the link's target, a
/// file the editor never opened. When VS Code's own test failed here, this
/// was where the bug was looked for first (#129).
#[cfg(unix)]
#[test]
fn a_change_on_disk_reaches_importers_in_a_project_opened_through_a_symlink() {
    const TOOLS: &str = "export fn twice(n: integer) -> integer\n  return n * 2\nend\n";
    const USES: &str = "from \"tools\" import twice\nprintln(twice(21))\n";
    // Laid out as `saule init` lays a project out, sources under `src/`.
    let project = Project::new(&[]);
    project.write(
        "saule.config",
        "name: \"t\"\nversion: \"0.1.0\"\nentry: \"src/main.sau\"\nsrc_dirs: [\"src\"]\n",
    );
    std::fs::create_dir_all(project.path("src")).unwrap();
    project.write("src/tools.sau", TOOLS);
    project.write("src/main.sau", USES);
    let link = project.0.with_extension("link");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&project.0, &link).unwrap();
    struct Unlink(PathBuf);
    impl Drop for Unlink {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let _unlink = Unlink(link.clone());
    let (tools, main) = (link.join("src/tools.sau"), link.join("src/main.sau"));

    let mut server = Server::start(Some(&link));
    server.open(&main);
    assert_eq!(server.errors(&main), Vec::<String>::new());

    project.write("src/tools.sau", &TOOLS.replace("twice", "thrice"));
    server.disk_event(&tools, CHANGED);
    let errors = server.errors(&main);
    assert!(
        errors.len() == 1 && errors[0].contains("`twice` is not exported"),
        "{errors:?}"
    );

    project.write("src/tools.sau", TOOLS);
    server.disk_event(&tools, CHANGED);
    assert_eq!(server.errors(&main), Vec::<String>::new());

    let elsewhere: Vec<&String> = server
        .diagnostics
        .iter()
        .filter(|(uri, all)| !all.is_empty() && !uri.contains(".link/"))
        .map(|(uri, _)| uri)
        .collect();
    assert!(
        elsewhere.is_empty(),
        "published past the link: {elsewhere:?}"
    );
}

/// VS Code on Windows writes `file:///c%3A/...`, where the server would write
/// `file:///C:/...`. Any client's spelling has to be the one that gets answered,
/// or an open file is taken for a closed one: analysed from the disk instead of
/// its buffer, with the result published under a URI the editor never opened.
#[test]
fn an_open_importer_is_recognised_however_the_client_spells_its_uri() {
    let project = Project::new(&[("lib.sau", LIB_INT), ("main.sau", MAIN)]);
    let (lib, main) = (project.path("lib.sau"), project.path("main.sau"));
    let spelled = uri(&main).replace("main.sau", "m%61in.sau");
    let mut server = Server::start(Some(&project.0));
    assert!(server.errors(&main).is_empty());

    // Unsaved: the disk has no such line.
    let buffer = format!("{MAIN}local unsaved: integer = \"x\"\n");
    server.notify(
        "textDocument/didOpen",
        json!({"textDocument": {
            "uri": spelled, "languageId": "saule", "version": 1, "text": buffer,
        }}),
    );
    server.settle();
    assert_eq!(
        server.diagnostics[&spelled].len(),
        1,
        "the buffer's own error"
    );

    server.open(&lib);
    server.change(&lib, LIB_STR);
    assert_eq!(
        server.diagnostics[&spelled].len(),
        2,
        "the buffer's error and the import's: {:?}",
        server.diagnostics[&spelled]
    );
    assert!(
        server.errors(&main).is_empty(),
        "nothing published under a spelling the editor never opened: {:?}",
        server.errors(&main)
    );
}

/// Each `+` used to double the work, so a sum of 18 terms never came back and
/// took every other request in the file with it.
#[test]
fn a_long_expression_does_not_hang_the_server() {
    let terms = " + x".repeat(200);
    let source = format!(
        "local x: integer = 1\nlocal sum = x{terms}\nlocal neg = {}x\nlocal y: integer = \"s\"\n",
        "-".repeat(100)
    );
    let project = Project::new(&[("a.sau", &source)]);
    let file = project.path("a.sau");
    let mut server = Server::start(Some(&project.0));
    server.open(&file);
    assert!(
        !server.errors(&file).is_empty(),
        "the file was still checked"
    );
    assert!(server.hover(&file, 1, 6).contains("sum"));
}

#[test]
fn saving_rereads_the_disk_for_clients_that_cannot_watch_files() {
    let project = Project::new(&[("lib.sau", LIB_INT), ("main.sau", MAIN)]);
    let main = project.path("main.sau");
    let mut server = Server::start(Some(&project.0));
    server.open(&main);

    project.write("lib.sau", LIB_STR);
    server.notify(
        "textDocument/didSave",
        json!({"textDocument": {"uri": uri(&main)}}),
    );
    server.settle();
    assert!(!server.errors(&main).is_empty());
}

/// Hover reads the checker's types for a file that checked (#87): inside
/// `if a != nil`, `b` is the `integer` the checker narrowed it to. Once a
/// syntax error stops the check, hover infers the type itself again, and
/// that has no narrowing.
#[test]
fn hover_reads_the_checkers_types_while_the_file_checks() {
    let source =
        "fn f(a: integer?)\n  if a != nil then\n    local b = a\n    print(b)\n  end\nend\n";
    let project = Project::new(&[("a.sau", source)]);
    let file = project.path("a.sau");
    let mut server = Server::start(Some(&project.0));
    server.open(&file);
    let narrowed = server.hover(&file, 2, 10);
    assert!(narrowed.contains("b: integer\n"), "{narrowed}");

    server.change(&file, &format!("{source}local broken = (\n"));
    let inferred = server.hover(&file, 2, 10);
    assert!(inferred.contains("b: integer?"), "{inferred}");
}

#[test]
fn hover_and_navigation_survive_a_syntax_error_elsewhere() {
    let source = "fn add(a: integer) -> integer\n  return a\nend\nlocal total: integer = add(1)\nlocal broken = (\n";
    let project = Project::new(&[("a.sau", source)]);
    let file = project.path("a.sau");
    let mut server = Server::start(Some(&project.0));
    server.open(&file);
    assert!(!server.errors(&file).is_empty());
    assert!(server.hover(&file, 3, 8).contains("total"));
    assert!(server.definition_exists(&file, 3, 24));
}

#[test]
fn members_of_a_generic_class_resolve_through_every_receiver() {
    let source = "class Box<T>\n  value: T\n\n  fn init(value: T)\n    self.value = value\n  end\nend\n\nlocal b: Box<integer> = Box(1)\nlocal maybe: Box<integer>? = nil\nprintln(b.value)\nprintln(maybe?.value)\n";
    let project = Project::new(&[("a.sau", source)]);
    let file = project.path("a.sau");
    let mut server = Server::start(Some(&project.0));
    server.open(&file);
    assert!(
        server.errors(&file).is_empty(),
        "{:?}",
        server.errors(&file)
    );

    assert!(server.hover(&file, 10, 11).contains("value"), "`b.value`");
    assert!(server.definition_exists(&file, 10, 11), "`b.value`");
    assert!(
        server.hover(&file, 11, 16).contains("value"),
        "`maybe?.value`"
    );
    assert!(server.definition_exists(&file, 11, 16), "`maybe?.value`");

    server.change(&file, &format!("{source}b."));
    let completion = server.request(
        "textDocument/completion",
        json!({
            "textDocument": {"uri": uri(&file)},
            "position": {"line": 12, "character": 2},
        }),
    );
    let items = completion
        .get("items")
        .unwrap_or(&completion)
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        items.iter().any(|i| i["label"] == "value"),
        "completion on `b.`: {items:?}"
    );
}

/// Coroutines in the editor, end to end through the real server: what every
/// client — VS Code, Neovim, IntelliJ — gets, since all three take hover,
/// completion, signature help and diagnostics from `saule-lsp` and add
/// nothing of their own for a library type.
#[test]
fn coroutines_are_typed_in_the_editor() {
    let source = "fn countTo(n: integer) -> Coroutine<integer>\n\
                  \x20 return Coroutine.create(fn(co)\n\
                  \x20   for i = 1, n do\n\
                  \x20     co.yield(i)\n\
                  \x20   end\n\
                  \x20 end)\n\
                  end\n\
                  \n\
                  local gen: Coroutine<integer> = countTo(3)\n\
                  local first: integer? = gen.resume()\n\
                  for v in gen do\n\
                  \x20 println(v)\n\
                  end\n";
    let project = Project::new(&[("a.sau", source)]);
    let file = project.path("a.sau");
    let mut server = Server::start(Some(&project.0));
    server.open(&file);
    assert!(
        server.errors(&file).is_empty(),
        "a correct program is clean: {:?}",
        server.errors(&file)
    );

    // Hover: each handle with its type argument, and the loop variable with
    // the element type `for … in` gives it.
    let h = server.hover(&file, 8, 7);
    assert!(h.contains("Coroutine<integer>"), "hover on `gen`:\n{h}");
    let h = server.hover(&file, 3, 6);
    assert!(h.contains("Yielder<integer>"), "hover on `co`:\n{h}");
    let h = server.hover(&file, 11, 10);
    assert!(h.contains("integer"), "hover on `v`:\n{h}");

    // Hover on the library itself: documented, with the reference link.
    let h = server.hover(&file, 1, 21);
    assert!(
        h.contains("Coroutine.create") && h.contains("/stdlib/coroutine/"),
        "hover on `Coroutine.create`:\n{h}"
    );
    let h = server.hover(&file, 9, 29);
    assert!(
        h.contains("resume") && h.contains("/stdlib/coroutine/"),
        "hover on `gen.resume`:\n{h}"
    );

    // Signature help inside `co.yield(`: the parameter, with `T` resolved.
    let help = server.request(
        "textDocument/signatureHelp",
        json!({
            "textDocument": {"uri": uri(&file)},
            "position": {"line": 3, "character": 15},
        }),
    );
    let label = help["signatures"][0]["label"].as_str().unwrap_or("");
    assert!(
        label.contains("value: integer"),
        "signature help on `co.yield(`: {help}"
    );

    // Completion: a coroutine offers its own methods and not the yielder's;
    // a yielder offers `yield`.
    server.change(&file, &format!("{source}gen."));
    let offered = complete(&mut server, &file, 13, 4);
    for want in ["resume", "status", "isDone", "error", "iter"] {
        assert!(
            offered.iter().any(|l| l == want),
            "`gen.` lacks {want}: {offered:?}"
        );
    }
    assert!(
        !offered.iter().any(|l| l == "yield"),
        "`gen.` offers `yield`: {offered:?}"
    );
    let in_body = source.replace("      co.yield(i)", "      co.");
    server.change(&file, &in_body);
    let offered = complete(&mut server, &file, 3, 9);
    assert!(
        offered.iter().any(|l| l == "yield"),
        "`co.` lacks yield: {offered:?}"
    );

    // Diagnostics: a misuse is shown during typing, not when the program runs.
    let wrong = source.replace("co.yield(i)", "co.yield(\"x\")");
    server.change(&file, &wrong);
    let errors = server.errors(&file);
    assert!(
        errors.iter().any(|e| e.contains("Yielder.yield")),
        "wrong yield type is flagged: {errors:?}"
    );
    let wrong = source.replace("gen.resume()", "gen.yield(1)");
    server.change(&file, &wrong);
    let errors = server.errors(&file);
    assert!(
        errors.iter().any(|e| e.contains("yield")),
        "`yield` on a Coroutine is flagged: {errors:?}"
    );
}

/// The errors `saule run` reports while running rather than before: they
/// depend on values the checker cannot know. Every other fixture in
/// `tests/errors/` fails before anything runs, so the editor has to show it.
const RUNTIME_ONLY: &[&str] = &[
    // Which coroutine is running when a `Yielder` is used, and whether its
    // coroutine still exists, are facts about the moment of the call. Every
    // other coroutine misuse is a type error now that `Coroutine<T>` is typed.
    "coroutines/yield_after_coroutine_freed",
    "coroutines/yield_outside_coroutine",
    // Through `any`, which is how a value the checker can't see into reaches
    // an operator, a call, a loop or a member — or reached with a value
    // (a zero divisor or step, a `nil` key, a failing assertion) only the
    // run knows.
    "classes/missing_member_through_any",
    // Both fail on a value a loop worked out as it ran.
    "control/division_by_zero_in_a_numeric_loop",
    "control/for_zero_step",
    "control/index_past_the_end_in_a_numeric_loop",
    "control/iterate_a_non_iterable",
    "control/zero_step_in_a_numeric_loop",
    "functions/call_a_non_function",
    "stdlib/assert_failed",
    "syntax/dynamic_arithmetic_on_string",
    "syntax/integer_division_by_zero",
    "tables/table_nil_key",
    "exceptions/catch_wrong_type",
    // `error()` is a call that fails when run; whether it runs, and with
    // which level, is not something the checker decides.
    "exceptions/error_level_caller",
    "exceptions/error_level_zero",
    "exceptions/error_not_catchable",
    "exceptions/error_raised",
    // A division by zero after the `try` that would have caught it.
    "exceptions/runtime_error_outside_try",
    "exceptions/stack_overflow_recursion",
    // An `any` the checker cannot place, asked when it is thrown.
    "exceptions/throw_any_not_an_error",
    "exceptions/stack_overflow_reentrant",
    "exceptions/throw_uncaught",
    "nullability/force_unwrap_chained_nil",
    "nullability/force_unwrap_field_nil",
    "nullability/force_unwrap_nil",
    "nullability/force_unwrap_return_nil",
    "stdlib/io_use_after_close",
    // The callback reaches `Iter.map` as an `any`, which is the only way to
    // get a non-function past the checker — so the combinator itself is the
    // first thing that can see it is a number.
    "stdlib/iter_callback_not_a_function",
    // A pattern arrives as a `string` argument, so nothing before the call
    // knows what it says. Validating a pattern written as a literal would be
    // a real improvement — the same trick `String.format`'s placeholders
    // would want — but it is a checker feature that does not exist yet, and
    // until it does these can only fail where the pattern is compiled.
    "stdlib/string_gmatch_anchored",
    "stdlib/string_gsub_bad_capture_ref",
    "stdlib/string_gsub_negative_limit",
    "stdlib/string_pattern_malformed_set",
    "stdlib/string_pattern_position_capture",
    "syntax/pow_negative_exponent",
    "tables/table_insert_oob",
    // A read of the element type on a key the table does not have: only
    // the run knows what the table holds.
    "tables/missing_element_argument",
    "tables/missing_element_arithmetic",
    "tables/missing_element_dot",
    "tables/missing_element_field",
    "tables/missing_element_inferred",
    "tables/missing_element_local",
    "tables/missing_element_member",
    "tables/missing_element_return",
];

fn fixtures(tree: &str) -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests")
        .join(tree)
        .canonicalize()
        .unwrap();
    let mut found = Vec::new();
    for area in std::fs::read_dir(&root).unwrap().flatten() {
        if !area.path().is_dir() {
            continue;
        }
        for file in std::fs::read_dir(area.path()).unwrap().flatten() {
            if file.path().extension().is_some_and(|e| e == "sau") {
                found.push(file.path());
            }
        }
    }
    found.sort();
    found
}

#[test]
fn the_editor_flags_everything_that_cannot_compile_and_nothing_that_runs() {
    let mut server = Server::start(None);

    let mut silent = Vec::new();
    let mut stale_exemptions: Vec<&str> = RUNTIME_ONLY.to_vec();
    for path in fixtures("errors") {
        let area = path
            .parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy();
        let stem = path.file_stem().unwrap().to_string_lossy();
        let name = format!("{area}/{stem}");
        let shown = !server.errors_on_opening(&path).is_empty();
        match RUNTIME_ONLY.contains(&name.as_str()) {
            true if shown => panic!("{name} is flagged now: take it out of RUNTIME_ONLY"),
            true => stale_exemptions.retain(|n| *n != name),
            false if !shown => silent.push(name),
            false => {}
        }
    }
    assert!(
        silent.is_empty(),
        "fails before running, but not flagged: {silent:?}"
    );
    assert!(
        stale_exemptions.is_empty(),
        "no such fixture: {stale_exemptions:?}"
    );

    for path in fixtures("run") {
        let errors = server.errors_on_opening(&path);
        assert!(
            errors.is_empty(),
            "{path:?} runs, but is flagged: {errors:?}"
        );
    }
}

#[test]
fn an_imported_function_types_its_callers_in_hover_and_hints() {
    let source = "from \"Shared\" import *\n\nlocal name = trimmed(\"a\")\nlocal head = first({\"a\"})\nlocal top = limit\nfor tag in {\"a\", \"b\"} do\n  println(tag)\nend\nprintln(trimmed(name))\n";
    let project = Project::new(&[
        (
            "Shared.sau",
            "export fn trimmed(text: string) -> string\n  return text\nend\n\n\
             export fn first<T>(xs: table<T>) -> T?\n  return xs[1]\nend\n\n\
             export limit: integer = 3\n",
        ),
        ("main.sau", source),
    ]);
    let main = project.path("main.sau");
    let mut server = Server::start(None);
    server.open(&main);

    let hints = server.request(
        "textDocument/inlayHint",
        json!({
            "textDocument": {"uri": uri(&main)},
            "range": {"start": {"line": 0, "character": 0}, "end": {"line": 12, "character": 0}},
        }),
    );
    let labels: Vec<&str> = hints
        .as_array()
        .expect("hints")
        .iter()
        .filter_map(|h| h["label"].as_str())
        .collect();
    for want in [": string", ": string?", ": integer", "text:"] {
        assert!(labels.contains(&want), "{want}: {labels:?}");
    }

    let hover = server.hover(&main, 2, 7);
    assert!(hover.contains("name: string"), "{hover}");
    let help = server.request(
        "textDocument/signatureHelp",
        json!({
            "textDocument": {"uri": uri(&main)},
            "position": {"line": 8, "character": 16},
        }),
    );
    let label = help["signatures"][0]["label"].as_str().unwrap_or("");
    assert!(label.contains("text: string"), "{help}");
}

#[test]
fn formatting_through_the_server_keeps_array_types_and_hugged_lambdas() {
    let source = "local names: string[] = {}\nlocal grid: integer[,] = {}\nlocal spelled: table<integer, string> = {}\n\nrun(fn()\n  -- stays inside\n  println(\"\\x41\")\nend)\n";
    let project = Project::new(&[("a.sau", source)]);
    let file = project.path("a.sau");
    let mut server = Server::start(Some(&project.0));
    server.open(&file);
    let edits = server.request(
        "textDocument/formatting",
        json!({
            "textDocument": {"uri": uri(&file)},
            "options": {"tabSize": 2, "insertSpaces": true},
        }),
    );
    let unchanged = edits.is_null() || edits.as_array().is_some_and(Vec::is_empty);
    assert!(unchanged, "a formatted file got edits: {edits}");
}

/// The standard library hovers with prose, not just types.
///
/// `DOCS.md` is the only source that knows what `String.gsub`'s third
/// argument is called or what the function is for; `saule_docs::stdlib`
/// parses it and the hover renderer lays it out. This drives the real server
/// so that a break anywhere in that chain — the parse, the lookup, the
/// renderer, the wiring — shows up here.
#[test]
fn the_editor_documents_the_standard_library() {
    let source =
        "local m = String.match(\"a1\", \"%d\")\nlocal pi = Math.pi\nprintln(String.len(\"a\"))\n";
    let project = Project::new(&[("a.sau", source)]);
    let file = project.path("a.sau");
    let mut server = Server::start(Some(&project.0));
    server.open(&file);
    assert!(
        server.errors(&file).is_empty(),
        "{:?}",
        server.errors(&file)
    );

    // A function: documented signature with parameter names, the prose, and
    // a link to the reference.
    let h = server.hover(&file, 0, 18);
    for expect in [
        "fn String.match(s: string, pat: string, from: integer?)",
        "The first match of",
        "**String**",
        "Patterns",
        "https://lauriszz123.github.io/saule/stdlib/string/#string-match",
    ] {
        assert!(
            h.contains(expect),
            "hover on `String.match` lacks {expect:?}:\n{h}"
        );
    }
    // The body's own in-page links must have been made absolute, or they are
    // dead text in a hover panel.
    assert!(
        !h.contains("](#"),
        "hover still carries an in-page link:\n{h}"
    );

    // A constant, documented as a table row rather than a signature.
    let p = server.hover(&file, 1, 16);
    assert!(p.contains("Math.pi: float"), "hover on `Math.pi`:\n{p}");

    // The module name itself: members listed with parameter names, then the
    // module's own prose.
    let m = server.hover(&file, 2, 9);
    assert!(
        m.contains("fn sub(s: string, from: integer, to: integer?)"),
        "module card should name parameters:\n{m}"
    );
    assert!(
        m.contains("UTF-8 aware text utilities"),
        "module card should carry the module prose:\n{m}"
    );

    // Completion on a module carries the documented detail and documentation.
    server.change(&file, &format!("{source}String."));
    let completion = server.request(
        "textDocument/completion",
        json!({
            "textDocument": {"uri": uri(&file)},
            "position": {"line": 3, "character": 7},
        }),
    );
    let items = completion
        .get("items")
        .unwrap_or(&completion)
        .as_array()
        .cloned()
        .unwrap_or_default();
    let gsub = items
        .iter()
        .find(|i| i["label"] == "gsub")
        .unwrap_or_else(|| panic!("no `gsub` in completion: {items:?}"));
    assert!(
        gsub["detail"]
            .as_str()
            .unwrap_or_default()
            .contains("repl: string"),
        "completion detail should name parameters: {gsub:?}"
    );
    assert!(
        gsub["documentation"]["value"]
            .as_str()
            .unwrap_or_default()
            .contains("replaced by"),
        "completion documentation should carry prose: {gsub:?}"
    );
}

const SHAPES: &str = "export class Box\n  size: integer\n  fn init(size: integer)\n    self.size = size\n  end\n  fn grown() -> Box\n    return Box(self.size + 1)\n  end\nend\n\nexport fn twice(n: integer) -> integer\n  return n * 2\nend\n";

const USES_KIT: &str = "import kit\nfrom kit import twice as tw\n\nlocal b: kit.Box = kit.Box(2)\nlocal g = b.grown()\nlocal n = kit.twice(3)\nprintln(g.size + tw(n))\n";

/// `kit/shapes.sau` behind a `kit/init.sau` that re-exports it, and a
/// `main.sau` written with `text`.
fn kit_project(text: &str) -> Project {
    let project = Project::new(&[("main.sau", text)]);
    std::fs::create_dir_all(project.path("kit")).unwrap();
    project.write("kit/shapes.sau", SHAPES);
    project.write("kit/init.sau", "export from shapes import *\n");
    project
}

fn labels(result: &Value) -> Vec<String> {
    let items = result.get("items").unwrap_or(result);
    let mut out: Vec<String> = items
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|i| i["label"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

fn complete(server: &mut Server, path: &Path, line: u32, character: u32) -> Vec<String> {
    let result = server.request(
        "textDocument/completion",
        json!({
            "textDocument": {"uri": uri(path)},
            "position": {"line": line, "character": character},
        }),
    );
    labels(&result)
}

#[test]
fn namespace_and_from_imports_check_clean_and_report_a_missing_export() {
    let project = kit_project(USES_KIT);
    let main = project.path("main.sau");
    let mut server = Server::start(Some(&project.0));
    assert_eq!(server.errors_on_opening(&main), Vec::<String>::new());
    server.open(&main);
    server.change(&main, &format!("{USES_KIT}println(kit.Nope)\n"));
    assert_eq!(server.errors(&main), ["`kit` has no export named `Nope`"]);
}

#[test]
fn the_removed_import_syntax_is_an_error_that_says_what_to_write() {
    let project = kit_project("import * from kit\n");
    let main = project.path("main.sau");
    let mut server = Server::start(Some(&project.0));
    let errors = server.errors_on_opening(&main);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].contains("expected a module after `import`"),
        "{errors:?}"
    );
}

#[test]
fn completion_offers_what_a_module_exports() {
    let project = kit_project("import kit\n");
    let main = project.path("main.sau");
    let mut server = Server::start(Some(&project.0));
    server.open(&main);

    server.change(&main, "from kit import ");
    assert_eq!(complete(&mut server, &main, 0, 16), ["Box", "twice"]);

    server.change(&main, "import kit\nkit.");
    assert_eq!(complete(&mut server, &main, 1, 4), ["Box", "twice"]);

    server.change(&main, "import kit\nlocal b: kit.");
    assert_eq!(complete(&mut server, &main, 1, 13), ["Box", "twice"]);

    server.change(&main, "from ");
    let modules = complete(&mut server, &main, 0, 5);
    assert!(modules.contains(&"kit".to_string()), "{modules:?}");
}

#[test]
fn hover_definition_and_hints_see_through_a_namespace() {
    let project = kit_project(USES_KIT);
    let main = project.path("main.sau");
    let shapes = project.path("kit/shapes.sau");
    let mut server = Server::start(Some(&project.0));
    server.open(&main);
    server.open(&shapes);

    assert!(server.hover(&main, 3, 14).contains("class kit.Box"));
    assert!(server.hover(&main, 3, 10).contains("(namespace) kit"));
    assert!(
        server
            .hover(&main, 5, 15)
            .contains("fn kit.twice(n: integer) -> integer")
    );
    assert!(server.hover(&main, 4, 6).contains("g: Box"));

    let def = server.request(
        "textDocument/definition",
        json!({
            "textDocument": {"uri": uri(&main)},
            "position": {"line": 3, "character": 24},
        }),
    );
    assert_eq!(def[0]["uri"], uri(&shapes), "{def}");
    assert_eq!(def[0]["range"]["start"]["line"], 0, "{def}");

    let refs = server.request(
        "textDocument/references",
        json!({
            "textDocument": {"uri": uri(&shapes)},
            "position": {"line": 0, "character": 14},
            "context": {"includeDeclaration": false},
        }),
    );
    // Every `Box` in main.sau, each just the name: renaming it must leave
    // the `kit.` in front alone.
    let in_main: Vec<&Value> = refs
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["uri"] == uri(&main))
        .collect();
    assert_eq!(in_main.len(), 2, "{refs}");
    for r in in_main {
        let width = r["range"]["end"]["character"].as_u64().unwrap()
            - r["range"]["start"]["character"].as_u64().unwrap();
        assert_eq!(width, 3, "{r}");
    }

    let hints = server.request(
        "textDocument/inlayHint",
        json!({
            "textDocument": {"uri": uri(&main)},
            "range": {"start": {"line": 0, "character": 0}, "end": {"line": 8, "character": 0}},
        }),
    );
    let shown: Vec<&str> = hints
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|h| h["label"].as_str())
        .collect();
    for want in [": Box", ": integer", "n:"] {
        assert!(shown.contains(&want), "{want}: {shown:?}");
    }

    let help = server.request(
        "textDocument/signatureHelp",
        json!({
            "textDocument": {"uri": uri(&main)},
            "position": {"line": 5, "character": 20},
        }),
    );
    assert_eq!(
        help["signatures"][0]["label"], "kit.twice(n: integer) -> integer",
        "{help}"
    );
}

#[test]
fn a_namespace_import_brings_bare_names_into_the_editor_too() {
    let source = "import kit\n\nlocal b: Box = Box(2)\nlocal n = twice(b.size)\nlocal c: kit.Box = kit.Box(n)\n";
    let project = kit_project(source);
    let main = project.path("main.sau");
    let mut server = Server::start(Some(&project.0));
    assert_eq!(server.errors_on_opening(&main), Vec::<String>::new());
    server.open(&main);
    assert!(server.hover(&main, 2, 16).contains("class Box"));

    server.change(&main, "import kit\nlocal b = B");
    assert!(complete(&mut server, &main, 1, 11).contains(&"Box".to_string()));
    server.change(&main, "from kit i");
    assert_eq!(complete(&mut server, &main, 0, 10), ["import"]);
}

#[test]
fn typing_a_from_line_under_an_import_leaves_the_import_alone() {
    let project = kit_project("import kit\n");
    let main = project.path("main.sau");
    let mut server = Server::start(Some(&project.0));
    server.open(&main);

    for (text, col) in [("import kit\nfrom k", 6), ("import kit as k\nfrom k", 6)] {
        server.change(&main, text);
        let first_line: Vec<&Value> = server
            .diagnostics
            .get(&uri(&main))
            .map(|all| {
                all.iter()
                    .filter(|d| d["range"]["start"]["line"] == 0)
                    .collect()
            })
            .unwrap_or_default();
        assert!(first_line.is_empty(), "{text}: {first_line:?}");
        let offered = complete(&mut server, &main, 1, col);
        assert!(offered.contains(&"kit".to_string()), "{text}: {offered:?}");
    }
}

/// A module created or deleted while the server runs is offered, or not, at
/// `import` — even when the editor never says so. File watching is optional,
/// and Neovim on Linux leaves it off, so the only signals were the startup
/// scan and a restart: a new `settings.sau` stayed missing from `import se`
/// until the server was restarted, and a deleted one was still offered.
#[test]
fn import_completion_sees_modules_made_and_removed_without_file_watching() {
    let project = Project::new(&[("main.sau", "\n"), ("old.sau", "export x: integer = 1\n")]);
    let main = project.path("main.sau");
    let mut server = Server::start(Some(&project.0));
    server.open(&main);

    // Made on disk and never opened; no `didChangeWatchedFiles` is sent.
    project.write("settings.sau", "export class Settings\nend\n");
    std::fs::remove_file(project.path("old.sau")).unwrap();

    server.change(&main, "import ");
    let modules = complete(&mut server, &main, 0, 7);
    assert!(modules.contains(&"settings".to_string()), "{modules:?}");
    assert!(!modules.contains(&"old".to_string()), "{modules:?}");

    // …and one made *and opened* in the editor is offered too.
    project.write("world.sau", "export class World\nend\n");
    server.open(&project.path("world.sau"));
    let modules = complete(&mut server, &main, 0, 7);
    assert!(modules.contains(&"world".to_string()), "{modules:?}");
}

/// A program that throws and catches, as the examples do.
const ERRORS: &str = "class Refused extends Error\n  code: integer\n\n  fn init(what: string, code: integer)\n    self.super(what)\n    self.code = code\n  end\nend\n\nfn risky()\n  throw Refused(\"no\", 3)\nend\n\ntry\n  risky()\ncatch e: Refused\n  println(e.message)\ncatch e: RuntimeError\n  println(e.message)\ncatch e: Error\n  println(e.message)\nend\n\nlocal plain = Error(\"x\")\nprintln(plain.message)\n";

/// `Error` and `RuntimeError` are declared in no file of the project's, and
/// the editor knows them all the same: what they are, what is in them, and
/// what the checker says about a `throw` or a `catch` that names something
/// else.
#[test]
fn the_editor_knows_the_built_in_error_classes() {
    let project = Project::new(&[("main.sau", ERRORS)]);
    let main = project.path("main.sau");
    let mut server = Server::start(Some(&project.0));
    assert_eq!(server.errors_on_opening(&main), Vec::<String>::new());
    server.open(&main);

    // The names, wherever they are written: after `extends`, in a `catch`,
    // as a constructor. Each with what the class is for.
    for (line, character) in [(0, 24), (19, 10), (23, 15)] {
        let card = server.hover(&main, line, character);
        assert!(card.contains("class Error"), "{line}:{character} {card}");
        assert!(card.contains("message: string"), "{card}");
        assert!(card.contains("The class of everything that is thrown"), "{card}");
    }
    let card = server.hover(&main, 17, 12);
    assert!(card.contains("class RuntimeError extends Error"), "{card}");
    assert!(card.contains("A failure the program did not `throw`"), "{card}");

    // What a `catch` binds, and the field every error has.
    assert!(server.hover(&main, 16, 10).contains("e: Refused"));
    for (line, character) in [(16, 13), (18, 13), (24, 16)] {
        let card = server.hover(&main, line, character);
        assert!(card.contains("message: string"), "{line}:{character} {card}");
        assert!(card.contains("What went wrong."), "{card}");
    }
    assert!(server.hover(&main, 4, 10).contains("fn Error.init(message: string)"));
    assert!(server.hover(&main, 24, 9).contains("plain: Error"));

    // The constructor's parameter, as it is typed.
    let help = server.request(
        "textDocument/signatureHelp",
        json!({
            "textDocument": {"uri": uri(&main)},
            "position": {"line": 23, "character": 20},
        }),
    );
    assert_eq!(help["signatures"][0]["label"], "Error(message: string)");

    // Members: the inherited field beside the class's own.
    server.change(&main, &format!("{ERRORS}println(plain.\n"));
    assert_eq!(complete(&mut server, &main, 25, 14), ["message"]);
    server.change(
        &main,
        &format!("{ERRORS}try\n  risky()\ncatch e: Refused\n  println(e.\nend\n"),
    );
    assert_eq!(complete(&mut server, &main, 28, 12), ["code", "message"]);

    // The names are offered where a type is written, and as a constructor.
    server.change(&main, &format!("{ERRORS}try\n  risky()\ncatch e: \nend\n"));
    let types = complete(&mut server, &main, 27, 9);
    for name in ["Error", "RuntimeError", "Refused"] {
        assert!(types.contains(&name.to_string()), "{name} in {types:?}");
    }
    server.change(&main, &format!("{ERRORS}class Other extends \nend\n"));
    let parents = complete(&mut server, &main, 25, 20);
    for name in ["Error", "RuntimeError", "Refused"] {
        assert!(parents.contains(&name.to_string()), "{name} in {parents:?}");
    }
    server.change(&main, &format!("{ERRORS}local z = Err\n"));
    assert!(complete(&mut server, &main, 25, 13).contains(&"Error".to_string()));
    server.change(&main, &format!("{ERRORS}local z = Run\n"));
    assert!(complete(&mut server, &main, 25, 13).contains(&"RuntimeError".to_string()));

    // What cannot be thrown or caught is said as it is typed.
    server.change(&main, &format!("{ERRORS}throw \"text\"\n"));
    assert_eq!(
        server.errors(&main),
        ["`throw` takes an `Error`, and this is `string`"]
    );
    server.change(
        &main,
        &format!("{ERRORS}try\n  risky()\ncatch e: string\n  println(e)\nend\n"),
    );
    assert_eq!(
        server.errors(&main),
        ["`catch` takes an `Error`, and `string` is not one"]
    );

    // Declaring the name again is one error, at the declaration. Every
    // `e.message` in the file still means the built-in class's field.
    server.change(&main, &format!("{ERRORS}class Error\nend\n"));
    assert_eq!(
        server.errors(&main),
        ["`Error` is a built-in class, and a module cannot declare a type of that name"]
    );
    server.change(&main, &format!("{ERRORS}local k = Error\n"));
    let errors = server.errors(&main);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("cannot be held as a value"), "{errors:?}");

    server.change(&main, ERRORS);
    assert_eq!(server.errors(&main), Vec::<String>::new());
}

// `const` through the real server: diagnostics, hover, completion, formatting.
#[path = "live_server/constants.rs"]
mod constants;

// Navigation from every occurrence of every kind of name.
#[path = "live_server/navigation.rs"]
mod navigation;

// Every request at every position, and while the file is half typed.
#[path = "live_server/robustness.rs"]
mod robustness;

// What completion offers on each kind of receiver and in each scope.
#[path = "live_server/suggestions.rs"]
mod suggestions;
