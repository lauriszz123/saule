//! Navigation through the real server, checked as a property of every
//! occurrence rather than one example at a time.
//!
//! Each name in the program below is listed with all of its occurrences, the
//! declaration first. From *every* occurrence, go to definition must land on
//! the declaration, find references must answer exactly the whole list, and
//! document highlight exactly the part of it in the open file. A navigation
//! feature that works from the declaration and not from the third use, or
//! from a use and not from the import line, is the failure this is for.

use super::*;

pub(super) const SHAPES: &str = "\
export const UNIT: integer = 1

export class Shape
  size: integer

  fn init(size: integer)
    self.size = size
  end
end

export fn area(s: Shape) -> integer
  return s.size * s.size
end
";

pub(super) const MAIN: &str = "\
from \"shapes\" import Shape, area, UNIT as U
import shapes

const LIMIT: integer = 3
local total = 0

enum Kind
  Small,
  Big
end

interface Named
  fn name() -> string
end

type Score = integer

class Box implements Named
  static count: integer = 0
  const side: integer
  label: string = \"\"

  fn init(side: integer)
    self.side = side
    count += 1
    Box.count += 0
  end

  fn name() -> string
    return self.label
  end

  fn grow(by: integer) -> Box
    return Box(self.side + by)
  end
end

fn measure(b: Box, k: Kind) -> Score
  local scale = LIMIT
  local f = fn(x: integer) -> integer
    return x * scale
  end
  for i = 1, LIMIT do
    total += f(i)
  end
  try
    throw Error(\"x\")
  catch e: Error
    println(e.message)
  end
  local word = match k
    case Kind.Small then \"s\"
    case Kind.Big then \"b\"
  end
  println(word)
  return b.grow(1).side + area(Shape(2)) + U + shapes.UNIT
end

local box = Box(2)
println(measure(box, Kind.Big), box.name(), total)
";

/// One occurrence: the `nth` (from 1) time `word` stands as a whole
/// identifier in `file`, outside strings and comments.
#[derive(Clone, Copy, Debug)]
pub(super) struct Occ {
    pub file: &'static str,
    pub word: &'static str,
    pub nth: usize,
}

pub(super) const fn at(file: &'static str, word: &'static str, nth: usize) -> Occ {
    Occ { file, word, nth }
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// Byte offsets of `word` as a whole identifier in `text`, skipping string
/// literals and `--` comments.
pub(super) fn identifier_offsets(text: &str, word: &str) -> Vec<usize> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i += 1;
            }
            b'-' if bytes.get(i + 1) == Some(&b'-') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            c if is_ident(c) => {
                let start = i;
                while i < bytes.len() && is_ident(bytes[i]) {
                    i += 1;
                }
                if &text[start..i] == word {
                    out.push(start);
                }
            }
            _ => i += 1,
        }
    }
    out
}

/// The LSP position — line, and column in UTF-16 code units — of a byte
/// offset.
pub(super) fn lsp_position(text: &str, offset: usize) -> (u64, u64) {
    let before = &text[..offset];
    let line = before.matches('\n').count() as u64;
    let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let column = text[line_start..offset].encode_utf16().count() as u64;
    (line, column)
}

pub(super) struct Files<'a> {
    pub project: &'a Project,
    pub texts: &'a [(&'static str, &'a str)],
}

impl Files<'_> {
    fn text(&self, file: &str) -> &str {
        self.texts
            .iter()
            .find(|(name, _)| *name == file)
            .map(|(_, t)| *t)
            .unwrap_or_else(|| panic!("no file {file}"))
    }

    /// `(uri, line, column)` of an occurrence's first character.
    pub fn locate(&self, occ: Occ) -> (String, u64, u64) {
        let text = self.text(occ.file);
        let offsets = identifier_offsets(text, occ.word);
        let offset = *offsets.get(occ.nth - 1).unwrap_or_else(|| {
            panic!(
                "{} has {} occurrences of `{}`, not {}",
                occ.file,
                offsets.len(),
                occ.word,
                occ.nth
            )
        });
        let (line, column) = lsp_position(text, offset);
        (uri(&self.project.path(occ.file)), line, column)
    }
}

