//! `const` through the real server, the way an editor meets it: the errors
//! it shows and takes back, across files, and what hover, completion and
//! formatting do with the keyword.

use super::*;

const LIMITS: &str = "export const MAX: integer = 8\nexport count: integer = 0\n";

const MAIN: &str = "\
from \"limits\" import MAX, count
const LOCAL_MAX: integer = 3
MAX = 1
count = MAX + LOCAL_MAX
class Player
  const id: integer
  fn init(id: integer)
    self.id = id
  end
  fn rename()
    self.id = 0
  end
end
";

#[test]
fn the_editor_flags_writes_to_constants_and_follows_their_module() {
    let project = Project::new(&[("limits.sau", LIMITS), ("main.sau", MAIN)]);
    let (limits, main) = (project.path("limits.sau"), project.path("main.sau"));
    let mut server = Server::start(Some(&project.0));
    server.open(&main);

    let mut errors = server.errors(&main);
    errors.sort();
    assert_eq!(
        errors,
        [
            "cannot assign to constant `MAX`",
            "cannot assign to constant field `Player.id`",
        ],
    );
    // Each on the line that writes, not the line that declares.
    let lines: Vec<u64> = server.diagnostics[&uri(&main)]
        .iter()
        .map(|d| d["range"]["start"]["line"].as_u64().unwrap())
        .collect();
    assert!(lines.contains(&2) && lines.contains(&10), "{lines:?}");

    // The imported module drops `const`, unsaved: the importer's error goes.
    server.open(&limits);
    server.change(&limits, &LIMITS.replace("export const", "export"));
    assert_eq!(
        server.errors(&main),
        ["cannot assign to constant field `Player.id`"]
    );
    // …and comes back with it.
    server.change(&limits, LIMITS);
    assert_eq!(server.errors(&main).len(), 2);

    // Fixing the file clears it.
    server.change(
        &main,
        &MAIN
            .replace("MAX = 1\n", "")
            .replace("    self.id = 0\n", ""),
    );
    assert_eq!(server.errors(&main), Vec::<String>::new());
}

#[test]
fn an_imported_class_s_constant_field_follows_its_module() {
    const SHAPES: &str =
        "export class Box\n  const size: integer = 1\n  static const MAX: integer = 9\nend\n";
    const USES: &str = "from \"shapes\" import Box\nlocal b = Box()\nb.size = 2\n";
    let project = Project::new(&[("shapes.sau", SHAPES), ("main.sau", USES)]);
    let (shapes, main) = (project.path("shapes.sau"), project.path("main.sau"));
    let mut server = Server::start(Some(&project.0));
    server.open(&main);
    assert_eq!(
        server.errors(&main),
        ["cannot assign to constant field `Box.size`"]
    );

    server.open(&shapes);
    server.change(&shapes, &SHAPES.replace("  const size", "  size"));
    assert_eq!(server.errors(&main), Vec::<String>::new());

    // A static one, written through the class.
    server.change(&main, &USES.replace("b.size = 2", "Box.MAX = 2"));
    assert_eq!(
        server.errors(&main),
        ["cannot assign to static constant `Box.MAX`"]
    );
    server.change(&shapes, &SHAPES.replace("static const", "static"));
    assert_eq!(server.errors(&main), Vec::<String>::new());
}

#[test]
fn the_editor_reports_a_constant_without_a_value_at_its_name() {
    let project = Project::new(&[(
        "a.sau",
        "local ok = 1\nconst MAX: integer\nlocal also = 2\n",
    )]);
    let file = project.path("a.sau");
    let mut server = Server::start(Some(&project.0));
    server.open(&file);
    assert_eq!(server.errors(&file), ["constant `MAX` has no value"]);
    let range = &server.diagnostics[&uri(&file)][0]["range"];
    assert_eq!(range["start"], json!({"line": 1, "character": 6}));
    assert_eq!(range["end"], json!({"line": 1, "character": 9}));
}

#[test]
fn hover_says_const() {
    let project = Project::new(&[("limits.sau", LIMITS), ("main.sau", MAIN)]);
    let main = project.path("main.sau");
    let mut server = Server::start(Some(&project.0));
    server.open(&main);

    let local = server.hover(&main, 1, 8);
    assert!(local.contains("(const) LOCAL_MAX: integer"), "{local}");
    // A use of it, not only its declaration.
    let used = server.hover(&main, 3, 16);
    assert!(used.contains("(const) LOCAL_MAX: integer"), "{used}");
    let field = server.hover(&main, 5, 9);
    assert!(
        field.contains("(field) const Player.id: integer"),
        "{field}"
    );

    let limits = project.path("limits.sau");
    server.open(&limits);
    let exported = server.hover(&limits, 0, 14);
    assert!(
        exported.contains("(export const) MAX: integer"),
        "{exported}"
    );
}

#[test]
fn completion_offers_const_where_a_declaration_begins() {
    let source = "\nclass K\n  \n  static \nend\nfn f()\n  \nend\n";
    let project = Project::new(&[("a.sau", source)]);
    let file = project.path("a.sau");
    let mut server = Server::start(Some(&project.0));
    server.open(&file);

    for (line, character) in [(0, 0), (2, 2), (3, 9), (6, 2)] {
        let got = complete(&mut server, &file, line, character);
        assert!(got.iter().any(|l| l == "const"), "line {line}: {got:?}");
    }
}

#[test]
fn formatting_through_the_server_keeps_every_const() {
    let source = "const MAX: integer = 8\n\nexport const NAME = \"n\"\n\nclass C\n  static const limit: integer = 2\n  local const secret: string = \"s\"\n  const id: integer = 0\nend\n";
    let project = Project::new(&[("a.sau", source)]);
    let file = project.path("a.sau");
    let mut server = Server::start(Some(&project.0));
    server.open(&file);
    assert_eq!(server.errors(&file), Vec::<String>::new());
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
