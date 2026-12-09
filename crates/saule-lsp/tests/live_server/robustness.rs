//! The server keeps answering whatever it is asked, wherever the cursor is,
//! and however unfinished the file.
//!
//! An editor asks for hovers, completions and highlights on every keystroke
//! and every mouse move, mostly at places nobody would write a test for: the
//! space before a keyword, the middle of a string, the end of half a line.
//! One panic there takes the whole server down with it, and the editor shows
//! no errors anywhere until it is restarted.

use super::navigation::{MAIN as NAV_MAIN, SHAPES as NAV_SHAPES, lsp_position};
use super::*;

/// The whole response, so an error answer is told from an empty one.
fn full_request(server: &mut Server, method: &str, params: Value) -> Value {
    let id = server.next_id;
    server.next_id += 1;
    server.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        let Ok(message) = server.incoming.recv_timeout(Duration::from_millis(200)) else {
            continue;
        };
        if let Some(response) = server.handle(message)
            && response["id"] == id
        {
            return response;
        }
    }
    panic!("no response to {method}");
}

/// Send a whole new text without waiting for the server to go quiet: a
/// person typing doesn't wait either.
fn type_text(server: &mut Server, path: &Path, text: &str) {
    let version = server.versions.entry(uri(path)).or_insert(1);
    *version += 1;
    let version = *version;
    server.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": uri(path), "version": version},
            "contentChanges": [{"text": text}],
        }),
    );
}

const POSITIONAL: &[&str] = &[
    "textDocument/hover",
    "textDocument/definition",
    "textDocument/references",
    "textDocument/documentHighlight",
    "textDocument/completion",
    "textDocument/signatureHelp",
];

/// Ask every positional request at `(line, character)`, and say which of
/// them answered with an error.
fn ask_everything(server: &mut Server, u: &str, line: u64, character: u64) -> Vec<String> {
    let mut wrong = Vec::new();
    for method in POSITIONAL {
        let mut params = json!({
            "textDocument": {"uri": u},
            "position": {"line": line, "character": character},
        });
        if *method == "textDocument/references" {
            params["context"] = json!({"includeDeclaration": true});
        }
        let response = full_request(server, method, params);
        if let Some(error) = response.get("error") {
            wrong.push(format!("{method} at {line}:{character}: {error}"));
        }
    }
    wrong
}

/// Ask the requests that take a whole document.
fn ask_document(server: &mut Server, u: &str, lines: u64) -> Vec<String> {
    let mut wrong = Vec::new();
    let doc = json!({"uri": u});
    let whole =
        json!({"start": {"line": 0, "character": 0}, "end": {"line": lines, "character": 0}});
    for (method, params) in [
        ("textDocument/documentSymbol", json!({"textDocument": doc})),
        (
            "textDocument/inlayHint",
            json!({"textDocument": doc, "range": whole}),
        ),
        (
            "textDocument/formatting",
            json!({"textDocument": doc, "options": {"tabSize": 2, "insertSpaces": true}}),
        ),
    ] {
        let response = full_request(server, method, params);
        if let Some(error) = response.get("error") {
            wrong.push(format!("{method}: {error}"));
        }
    }
    wrong
}

/// Every place a cursor can be in `text`: each character boundary, the
/// ends of lines included, as LSP positions.
fn every_position(text: &str) -> Vec<(u64, u64)> {
    let mut out: Vec<(u64, u64)> = text
        .char_indices()
        .map(|(i, _)| lsp_position(text, i))
        .collect();
    out.push(lsp_position(text, text.len()));
    out
}

#[test]
fn every_request_answers_at_every_position() {
    let project = Project::new(&[("shapes.sau", NAV_SHAPES), ("main.sau", NAV_MAIN)]);
    let mut server = Server::start(Some(&project.0));
    server.open(&project.path("main.sau"));
    server.open(&project.path("shapes.sau"));

    let mut wrong = Vec::new();
    for (name, text) in [("main.sau", NAV_MAIN), ("shapes.sau", NAV_SHAPES)] {
        let u = uri(&project.path(name));
        for (line, character) in every_position(text) {
            wrong.extend(ask_everything(&mut server, &u, line, character));
        }
        // Past the end of a line, and past the end of the file: clients
        // send both, after an edit they haven't told the server about yet.
        wrong.extend(ask_everything(&mut server, &u, 3, 400));
        wrong.extend(ask_everything(&mut server, &u, 9000, 0));
        wrong.extend(ask_document(&mut server, &u, 400));
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// The cut points of a person typing `text`: the end of every line, and
/// inside each line every few characters.
fn typing_cuts(text: &str) -> Vec<usize> {
    let mut cuts = Vec::new();
    let mut line_start = 0;
    for (i, c) in text.char_indices() {
        if c == '\n' {
            let mut at = line_start;
            while at < i {
                cuts.push(at);
                at += 5;
                while !text.is_char_boundary(at) {
                    at += 1;
                }
            }
            cuts.push(i);
            line_start = i + 1;
        }
    }
    cuts.push(text.len());
    cuts
}

#[test]
fn typing_the_program_out_never_breaks_the_server() {
    let project = Project::new(&[("shapes.sau", NAV_SHAPES), ("main.sau", "")]);
    let mut server = Server::start(Some(&project.0));
    let main = project.path("main.sau");
    server.open_text(&main, "");
    let u = uri(&main);

    let mut wrong = Vec::new();
    for cut in typing_cuts(NAV_MAIN) {
        let text = &NAV_MAIN[..cut];
        type_text(&mut server, &main, text);
        let (line, character) = lsp_position(text, text.len());
        // Where the person is typing, and somewhere behind it.
        wrong.extend(ask_everything(&mut server, &u, line, character));
        wrong.extend(ask_everything(&mut server, &u, line / 2, 2));
        if cut % 7 == 0 {
            wrong.extend(ask_document(&mut server, &u, line + 1));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));

    // Finished, the program is clean, and navigation works on it.
    server.change(&main, NAV_MAIN);
    assert_eq!(server.errors(&main), Vec::<String>::new());
    let use_of_limit = NAV_MAIN.rfind("LIMIT do").unwrap() + 1;
    let (line, character) = lsp_position(NAV_MAIN, use_of_limit);
    assert!(server.definition_exists(&main, line as u32, character as u32));
}

#[test]
fn deleting_the_program_line_by_line_never_breaks_the_server() {
    let project = Project::new(&[("shapes.sau", NAV_SHAPES), ("main.sau", NAV_MAIN)]);
    let mut server = Server::start(Some(&project.0));
    let main = project.path("main.sau");
    server.open(&main);
    let u = uri(&main);

    // Cut one line out at a time from the top, so every remaining line in
    // turn loses what it was declared after, imported by, or closed with.
    let lines: Vec<&str> = NAV_MAIN.lines().collect();
    let mut wrong = Vec::new();
    for skip in 0..lines.len() {
        let text = lines
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != skip)
            .map(|(_, l)| *l)
            .collect::<Vec<_>>()
            .join("\n");
        type_text(&mut server, &main, &text);
        for line in [0, skip as u64 / 2, skip as u64, lines.len() as u64 - 2] {
            wrong.extend(ask_everything(&mut server, &u, line, 4));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    server.change(&main, NAV_MAIN);
    assert_eq!(server.errors(&main), Vec::<String>::new());
}