/// `(uri, line, column)` of the start of each location in a definition,
/// references or highlight answer, sorted.
pub(super) fn starts(result: &Value, default_uri: &str) -> Vec<(String, u64, u64)> {
    let items: Vec<Value> = match result {
        Value::Null => Vec::new(),
        Value::Array(a) => a.clone(),
        other => vec![other.clone()],
    };
    let mut out: Vec<(String, u64, u64)> = items
        .iter()
        .map(|item| {
            // A `LocationLink` names its target; a `Location` its range; a
            // highlight has a range and no uri.
            let uri = item["targetUri"]
                .as_str()
                .or_else(|| item["uri"].as_str())
                .unwrap_or(default_uri)
                .to_string();
            let range = if item["targetSelectionRange"].is_object() {
                &item["targetSelectionRange"]
            } else {
                &item["range"]
            };
            (
                uri,
                range["start"]["line"].as_u64().unwrap(),
                range["start"]["character"].as_u64().unwrap(),
            )
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

pub(super) fn ask(
    server: &mut Server,
    method: &str,
    uri: &str,
    line: u64,
    character: u64,
) -> Value {
    let mut params = json!({
        "textDocument": {"uri": uri},
        "position": {"line": line, "character": character},
    });
    if method == "textDocument/references" {
        params["context"] = json!({"includeDeclaration": true});
    }
    server.request(method, params)
}

/// Check every occurrence of every group, and return what was wrong.
pub(super) fn check_groups(
    server: &mut Server,
    files: &Files,
    groups: &[(&str, &[Occ])],
) -> Vec<String> {
    let mut wrong = Vec::new();
    for (name, group) in groups {
        let decl = files.locate(group[0]);
        let mut all: Vec<_> = group.iter().map(|o| files.locate(*o)).collect();
        all.sort();
        for occ in group.iter() {
            let (u, line, column) = files.locate(*occ);
            // One character in, so the cursor is on the name, not before it.
            let defs = starts(
                &ask(server, "textDocument/definition", &u, line, column + 1),
                &u,
            );
            if defs != [decl.clone()] {
                wrong.push(format!(
                    "{name}: definition from {occ:?} gave {defs:?}, want {decl:?}"
                ));
            }
            let refs = starts(
                &ask(server, "textDocument/references", &u, line, column + 1),
                &u,
            );
            if refs != all {
                wrong.push(format!(
                    "{name}: references from {occ:?} gave {refs:?}, want {all:?}"
                ));
            }
            let here: Vec<_> = all.iter().filter(|(f, _, _)| *f == u).cloned().collect();
            let highlights = starts(
                &ask(
                    server,
                    "textDocument/documentHighlight",
                    &u,
                    line,
                    column + 1,
                ),
                &u,
            );
            if highlights != here {
                wrong.push(format!(
                    "{name}: highlights from {occ:?} gave {highlights:?}, want {here:?}"
                ));
            }
            // Whatever can be navigated from has something to say on hover.
            let hover = ask(server, "textDocument/hover", &u, line, column + 1);
            if hover["contents"]["value"]
                .as_str()
                .unwrap_or_default()
                .is_empty()
            {
                wrong.push(format!("{name}: no hover on {occ:?}"));
            }
        }
    }
    wrong
}

const M: &str = "main.sau";
const S: &str = "shapes.sau";

#[test]
fn a_module_variable_read_in_a_function_hovers_as_declared() {
    let project = Project::new(&[(S, SHAPES), (M, MAIN)]);
    let mut server = Server::start(Some(&project.0));
    server.open(&project.path(M));
    let files = Files {
        project: &project,
        texts: &[(S, SHAPES), (M, MAIN)],
    };
    for (occ, want) in [
        (at(M, "LIMIT", 3), "(const) LIMIT: integer"),
        (at(M, "total", 2), "total: integer"),
    ] {
        let (u, line, column) = files.locate(occ);
        let card = ask(&mut server, "textDocument/hover", &u, line, column + 1);
        let text = card["contents"]["value"].as_str().unwrap_or_default();
        assert!(text.contains(want), "{occ:?}: {text:?}");
    }
}

#[test]
fn every_occurrence_of_a_name_navigates_to_the_same_places() {
    let project = Project::new(&[(S, SHAPES), (M, MAIN)]);
    let mut server = Server::start(Some(&project.0));
    server.open(&project.path(M));
    server.open(&project.path(S));
    assert_eq!(server.errors(&project.path(M)), Vec::<String>::new());
    let files = Files {
        project: &project,
        texts: &[(S, SHAPES), (M, MAIN)],
    };

    let groups: &[(&str, &[Occ])] = &[
        (
            "constant",
            &[at(M, "LIMIT", 1), at(M, "LIMIT", 2), at(M, "LIMIT", 3)],
        ),
        (
            "module local",
            &[at(M, "total", 1), at(M, "total", 2), at(M, "total", 3)],
        ),
        (
            "enum",
            &[
                at(M, "Kind", 1),
                at(M, "Kind", 2),
                at(M, "Kind", 3),
                at(M, "Kind", 4),
                at(M, "Kind", 5),
            ],
        ),
        ("variant", &[at(M, "Small", 1), at(M, "Small", 2)]),
        (
            "variant used twice",
            &[at(M, "Big", 1), at(M, "Big", 2), at(M, "Big", 3)],
        ),
        ("interface", &[at(M, "Named", 1), at(M, "Named", 2)]),
        ("alias", &[at(M, "Score", 1), at(M, "Score", 2)]),
        (
            "class",
            &[
                at(M, "Box", 1),
                at(M, "Box", 2),
                at(M, "Box", 3),
                at(M, "Box", 4),
                at(M, "Box", 5),
                at(M, "Box", 6),
            ],
        ),
        (
            "static field",
            &[at(M, "count", 1), at(M, "count", 2), at(M, "count", 3)],
        ),
        (
            "const field",
            &[
                at(M, "side", 1),
                at(M, "side", 3),
                at(M, "side", 5),
                at(M, "side", 6),
            ],
        ),
        (
            "parameter named like a field",
            &[at(M, "side", 2), at(M, "side", 4)],
        ),
        ("field", &[at(M, "label", 1), at(M, "label", 2)]),
        ("method", &[at(M, "grow", 1), at(M, "grow", 2)]),
        (
            "method implementing an interface",
            &[at(M, "name", 2), at(M, "name", 3)],
        ),
        ("method parameter", &[at(M, "by", 1), at(M, "by", 2)]),
        ("function", &[at(M, "measure", 1), at(M, "measure", 2)]),
        ("parameter", &[at(M, "b", 1), at(M, "b", 2)]),
        ("parameter matched on", &[at(M, "k", 1), at(M, "k", 2)]),
        ("captured local", &[at(M, "scale", 1), at(M, "scale", 2)]),
        ("lambda", &[at(M, "f", 1), at(M, "f", 2)]),
        ("lambda parameter", &[at(M, "x", 1), at(M, "x", 2)]),
        ("loop variable", &[at(M, "i", 1), at(M, "i", 2)]),
        ("caught error", &[at(M, "e", 1), at(M, "e", 2)]),
        ("match result", &[at(M, "word", 1), at(M, "word", 2)]),
        (
            "top-level instance",
            &[at(M, "box", 1), at(M, "box", 2), at(M, "box", 3)],
        ),
        (
            "imported class",
            &[
                at(S, "Shape", 1),
                at(S, "Shape", 2),
                at(M, "Shape", 1),
                at(M, "Shape", 2),
            ],
        ),
        (
            "imported function",
            &[at(S, "area", 1), at(M, "area", 1), at(M, "area", 2)],
        ),
        (
            "field in another file",
            &[
                at(S, "size", 1),
                at(S, "size", 3),
                at(S, "size", 5),
                at(S, "size", 6),
            ],
        ),
        ("its parameter", &[at(S, "size", 2), at(S, "size", 4)]),
        (
            "parameter used twice",
            &[at(S, "s", 1), at(S, "s", 2), at(S, "s", 3)],
        ),
    ];
    let wrong = check_groups(&mut server, &files, groups);
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// The places where two names are spelled alike and are still two names,
/// and one where a name is read before the line that declares it.
const EDGES: &str = "\
from \"area\" import area

local n = 1
local count = 5

fn early() -> integer
  return later + n + area()
end

fn shadow(n: integer) -> integer
  return n
end

class Tally
  static count: integer = 0

  fn bump()
    count += 1
  end
end

local later = 2
count += early() + shadow(3)
println(count, Tally.count)
";

const AREA: &str = "export fn area() -> integer\n  return 1\nend\n";

#[test]
fn names_spelled_alike_stay_apart_and_order_does_not_hide_one() {
    const E: &str = "edges.sau";
    const A: &str = "area.sau";
    let project = Project::new(&[(A, AREA), (E, EDGES)]);
    let mut server = Server::start(Some(&project.0));
    server.open(&project.path(E));
    server.open(&project.path(A));
    assert_eq!(server.errors(&project.path(E)), Vec::<String>::new());
    let files = Files {
        project: &project,
        texts: &[(A, AREA), (E, EDGES)],
    };

    let groups: &[(&str, &[Occ])] = &[
        // A function runs after the module has, so it reads a variable
        // declared below it.
        (
            "read above its declaration",
            &[at(E, "later", 2), at(E, "later", 1)],
        ),
        ("module variable", &[at(E, "n", 1), at(E, "n", 2)]),
        ("parameter shadowing it", &[at(E, "n", 3), at(E, "n", 4)]),
        (
            "module variable named like a static",
            &[at(E, "count", 1), at(E, "count", 4), at(E, "count", 5)],
        ),
        (
            "static named like a module variable",
            &[at(E, "count", 2), at(E, "count", 3), at(E, "count", 6)],
        ),
        // The path `"area"` spells the name too; the import's name is the
        // word after `import`.
        (
            "import named like its path",
            &[at(A, "area", 1), at(E, "area", 1), at(E, "area", 2)],
        ),
    ];
    let wrong = check_groups(&mut server, &files, groups);
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
