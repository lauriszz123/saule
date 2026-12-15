//! `saule test` and the stack trace on a runtime error, through the binary.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn scratch(name: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("test_command")
        .join(name);
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create the scratch root");
    root
}

fn write(root: &Path, rel: &str, body: &str) -> PathBuf {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, body).unwrap();
    path
}

fn saule(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_saule"))
        .args(args)
        .current_dir(dir)
        .env("SAULE_HOME", dir.join(".saule-home"))
        .env("NO_COLOR", "1")
        .output()
        .expect("run saule")
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn project(root: &Path) {
    write(
        root,
        "saule.config",
        "name: \"t\"\nversion: \"0.1.0\"\nentry: \"src/main.sau\"\nsrc_dirs: [\"src\"]\n",
    );
    write(
        root,
        "src/calc.sau",
        "export fn add(a: integer, b: integer) -> integer\n  return a + b\nend\n",
    );
    write(
        root,
        "src/main.sau",
        "class Main\n  static fn main()\n    println(\"the program itself\")\n  end\nend\n",
    );
}

#[test]
fn passing_tests_exit_zero() {
    let root = scratch("passing");
    project(&root);
    write(
        &root,
        "tests/calc_tests.sau",
        "from \"calc\" import add\n\nfn test_adds()\n  assert(add(1, 2) == 3)\nend\n\n\
         fn test_adds_again()\n  assert(add(2, 2) == 4)\nend\n",
    );
    let out = saule(&root, &["test"]);
    let shown = text(&out);
    assert!(out.status.success(), "{shown}");
    assert!(shown.contains("ok    test_adds\n"), "{shown}");
    assert!(shown.contains("2 passed, 0 failed"), "{shown}");
    assert!(
        !shown.contains("the program itself"),
        "main must not run: {shown}"
    );
}

#[test]
fn a_failure_is_reported_and_the_rest_still_run() {
    let root = scratch("failing");
    project(&root);
    write(
        &root,
        "tests/mixed.sau",
        "fn test_fails()\n  assert(1 == 2, \"one is not two\")\nend\n\n\
         fn test_throws()\n  throw Error(\"boom\")\nend\n\n\
         fn test_faults()\n  local z: integer = 0\n  println(1 / z)\nend\n\n\
         fn test_passes()\n  assert(true)\nend\n",
    );
    let out = saule(&root, &["test"]);
    let shown = text(&out);
    assert_eq!(out.status.code(), Some(1), "{shown}");
    assert!(shown.contains("one is not two"), "{shown}");
    assert!(shown.contains("boom"), "{shown}");
    assert!(shown.contains("division by zero"), "{shown}");
    assert!(shown.contains("ok    test_passes"), "{shown}");
    assert!(shown.contains("1 passed, 3 failed"), "{shown}");
}

#[test]
fn a_test_can_be_found_beside_the_source_and_filtered() {
    let root = scratch("filter");
    project(&root);
    write(
        &root,
        "src/calc_test.sau",
        "fn test_wanted()\n  assert(true)\nend\n\nfn test_other()\n  assert(false)\nend\n",
    );
    let out = saule(&root, &["test", "--filter", "wanted"]);
    let shown = text(&out);
    assert!(out.status.success(), "{shown}");
    assert!(shown.contains("1 passed, 0 failed"), "{shown}");
}

#[test]
fn a_file_that_does_not_compile_is_a_failure() {
    let root = scratch("broken");
    project(&root);
    write(
        &root,
        "tests/broken.sau",
        "fn test_a()\n  local x: integer = \"s\"\nend\n",
    );
    let out = saule(&root, &["test"]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(text(&out).contains("does not compile"));
}

#[test]
fn no_tests_is_not_a_failure() {
    let root = scratch("none");
    project(&root);
    let out = saule(&root, &["test"]);
    assert!(out.status.success());
    assert!(text(&out).contains("No tests found"));
}

#[test]
fn test_blocks_run_with_their_groups_hooks() {
    let root = scratch("blocks");
    project(&root);
    write(
        &root,
        "tests/blocks.sau",
        "local log: table<string> = {}\n\
         describe \"outer\" do\n\
           before do\n    Table.insert(log, \"before\")\n  end\n\
           after do\n    Table.insert(log, \"after\")\n  end\n\
           describe \"inner\" do\n\
             test \"sees the outer hook\" do\n      expect(log).toEqual({\"before\"})\n    end\n\
           end\n\
           test \"runs after an after\" do\n    expect(#log).toBe(3)\n  end\n\
         end\n",
    );
    let out = saule(&root, &["test"]);
    let shown = text(&out);
    assert!(out.status.success(), "{shown}");
    assert!(shown.contains("ok    outer › inner › sees the outer hook\n"), "{shown}");
    assert!(shown.contains("2 passed, 0 failed"), "{shown}");
}

#[test]
fn a_failed_expect_shows_both_values() {
    let root = scratch("expect");
    project(&root);
    write(
        &root,
        "tests/calc_test.sau",
        "from \"calc\" import add\n\
         test \"adds\" do\n  expect(add(1, 2)).toBe(4)\nend\n\
         test \"negated\" do\n  expect(add(1, 2)).not.toBe(3)\nend\n",
    );
    let out = saule(&root, &["test"]);
    let shown = text(&out);
    assert_eq!(out.status.code(), Some(1), "{shown}");
    assert!(shown.contains("expected: 4"), "{shown}");
    assert!(shown.contains("received: 3"), "{shown}");
    assert!(shown.contains("expect(received).not.toBe(expected)"), "{shown}");
    assert!(shown.contains("0 passed, 2 failed"), "{shown}");
}

#[test]
fn a_mock_stands_in_for_its_class_and_records_calls() {
    let root = scratch("mock");
    project(&root);
    write(
        &root,
        "src/weather.sau",
        "export class Weather\n\
           fn init(city: string)\n  end\n\
           fn temperature() -> float\n    return 20.0\n  end\n\
           fn refresh(force: boolean)\n  end\n\
         end\n\
         export fn report(w: Weather) -> float\n\
           w.refresh(true)\n  return w.temperature()\n\
         end\n",
    );
    write(
        &root,
        "tests/weather_test.sau",
        "from \"weather\" import Weather, report\n\
         test \"stubbed\" do\n\
           local w = Mock.of(Weather)\n\
           Mock.stub(w, \"temperature\", -3.0)\n\
           expect(report(w)).toBe(-3.0)\n\
           expect(Mock.calls(w, \"refresh\")).toEqual({{true}})\n\
         end\n\
         test \"not stubbed\" do\n\
           report(Mock.of(Weather))\n\
         end\n",
    );
    let out = saule(&root, &["test"]);
    let shown = text(&out);
    assert_eq!(out.status.code(), Some(1), "{shown}");
    assert!(shown.contains("ok    stubbed\n"), "{shown}");
    assert!(shown.contains("`Weather.temperature()` was called on a mock"), "{shown}");
}

#[test]
fn a_mock_stands_in_for_an_interface_extern_ones_included() {
    let root = scratch("mock-interface");
    project(&root);
    write(
        &root,
        "src/service.sau",
        "export interface Named\n\
           fn name() -> string\n\
         end\n\
         export interface Shop extends Named\n\
           fn price(item: string, count: integer = 1) -> float\n\
         end\n\
         export extern interface Remote\n\
           fn load(path: string) -> string\n\
           fn save(path: string, text: string)\n\
         end\n\
         export fn total(s: Shop) -> float\n\
           return s.price(\"tea\", 2) + s.price(\"cake\")\n\
         end\n\
         export fn copy(r: Remote) -> nil\n\
           r.save(\"b\", r.load(\"a\"))\n\
         end\n\
         export fn tried(r: Remote) -> string\n\
           try\n\
             r.load(\"a\")\n\
           catch e: Error\n\
             return e.message\n\
           end\n\
           return \"\"\n\
         end\n",
    );
    write(
        &root,
        "tests/service_test.sau",
        "from \"service\" import Shop, Remote, total, copy, tried\n\
         test \"interface\" do\n\
           local s: Shop = Mock.of(Shop)\n\
           Mock.stub(s, \"price\", 1.5)\n\
           Mock.stub(s, \"name\", \"corner\")\n\
           expect(total(s)).toBe(3.0)\n\
           expect(s.name()).toBe(\"corner\")\n\
           expect(Mock.calls(s, \"price\")).toEqual({{\"tea\", 2}, {\"cake\", nil}})\n\
         end\n\
         test \"extern interface\" do\n\
           local r: Remote = Mock.of(Remote)\n\
           Mock.stub(r, \"load\", \"text\")\n\
           copy(r)\n\
           expect(Mock.calls(r, \"save\")).toEqual({{\"b\", \"text\"}})\n\
         end\n\
         test \"a service that fails\" do\n\
           local r: Remote = Mock.of(Remote)\n\
           Mock.on(r, \"load\", fn(path: any) -> string\n\
             throw Error(\"gone\")\n\
           end)\n\
           expect(tried(r)).toBe(\"gone\")\n\
         end\n",
    );
    let out = saule(&root, &["test"]);
    let shown = text(&out);
    assert!(out.status.success(), "{shown}");
    assert!(shown.contains("3 passed, 0 failed"), "{shown}");
}

#[test]
fn tests_import_helpers_kept_in_tests() {
    let root = scratch("helpers");
    project(&root);
    write(&root, "tests/support/Twice.sau", "export fn twice(n: integer) -> integer\n  return n * 2\nend\n");
    write(
        &root,
        "tests/model/twice_test.sau",
        "from support.Twice import twice\n\
         test \"twice\" do\n  expect(twice(4)).toBe(8)\nend\n",
    );
    let out = saule(&root, &["test"]);
    let shown = text(&out);
    assert!(out.status.success(), "{shown}");
    assert!(shown.contains("1 passed, 0 failed"), "{shown}");
}

#[test]
fn libraries_see_a_test_running() {
    let root = scratch("env");
    project(&root);
    write(
        &root,
        "tests/env_test.sau",
        "test \"env\" do\n\
           expect(Os.getenv(\"SAULE_TEST\")).toBe(\"1\")\n\
           expect(Os.getenv(\"SAULE_TEST_ROOT\") ?? \"\").toContain(\"env\")\n\
           expect(Os.getenv(\"SAULE_UPDATE_SNAPSHOTS\")).toBe(Os.getenv(\"WANT\"))\n\
         end\n",
    );
    let out = saule(&root, &["test"]);
    assert!(out.status.success(), "{}", text(&out));
    let out = Command::new(env!("CARGO_BIN_EXE_saule"))
        .args(["test", "--update-snapshots"])
        .current_dir(&root)
        .env("SAULE_HOME", root.join(".saule-home"))
        .env("WANT", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out));
}

#[test]
fn fakes_last_one_test() {
    let root = scratch("fakes");
    project(&root);
    write(
        &root,
        "tests/fakes_test.sau",
        "test \"faked\" do\n\
           Fake.clock(1000)\n  Os.sleep(30.0)\n  expect(Os.time()).toBe(1030)\n\
           Fake.command(\"curl\", fn(args: table<string>) -> (integer, string)\n\
             return 7, args[1]\n  end)\n\
           local code, out, err = Os.capture(\"curl 'a b'\")\n\
           expect(code).toBe(7)\n  expect(out).toBe(\"a b\")\n\
           local home = Fake.home()\n  expect(Os.getenv(\"HOME\")).toBe(home)\n\
           expect(Os.getenv(\"XDG_DATA_HOME\")).toBe(home .. \"/.local/share\")\n\
           expect(Os.getenv(\"XDG_CACHE_HOME\")).toBe(home .. \"/.cache\")\n\
           expect(Os.getenv(\"XDG_STATE_HOME\")).toBe(home .. \"/.local/state\")\n\
         end\n\
         test \"real again\" do\n\
           expect(Os.time()).toBeGreaterThan(1030)\n\
           expect(Os.getenv(\"HOME\") ?? \"\").not.toContain(\"saule-test-home\")\n\
         end\n",
    );
    let out = saule(&root, &["test"]);
    let shown = text(&out);
    assert!(out.status.success(), "{shown}");
    assert!(shown.contains("2 passed, 0 failed"), "{shown}");
}

#[test]
fn a_folder_inside_the_project_runs_its_tests_only() {
    let root = scratch("folder");
    project(&root);
    write(&root, "tests/a/one.sau", "from \"calc\" import add\ntest \"one\" do\n  expect(add(1, 1)).toBe(2)\nend\n");
    write(&root, "tests/b/two.sau", "test \"two\" do\n  expect(1).toBe(2)\nend\n");
    let out = saule(&root.join("tests"), &["test", "a"]);
    let shown = text(&out);
    assert!(out.status.success(), "{shown}");
    assert!(shown.contains("1 passed, 0 failed"), "{shown}");
}

const CHAIN: &str = "fn divide(a: integer, b: integer) -> integer\n  return a / b\nend\n\n\
fn middle() -> integer\n  local r: integer = divide(1, 0)\n  return r\nend\n\n\
class Runner\n  static fn go() -> integer\n    local r: integer = middle()\n    return r\n  end\nend\n\n\
println(Runner.go())\n";

#[test]
fn a_runtime_error_shows_how_the_program_got_there() {
    let root = scratch("trace");
    let file = write(&root, "t.sau", CHAIN);
    let out = saule(&root, &["run", file.to_str().unwrap()]);
    let shown = text(&out);
    assert_eq!(out.status.code(), Some(1), "{shown}");
    assert!(shown.contains("division by zero"), "{shown}");
    assert!(shown.contains("stack trace"), "{shown}");
    let divide = shown.find("at divide").expect("divide");
    let middle = shown.find("at middle (t.sau:6)").expect(&shown);
    let go = shown.find("(t.sau:12)").expect(&shown);
    assert!(divide < middle && middle < go, "innermost first: {shown}");
}

#[test]
fn an_uncaught_throw_shows_its_trace_and_a_caught_one_leaves_none() {
    let root = scratch("throw");
    let file = write(
        &root,
        "t.sau",
        "fn inner()\n  throw Error(\"caught\")\nend\n\nfn safe()\n  try\n    inner()\n  catch e: Error\n    println(e.message)\n  end\nend\n\n\
         fn thrower()\n  throw Error(\"boom\")\nend\n\nfn outer()\n  safe()\n  thrower()\n  println(\"unreachable\")\nend\n\nouter()\n",
    );
    let out = saule(&root, &["run", file.to_str().unwrap()]);
    let shown = text(&out);
    assert_eq!(out.status.code(), Some(1), "{shown}");
    assert!(shown.contains("thrower"), "{shown}");
    assert!(shown.contains("outer"), "{shown}");
    let trace = &shown[shown.find("stack trace").expect(&shown)..];
    assert!(!trace.contains("inner"), "a caught throw is over: {trace}");
}

#[test]
fn a_failure_with_no_calls_needs_no_trace() {
    let root = scratch("shallow");
    let file = write(&root, "t.sau", "local z: integer = 0\nprintln(1 / z)\n");
    let out = saule(&root, &["run", file.to_str().unwrap()]);
    assert!(!text(&out).contains("stack trace"), "{}", text(&out));
}

#[test]
fn runaway_recursion_reports_a_bounded_trace() {
    let root = scratch("deep");
    let file = write(
        &root,
        "t.sau",
        "fn down(n: integer) -> integer\n  local r: integer = down(n + 1)\n  return r\nend\n\nprintln(down(0))\n",
    );
    let out = saule(&root, &["run", file.to_str().unwrap()]);
    let shown = text(&out);
    assert_eq!(out.status.code(), Some(1), "{shown}");
    assert!(
        shown.lines().count() < 120,
        "{} lines",
        shown.lines().count()
    );
    assert!(shown.contains("more"), "{shown}");
}

#[test]
fn a_test_file_named_after_the_module_it_tests_imports_the_module() {
    let root = scratch("own_name");
    project(&root);
    write(
        &root,
        "tests/calc.sau",
        "from \"calc\" import add\n\ntest \"adds\" do\n  expect(add(2, 3)).toBe(5)\nend\n",
    );
    let checked = saule(&root, &["check"]);
    assert!(checked.status.success(), "{}", text(&checked));
    let tested = saule(&root, &["test", "tests/calc.sau"]);
    assert!(tested.status.success(), "{}", text(&tested));
    assert!(text(&tested).contains("1 passed"), "{}", text(&tested));
}
