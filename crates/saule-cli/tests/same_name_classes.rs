//! Two modules may each declare a class of the same name, and a file may
//! import both, one under an alias. A class is the class its module
//! declared, whatever name the file it is used in has for it (#143).

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

/// A scratch project: `Canvas` in both `paint.sau` and `ui.sau`.
fn project(name: &str, main: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("same_name_classes")
        .join(name);
    let _ = std::fs::remove_dir_all(&root);
    let files = [
        (
            "saule.config",
            "name: \"probe\"\nversion: \"0.1.0\"\nentry: \"src/main.sau\"\nsrc_dirs: [\"src\"]\n",
        ),
        (
            "src/paint.sau",
            "export class Canvas\n  width: integer\n  fn init(width: integer)\n    self.width = width\n  end\nend\n\n\
             export class Graphics\n  static fn getCanvas() -> Canvas?\n    return Canvas(640)\n  end\n\n\
             \x20 static fn wrap(c: Canvas) -> table<Canvas>\n    return {c}\n  end\nend\n",
        ),
        (
            "src/ui.sau",
            "export class Canvas\n  label: string\n  fn init(label: string)\n    self.label = label\n  end\nend\n",
        ),
        ("src/main.sau", main),
    ];
    for (rel, body) in files {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("create a directory");
        std::fs::write(&path, body).expect("write a fixture");
    }
    root
}

/// The messages `saule check --json` reports for `main.sau`.
fn messages(root: &Path) -> Vec<String> {
    let out = Command::new(env!("CARGO_BIN_EXE_saule"))
        .arg("check")
        .arg(root.join("src/main.sau"))
        .arg("--json")
        .output()
        .expect("run saule check");
    let doc: Value = serde_json::from_slice(&out.stdout).expect("JSON on stdout");
    doc["files"]
        .as_array()
        .expect("files")
        .iter()
        .flat_map(|f| f["diagnostics"].as_array().expect("diagnostics").clone())
        .filter_map(|d| d["message"].as_str().map(str::to_string))
        .collect()
}

/// What `saule run` prints for `main.sau`.
fn run(root: &Path) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_saule"))
        .arg("run")
        .arg(root.join("src/main.sau"))
        .output()
        .expect("run saule run");
    assert!(
        out.status.success(),
        "saule run failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("UTF-8")
}

#[test]
fn an_aliased_class_is_the_class_it_names() {
    let root = project(
        "alias",
        "from paint import Graphics, Canvas as Picture\nfrom ui import Canvas\n\n\
         local target: Picture? = Graphics.getCanvas()\n\
         local all: table<Picture> = Graphics.wrap(Picture(320))\n\
         local label: Canvas = Canvas(\"ok\")\n\
         println(target!.width)\nprintln(all[1]!.width)\nprintln(label.label)\n",
    );
    assert_eq!(messages(&root), Vec::<String>::new());
    assert_eq!(run(&root), "640\n320\nok\n");
}

#[test]
fn an_aliased_class_is_not_the_other_class_of_its_name() {
    let root = project(
        "alias-mismatch",
        "from paint import Graphics, Canvas as Picture\nfrom ui import Canvas\n\n\
         local wrong: Canvas? = Graphics.getCanvas()\n",
    );
    let found = messages(&root);
    assert!(
        found.iter().any(|m| m.contains("cannot assign")),
        "the paint Canvas was taken for ui's: {found:?}"
    );
}

/// `getCanvas() -> Canvas?` means the `Canvas` of the file that wrote it,
/// though this file's `Canvas` is another and paint's is not imported (#163).
#[test]
fn a_return_type_is_the_declaring_files_class() {
    let root = project(
        "not-imported",
        "from paint import Graphics\nfrom ui import Canvas\n\n\
         local target = Graphics.getCanvas()!\n\
         target.width = target.width + 1\n\
         println(target.width)\nprintln(Graphics.wrap(target)[1]!.width)\n\
         println(Canvas(\"ok\").label)\n",
    );
    assert_eq!(messages(&root), Vec::<String>::new());
    assert_eq!(run(&root), "641\n641\nok\n");
}

