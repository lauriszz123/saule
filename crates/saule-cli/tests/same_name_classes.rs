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
