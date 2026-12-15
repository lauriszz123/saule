//! `saule build --shared`: a program without the runtime in it.
//!
//! The output is the program alone behind a first line naming the saule
//! that runs it, so that many programs on one machine share one runtime.
//! `saule run FILE` is what that line asks for, and what follows the file
//! is the program's own, whatever it looks like.

use std::path::{Path, PathBuf};
use std::process::Command;

const PROGRAM: &str = "class Main\n  static fn main()\n    println(String.join(\"|\", Os.args()))\n    println(Project.name)\n    local file = Io.open(Project.root .. \"/assets/note.txt\", IoMode.Read)\n    println(file!.read(\"a\"))\n    file!.close()\n  end\nend\n";

/// A project with one bundled file, in a folder of its own under `name`.
fn project(name: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&root);
    let files = [
        (
            "saule.config",
            "name: \"shared-probe\"\nversion: \"0.1.0\"\nentry: \"src/main.sau\"\nsrc_dirs: [\"src\"]\n",
        ),
        ("src/main.sau", PROGRAM),
        ("assets/note.txt", "kept"),
    ];
    for (rel, body) in files {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("create a directory");
        std::fs::write(&path, body).expect("write a fixture");
    }
    root
}

fn saule() -> Command {
    Command::new(env!("CARGO_BIN_EXE_saule"))
}

/// Build `root` with `options` into `out`.
fn build(root: &Path, out: &Path, options: &[&str]) -> std::process::Output {
    saule()
        .arg("build")
        .arg(root)
        .arg("-o")
        .arg(out)
        .args(options)
        .output()
        .expect("run saule build")
}

fn said(out: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn a_shared_program_is_small_and_runs_on_the_saule_it_names() {
    let root = project("shared_build");
    let out = root.join("build/probe");
    let built = build(&root, &out, &["--shared"]);
    assert!(built.status.success(), "{}", said(&built));

    // The program and its one file, not seven megabytes of runtime.
    let bytes = std::fs::read(&out).expect("the output");
    assert!(bytes.len() < 64 * 1024, "{} bytes", bytes.len());
    let first = String::from_utf8_lossy(&bytes[..bytes.iter().position(|&b| b == b'\n').unwrap()])
        .into_owned();
    let runtime = Path::new(env!("CARGO_BIN_EXE_saule"))
        .canonicalize()
        .expect("this saule");
    assert_eq!(first, format!("#!{} run", runtime.display()));

    // Run by name, as the first line is read on any system: arguments
    // that look like saule's own are the program's.
    let cache = root.join("cache");
    let ran = saule()
        .arg("run")
        .arg(&out)
        .args(["one", "--help", "-o", "two words", "--"])
        .env("XDG_CACHE_HOME", &cache)
        .env("LOCALAPPDATA", &cache)
        .env("HOME", &cache)
        .output()
        .expect("run it");
    assert!(ran.status.success(), "{}", said(&ran));
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout).replace('\r', ""),
        "one|--help|-o|two words|--\nshared-probe\nkept\n"
    );

    // And as a program in its own right, where the system reads that line.
    #[cfg(unix)]
    {
        let ran = Command::new(&out)
            .args(["-v"])
            .env("XDG_CACHE_HOME", &cache)
            .env("HOME", &cache)
            .output()
            .expect("run it directly");
        assert!(ran.status.success(), "{}", said(&ran));
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            "-v\nshared-probe\nkept\n"
        );
    }
}

#[test]
fn the_saule_a_shared_program_names_is_a_whole_path_without_spaces() {
    let root = project("shared_build_paths");
    let out = root.join("build/probe");

    let named = build(&root, &out, &["--shared=/opt/saule/bin/saule"]);
    assert!(named.status.success(), "{}", said(&named));
    let bytes = std::fs::read(&out).expect("the output");
    assert!(bytes.starts_with(b"#!/opt/saule/bin/saule run\n"));

    for (bad, why) in [
        ("--shared=bin/saule", "not a whole path"),
        ("--shared=/my saule/saule", "space"),
    ] {
        let refused = build(&root, &root.join("build/refused"), &[bad]);
        assert!(!refused.status.success(), "{bad} was taken");
        assert!(said(&refused).contains(why), "{}", said(&refused));
        assert!(!root.join("build/refused").exists());
    }
}