/// The same where this file declares the other `Canvas` itself.
#[test]
fn a_return_type_is_not_this_files_own_class() {
    let root = project(
        "own-class",
        "from paint import Graphics\n\n\
         class Canvas\n  mine: integer = 7\nend\n\n\
         println(Graphics.getCanvas()!.width)\nprintln(Canvas().mine)\n",
    );
    assert_eq!(messages(&root), Vec::<String>::new());
    assert_eq!(run(&root), "640\n7\n");
}

/// Mixing the two up is an error that tells them apart, as a result and as
/// an argument.
#[test]
fn the_other_class_is_named_by_its_module() {
    let root = project(
        "named-in-errors",
        "from paint import Graphics\nfrom ui import Canvas\n\n\
         local wrong: Canvas? = Graphics.getCanvas()\n\
         Graphics.wrap(Canvas(\"no\"))\n",
    );
    let found = messages(&root);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found
            .iter()
            .all(|m| m.contains("paint)") && (m.contains("`Canvas?`") || m.contains("`Canvas`"))),
        "{found:?}"
    );
}

/// A namespace gives the other class a name that can be written, and that
/// is the one its values have.
#[test]
fn a_namespace_names_the_other_class() {
    let root = project(
        "namespace",
        "from ui import Canvas\nimport paint\n\n\
         local target: paint.Canvas? = paint.Graphics.getCanvas()\n\
         println(target!.width)\nprintln(Canvas(\"ok\").label)\n",
    );
    assert_eq!(messages(&root), Vec::<String>::new());
    assert_eq!(run(&root), "640\nok\n");
}

/// `Iterable` and the operator interfaces are every module's, not a type of
/// one name in each: classes from two files implement the same one.
#[test]
fn a_built_in_interface_is_the_same_in_every_module() {
    let list = |class: &str| {
        format!(
            "export class {class} implements Iterable<integer>, OpIndex<integer, integer>\n\
             \x20 fn iter() -> fn() -> integer?\n    local n: integer = 0\n\
             \x20   return fn() -> integer?\n      n = n + 1\n\
             \x20     if n > 2 then return nil end\n      return n\n    end\n  end\n\n\
             \x20 fn index(i: integer) -> integer\n    return i * 10\n  end\nend\n"
        )
    };
    let root = project(
        "built-in-interface",
        "from one import One\nfrom two import Two\n\n\
         for v in One() do println(v) end\nfor v in Two() do println(v) end\n\
         local n: integer = One()[1] + Two()[2]\nprintln(n)\n",
    );
    std::fs::write(root.join("src/one.sau"), list("One")).expect("write a fixture");
    std::fs::write(root.join("src/two.sau"), list("Two")).expect("write a fixture");
    assert_eq!(messages(&root), Vec::<String>::new());
    assert_eq!(run(&root), "1\n2\n1\n2\n30\n");
}

/// Two classes of one name, neither imported, each reached through a class
/// of its own module, and one of those through a re-export and an alias.
#[test]
fn two_unimported_classes_of_one_name_stay_apart() {
    let root = project(
        "neither-imported",
        "from paint import Graphics\nfrom kit import Frame, Drawing\n\n\
         println(Graphics.getCanvas()!.width)\nprintln(Frame().canvas.label)\n\
         local d: Drawing = {Graphics.getCanvas()!}\nprintln(d[1]!.width)\n",
    );
    for (rel, body) in [
        (
            "src/kit.sau",
            "export from frame import Frame\nexport from drawing import Drawing\n",
        ),
        (
            "src/frame.sau",
            "from ui import Canvas\nexport class Frame\n  canvas: Canvas = Canvas(\"in a frame\")\nend\n",
        ),
        (
            "src/drawing.sau",
            "from paint import Canvas\nexport type Drawing = table<Canvas>\n",
        ),
    ] {
        std::fs::write(root.join(rel), body).expect("write a fixture");
    }
    assert_eq!(messages(&root), Vec::<String>::new());
    assert_eq!(run(&root), "640\nin a frame\n640\n");
}