#[test]
fn a_file_that_is_no_built_program_is_run_as_before() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("shared_build_plain");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("a folder");
    let file = root.join("plain.sau");
    std::fs::write(&file, "println(String.join(\"|\", Os.args()))\n").expect("a file");
    let ran = saule()
        .arg("run")
        .arg(&file)
        .args(["a", "b"])
        .output()
        .expect("run it");
    assert!(ran.status.success(), "{}", said(&ran));
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout).replace('\r', ""),
        "a|b\n"
    );
}

#[test]
fn a_program_of_more_than_256_modules_runs() {
    // Calls between modules carry the module's number: past the 256th,
    // the window manager's size, it used to be refused. Each module calls
    // the one before it, and each class's `init` calls its parent's in
    // the module before it.
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("many_modules");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).expect("create src");
    std::fs::write(
        root.join("saule.config"),
        "name: \"many\"\nversion: \"0.1.0\"\nentry: \"src/main.sau\"\nsrc_dirs: [\"src\"]\n",
    )
    .expect("write config");
    let n = 300;
    std::fs::write(
        root.join("src/m0.sau"),
        "export fn step0(x: integer) -> integer\n  return x + 1\nend\nexport class K0\n  v: integer = 0\n  fn init(v: integer)\n    self.v = v\n  end\nend\n",
    )
    .expect("write m0");
    for i in 1..n {
        let p = i - 1;
        std::fs::write(
            root.join(format!("src/m{i}.sau")),
            format!(
                "from m{p} import step{p}, K{p}\n\
                 export fn step{i}(x: integer) -> integer\n  return step{p}(x) + 1\nend\n\
                 export class K{i} extends K{p}\n  fn init(v: integer)\n    self.super(v + 1)\n  end\nend\n"
            ),
        )
        .expect("write a module");
    }
    let last = n - 1;
    std::fs::write(
        root.join("src/main.sau"),
        format!(
            "from m{last} import step{last}, K{last}\n\
             class Main\n  static fn main()\n    println(tostring(step{last}(0)))\n    println(tostring(K{last}(0).v))\n  end\nend\n"
        ),
    )
    .expect("write main");
    let out = saule()
        .arg("run")
        .arg(&root)
        .output()
        .expect("run saule run");
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!("{n}\n{last}\n"),
        "{}",
        said(&out)
    );
}

/// A built program's archive (its files, a standalone build's native
/// packages) is unpacked and its program decoded before it runs: none of
/// it is held while it runs. Read from the kernel's count of the
/// program's own memory, with 16 MB of files packed in.
#[cfg(target_os = "linux")]
#[test]
fn a_built_program_does_not_hold_its_archive_while_it_runs() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("archive_let_go");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).expect("a source folder");
    std::fs::create_dir_all(root.join("assets")).expect("an assets folder");
    std::fs::write(
        root.join("saule.config"),
        "name: \"let-go\"\nversion: \"0.1.0\"\nentry: \"src/main.sau\"\nsrc_dirs: [\"src\"]\n",
    )
    .expect("the config");
    let program = "class Main\n  static fn main()\n    local file = Io.open(\"/proc/self/status\", IoMode.Read)\n    for line in String.split(file!.read(\"a\") ?? \"\", \"\\n\") do\n      if String.starts(line, \"RssAnon:\") then\n        println(line)\n      end\n    end\n    file!.close()\n  end\nend\n";
    std::fs::write(root.join("src/main.sau"), program).expect("the program");
    let big: Vec<u8> = (0..16 * 1024 * 1024u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    std::fs::write(root.join("assets/big.bin"), big).expect("a big file");

    let out = root.join("build/let-go");
    for options in [&[][..], &["--shared"][..]] {
        let built = build(&root, &out, options);
        assert!(built.status.success(), "{}", said(&built));
        let cache = root.join("cache");
        let ran = saule()
            .arg("run")
            .arg(&out)
            .env("XDG_CACHE_HOME", &cache)
            .env("HOME", &cache)
            .output()
            .expect("run it");
        assert!(ran.status.success(), "{}", said(&ran));
        let text = String::from_utf8_lossy(&ran.stdout);
        let kb: u64 = text
            .split_whitespace()
            .nth(1)
            .and_then(|n| n.parse().ok())
            .unwrap_or_else(|| panic!("no RssAnon in {text:?}"));
        assert!(kb < 12 * 1024, "{options:?}: {kb} kB of its own while it runs");
    }
}
