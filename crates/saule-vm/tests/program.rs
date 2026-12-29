//! Whole-program compilation across modules (`VM_DESIGN.md` §14, §24.2).
//!
//! The property these tests exist for is the one §24.2 calls the worst bug
//! this project could ship: a class laid out twice, once where it is declared
//! and once where it is extended, so a `GETF` compiled against one reads a
//! field of the other. A program-global class table makes that
//! unrepresentable — these assert that it really is one table.

use std::path::{Path, PathBuf};

/// Write a throwaway project and hand back its directory.
///
/// Files are written under the crate's `target/` so a failing test leaves
/// them behind for inspection rather than in a system temp directory.
fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create project dir");
    for (file, body) in files {
        let path = dir.join(file);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create subdir");
        }
        std::fs::write(&path, body).expect("write module");
    }
    dir
}

fn compile(entry: &Path) -> saule_vm::program::Program {
    saule_runtime::init();
    match saule_vm::program::compile(entry) {
        Ok(p) => p,
        Err(e) => panic!("expected `{}` to compile: {e}", entry.display()),
    }
}

#[test]
fn a_subclass_extends_a_parent_from_another_module() {
    // The 24-file cause, end to end. `Derived`'s field slots must extend
    // `Base`'s *real* ones, which is only true if both were laid out into
    // the same table.
    let dir = project(
        "cross_module_inherit",
        &[
            (
                "shapes.sau",
                "export class Base\n\
                 \x20 fn init()\n\
                 \x20   self.a = 1\n\
                 \x20 end\n\
                 \x20 a: integer\n\
                 \x20 fn describe() -> string\n\
                 \x20   return \"base\"\n\
                 \x20 end\n\
                 end\n",
            ),
            (
                "main.sau",
                "from shapes import Base\n\
                 class Derived extends Base\n\
                 \x20 fn init()\n\
                 \x20   self.super()\n\
                 \x20   self.b = 2\n\
                 \x20 end\n\
                 \x20 b: integer\n\
                 end\n\
                 class Main\n\
                 \x20 static fn main()\n\
                 \x20   local d: Derived = Derived()\n\
                 \x20   println(d.describe())\n\
                 \x20 end\n\
                 end\n",
            ),
        ],
    );

    let program = compile(&dir.join("main.sau"));

    // Post-order: the imported module is compiled — and will be run —
    // before the module that imports it.
    assert_eq!(program.modules.len(), 2);
    assert_eq!(
        program.entry, 1,
        "the entry module comes last in post-order"
    );

    // One table, seen identically through either chunk. `Rc::ptr_eq` is the
    // assertion that matters: two equal-looking tables would still be the
    // §24.2 bug waiting to happen.
    let a = &program.modules[0];
    let b = &program.modules[1];
    assert!(
        std::rc::Rc::ptr_eq(&a.classes, &b.classes),
        "every module of a program must share one class table"
    );

    let base = a
        .classes
        .iter()
        .position(|c| c.name.as_ref() == "Base")
        .expect("Base");
    let derived = a
        .classes
        .iter()
        .position(|c| c.name.as_ref() == "Derived")
        .expect("Derived");
    assert_eq!(
        a.classes[derived].parent,
        Some(base as u32),
        "the subclass must point at the parent's program-global index"
    );
    // The prefix invariant across a module boundary.
    assert_eq!(a.classes[derived].layout.slot("a"), Some(0));
    assert_eq!(a.classes[derived].layout.slot("b"), Some(1));
    // And the inherited method is reachable through the subclass's vtable.
    let slot = a.classes[derived]
        .vindex
        .get("describe")
        .copied()
        .expect("describe slot");
    assert_ne!(
        a.classes[derived].vtable[slot as usize],
        u32::MAX,
        "an inherited method must be filled in, not left as a placeholder"
    );
}

#[test]
fn an_import_cycle_is_refused_rather_than_looping() {
    let dir = project(
        "cyclic_modules",
        &[
            ("a.sau", "from b import B\nexport class A\nend\n"),
            ("b.sau", "from a import A\nexport class B\nend\n"),
        ],
    );
    saule_runtime::init();
    // Reported against the entry's `import` that led into the cycle, with
    // the module that closes it named inside — the language's diagnostic,
    // since there is no other engine to hand the program to.
    match saule_vm::program::compile(&dir.join("a.sau")) {
        Err(saule_vm::program::ProgramError::Import(
            saule_runtime::RuntimeError::ImportFailed {
                module_label,
                inner,
                ..
            },
        )) => {
            assert!(module_label.ends_with("b.sau"), "{module_label}");
            assert!(inner.to_string().contains("circular import"), "{inner}");
        }
        other => panic!("expected a circular-import error, got {other:?}"),
    }
}

#[test]
fn an_imported_function_is_copied_into_the_importing_module_slot() {
    // An imported name gets a module slot, and the prologue copies the
    // exporter's value into it. Getting this wrong reads `nil` silently,
    // so it is asserted rather than assumed.
    let dir = project(
        "import_value",
        &[
            (
                "lib.sau",
                "export fn double(n: integer) -> integer\n  return n * 2\nend\n",
            ),
            (
                "main.sau",
                "from lib import double\n\
                 class Main\n\
                 \x20 static fn main()\n\
                 \x20   println(double(21))\n\
                 \x20 end\n\
                 end\n",
            ),
        ],
    );
    let program = compile(&dir.join("main.sau"));
    assert_eq!(program.modules.len(), 2);

    // Slot spaces are laid end to end, so the importer's slots start where
    // the exporter's stop. That is what lets the copy be a plain `GETMOD` +
    // `SETMOD` — two indices into one vector, no cross-module opcode.
    let lib = &program.modules[0];
    let main = &program.modules[1];
    assert_eq!(lib.module_slot_base, 0);
    assert_eq!(main.module_slot_base, lib.module_slots);

    // And it runs: the value really arrives, rather than the slot reading
    // `nil` and the call failing somewhere else.
    let out = run_capturing(program);
    assert_eq!(out.trim(), "42");
}

/// Run a program and capture what it printed.
fn run_capturing(program: saule_vm::program::Program) -> String {
    let (sink, ()) = saule_runtime::output::capture(|| {
        saule_vm::run_program(program).expect("the program must run");
    });
    sink.text()
}

#[test]
fn a_module_top_level_runs_before_the_module_that_imports_it() {
    // Post-order is observable: the tree-walker runs an imported module's
    // top level on first import, so a module that prints at the top level
    // prints first. Any other order is a visible divergence.
    let dir = project(
        "module_init_order",
        &[
            (
                "first.sau",
                "println(\"first\")\nexport class Marker\nend\n",
            ),
            (
                "main.sau",
                "from first import Marker\n\
                 println(\"second\")\n\
                 class Main\n\
                 \x20 static fn main()\n\
                 \x20   println(\"main\")\n\
                 \x20 end\n\
                 end\n",
            ),
        ],
    );
    let out = run_capturing(compile(&dir.join("main.sau")));
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines, ["first", "second", "main"]);
}

#[test]
fn a_named_argument_binds_to_an_imported_classs_constructor() {
    // §19 argument binding across a module boundary.
    //
    // `layouts` has been program-global since the imports slice, so `Box`
    // itself resolved fine — but `callee_params` was rebuilt from scratch per
    // module, so the *parameter list* needed to turn `label:` into a position
    // did not exist for a class declared elsewhere. The call refused with
    // `a named argument to a callee the compiler cannot identify`, which is
    // what made `ui-blocks` and `todo-app` fall back on their first
    // `Panel(title: …)`.
    //
    // Both orders are asserted: `width:` before `label:` is the one that
    // proves the reorder ran, since a compiler that merely dropped the names
    // and kept the written order would still pass the first case.
    let dir = project(
        "named_arg_imported_ctor",
        &[
            (
                "boxes.sau",
                "export class Box\n\
                 \x20 fn init(label: string, width: integer = 10)\n\
                 \x20   self.label = label\n\
                 \x20   self.width = width\n\
                 \x20 end\n\
                 \x20 label: string\n\
                 \x20 width: integer\n\
                 \x20 fn show() -> string\n\
                 \x20   return self.label .. \":\" .. tostring(self.width)\n\
                 \x20 end\n\
                 end\n",
            ),
            (
                "main.sau",
                "from boxes import Box\n\
                 class Main\n\
                 \x20 static fn main()\n\
                 \x20   println(Box(label: \"a\").show())\n\
                 \x20   println(Box(width: 3, label: \"b\").show())\n\
                 \x20 end\n\
                 end\n",
            ),
        ],
    );

    // The assertion is as much that this *compiles* as that it prints: before
    // the fix `compile` returned `Unsupported` and the CLI fell back.
    let out = run_capturing(compile(&dir.join("main.sau")));
    assert_eq!(out.trim(), "a:10\nb:3");
}

#[test]
fn a_top_level_fns_parameters_do_not_leak_across_modules() {
    // The boundary the fix deliberately does not cross. `CalleeKey::Method`
    // is keyed on a program-global `ClassIdx` and accumulates safely; a
    // top-level `fn` is keyed on a bare **name**, so it is published by
    // *slot* and seeded only through the importer's own `ImportBinding`.
    //
    // Both modules declare `fn tag`, with the two parameters in opposite
    // order, and `main` does **not** import lib's. A name-keyed accumulation
    // would let the module compiled first answer for the one compiled second
    // and silently swap the arguments — a wrong answer, not a fallback, and
    // the shadowing family of trap 1. `main` imports `seed` only to force the
    // dependency edge, so lib is guaranteed to be compiled first.
    let dir = project(
        "fn_params_no_leak",
        &[
            (
                "lib.sau",
                "export fn seed() -> integer\n\
                 \x20 return 1\n\
                 end\n\
                 fn tag(head: string, tail: string) -> string\n\
                 \x20 return head .. \"|\" .. tail\n\
                 end\n",
            ),
            (
                "main.sau",
                "from lib import seed\n\
                 fn tag(tail: string, head: string) -> string\n\
                 \x20 return head .. \"/\" .. tail\n\
                 end\n\
                 class Main\n\
                 \x20 static fn main()\n\
                 \x20   println(seed())\n\
                 \x20   println(tag(head: \"h\", tail: \"t\"))\n\
                 \x20 end\n\
                 end\n",
            ),
        ],
    );

    // `h/t`, from *main's* `tag`. Lib's would print `h|t`.
    let out = run_capturing(compile(&dir.join("main.sau")));
    assert_eq!(out.trim(), "1\nh/t");
}

#[test]
fn a_named_argument_binds_to_an_imported_fn() {
    // The gap the leak test above turned up on its first run: a class's
    // methods were reachable across a module boundary but a plain exported
    // `fn`'s parameters were not, so `tag(head: …)` on an imported `tag`
    // refused with the same message the imported constructor used to.
    //
    // The alias is the point of the second call: an importer binds the
    // exporter's parameter list under *its own* name for it, so seeding by
    // name at the exporter would bind nothing here.
    let dir = project(
        "named_arg_imported_fn",
        &[
            (
                "lib.sau",
                "export fn tag(head: string, tail: string) -> string\n\
                 \x20 return head .. \"|\" .. tail\n\
                 end\n",
            ),
            (
                "main.sau",
                "from lib import tag\n\
                 from lib import tag as mark\n\
                 class Main\n\
                 \x20 static fn main()\n\
                 \x20   println(tag(tail: \"t\", head: \"h\"))\n\
                 \x20   println(mark(tail: \"y\", head: \"x\"))\n\
                 \x20 end\n\
                 end\n",
            ),
        ],
    );

    let out = run_capturing(compile(&dir.join("main.sau")));
    assert_eq!(out.trim(), "h|t\nx|y");
}

#[test]
fn an_override_of_an_imported_method_is_inherited_by_its_own_subclass() {
    // The §24.2 bug, found by `examples/UI Project` and reproducible in four
    // files. `B` overrides a method it inherited from `A` in **another,
    // already-compiled** module, and `C` — in `B`'s module — extends `B`
    // without overriding. `C.who()` must run `B`'s body.
    //
    // It ran `A`'s. Pass 1 clones the parent's vtable for slot *numbering*,
    // and an override recorded itself in `member_of_vslot` without clearing
    // the proto index already sitting in that slot. Across a module boundary
    // that index is real and filled, so `C`, laid out before `B`'s codegen,
    // cloned `A`'s index — and Pass 2a then skipped the slot because it was
    // not `u32::MAX`.
    //
    // Single-module hierarchies never showed it: there the parent's slot is
    // still a placeholder at Pass 1, so the sweep does the right thing. It
    // needs an ancestor that has already been compiled, which is exactly
    // what an `import` gives.
    //
    // What made it *visible* was a crash — `A`'s proto index was past the
    // end of `C`'s module's proto vector. With a longer module it would have
    // silently called the wrong function, which is the failure §24.2 calls
    // the worst this project could ship.
    let dir = project(
        "override_across_modules",
        &[
            (
                "base.sau",
                "export class A\n\
                 \x20 fn who() -> string\n    return \"A\"\n  end\n\
                 \x20 fn tag() -> string\n    return \"<\" .. self.who() .. \">\"\n  end\n\
                 end\n",
            ),
            (
                "mid.sau",
                "from base import *\n\
                 export class B extends A\n\
                 \x20 fn who() -> string\n    return \"B\"\n  end\n\
                 end\n\
                 export class C extends B\n\
                 end\n",
            ),
            (
                "main.sau",
                "from mid import *\n\
                 from base import *\n\
                 class Main\n\
                 \x20 static fn main()\n\
                 \x20   local c: A = C()\n\
                 \x20   local b: A = B()\n\
                 \x20   println(b.who() .. c.who())\n\
                 \x20   println(c.tag())\n\
                 \x20 end\n\
                 end\n",
            ),
        ],
    );

    // `BB`, not `BA`: `C` inherits `B`'s override, not `A`'s original. And
    // `tag`, itself inherited from `A`, must dispatch back down to it.
    assert_eq!(
        run_capturing(compile(&dir.join("main.sau"))).trim(),
        "BB\n<B>"
    );
}

#[test]
fn constructing_an_imported_class_calls_its_own_field_initializer() {
    // A class whose field defaults are not constants gets a synthetic
    // `field_init` proto, and `construct_to` calls it with `CALLK`. `CALLK`
    // names its target as `(module, proto)` — and this passed the module
    // doing the *constructing* rather than the one that declared the class.
    //
    // A `ProtoIdx` means nothing outside its own chunk, so constructing an
    // imported class ran whatever function happened to sit at that index in
    // the caller's own module, with the fresh instance as its receiver. In
    // `examples/UI Project` that was `AnimatedBuilder.body` reading a field
    // of a `Tween`.
    //
    // `filler.sau` exists to make the two modules' proto vectors disagree:
    // with identical numbering the wrong index can still land on the right
    // function and the bug hides.
    let dir = project(
        "imported_field_init",
        &[
            (
                "vals.sau",
                "export fn seed() -> integer\n  return 41\nend\n",
            ),
            (
                "shapes.sau",
                "from vals import *\n\
                 export class Boxed\n\
                 \x20 -- Not a constant, so this needs a `field_init` proto.\n\
                 \x20 n: integer = seed() + 1\n\
                 \x20 fn init()\n  end\n\
                 end\n",
            ),
            (
                "main.sau",
                "from shapes import *\n\
                 fn pad1() -> integer\n  return 1\nend\n\
                 fn pad2() -> integer\n  return 2\nend\n\
                 fn pad3() -> integer\n  return 3\nend\n\
                 class Main\n\
                 \x20 static fn main()\n\
                 \x20   println(tostring(Boxed().n))\n\
                 \x20 end\n\
                 end\n",
            ),
        ],
    );
    assert_eq!(run_capturing(compile(&dir.join("main.sau"))).trim(), "42");
}

// ── barrel modules ────────────────────────────────────────────────────────
//
// An `init.sau` publishes what it *imported* as well as what it declared, so
// a folder of files can be consumed as one module. `examples/UI Project` is
// built on it. Until `collect_exports` knew that, a class behind the barrel
// was invisible to the module extending it — reported, unhelpfully, as
// `a class extending one the compiler cannot see`.

#[test]
fn a_folder_module_re_exports_a_type_and_a_value() {
    let dir = project(
        "barrel_reexport",
        &[
            (
                "kit/shapes.sau",
                "export class Base\n\
                 \x20 fn init()\n    self.a = 1\n  end\n\
                 \x20 a: integer\n\
                 \x20 fn describe() -> string\n    return \"base\"\n  end\n\
                 end\n",
            ),
            (
                "kit/util.sau",
                "export fn tag(s: string) -> string\n\
                 \x20 return \"[\" .. s .. \"]\"\n\
                 end\n",
            ),
            // Declares nothing of its own — every name it publishes is one
            // it re-exports.
            (
                "kit/init.sau",
                "export from shapes import *\nexport from util import *\n",
            ),
            (
                "main.sau",
                "from kit import *\n\
                 class Derived extends Base\n\
                 \x20 fn init()\n    self.super()\n    self.b = 2\n  end\n\
                 \x20 b: integer\n\
                 \x20 fn describe() -> string\n\
                 \x20   return \"derived\" .. tostring(self.a + self.b)\n\
                 \x20 end\n\
                 end\n\
                 class Main\n\
                 \x20 static fn main()\n\
                 \x20   println(Derived().describe())\n\
                 \x20   println(tag(\"x\"))\n\
                 \x20 end\n\
                 end\n",
            ),
        ],
    );

    let program = compile(&dir.join("main.sau"));

    // The type half, and the property that matters about it: a re-exported
    // class is the *same* program-global index, not a second layout of the
    // same source. `Derived`'s slots extend `Base`'s real ones — §24.2's
    // worst-bug case, reached through a barrel.
    let cls = &program.entry_chunk().classes;
    let base = cls
        .iter()
        .position(|c| c.name.as_ref() == "Base")
        .expect("Base");
    let derived = cls
        .iter()
        .position(|c| c.name.as_ref() == "Derived")
        .expect("Derived");
    assert_eq!(cls[derived].parent, Some(base as u32));
    assert_eq!(cls[derived].layout.slot("a"), Some(0));
    assert_eq!(cls[derived].layout.slot("b"), Some(1));

    // And the value half, end to end.
    assert_eq!(run_capturing(program).trim(), "derived3\n[x]");
}

#[test]
fn a_re_export_passes_on_another_re_export() {
    // Re-exports nest: `outer` publishes what `inner` published, which is
    // what `inner` imported. Post-order makes this fall out — every module's
    // export map is complete before its importer is compiled — but only if
    // the re-export reads the *target's* map rather than its declarations.
    let dir = project(
        "barrel_nested",
        &[
            (
                "outer/inner/leaf.sau",
                "export fn leaf() -> string\n  return \"leaf\"\nend\n",
            ),
            ("outer/inner/init.sau", "export from leaf import *\n"),
            ("outer/init.sau", "export from inner import *\n"),
            (
                "main.sau",
                "from outer import *\n\
                 class Main\n\
                 \x20 static fn main()\n    println(leaf())\n  end\n\
                 end\n",
            ),
        ],
    );
    assert_eq!(run_capturing(compile(&dir.join("main.sau"))).trim(), "leaf");
}

#[test]
fn a_named_re_export_publishes_the_alias() {
    // `export from m import X as Y` publishes `Y`, because that is the name
    // it bound — and `X` is then *not* visible through it.
    let dir = project(
        "barrel_alias",
        &[
            (
                "kit/thing.sau",
                "export fn ping() -> string\n  return \"pong\"\nend\n",
            ),
            ("kit/init.sau", "export from thing import ping as knock\n"),
            (
                "main.sau",
                "from kit import knock\n\
                 class Main\n\
                 \x20 static fn main()\n    println(knock())\n  end\n\
                 end\n",
            ),
        ],
    );
    assert_eq!(run_capturing(compile(&dir.join("main.sau"))).trim(), "pong");
}

#[test]
fn an_import_without_export_is_not_passed_on() {
    // Only `export from` re-exports, in an `init.sau` too. `middle` imports
    // `Base` for itself, so `Base` is not in scope in `main.sau`: an error,
    // and never an invented layout.
    let dir = project(
        "barrel_only_init",
        &[
            (
                "middle/shapes.sau",
                "export class Base\n  fn init()\n    self.a = 1\n  end\n  a: integer\nend\n",
            ),
            ("middle/init.sau", "from shapes import *\n"),
            (
                "main.sau",
                "from middle import *\n\
                 class Derived extends Base\n\
                 \x20 fn init()\n    self.super()\n  end\n\
                 end\n",
            ),
        ],
    );
    match saule_vm::program::compile(&dir.join("main.sau")) {
        Err(e) => assert!(e.to_string().contains("Base"), "{e}"),
        Ok(_) => panic!("an import without `export` must not be passed on"),
    }
}

#[test]
fn an_imported_function_can_be_called_from_the_top_level() {
    // Its declaration is in another file, which has already run. Calls in
    // the module body used to be refused as reaching a later declaration.
    let dir = project(
        "top_level_imported_call",
        &[
            (
                "lib.sau",
                "export fn twice(n: integer) -> integer\n  return n * 2\nend\n",
            ),
            (
                "main.sau",
                "from lib import *\nimport lib as l\nprintln(twice(1))\nprintln(l.twice(2))\n",
            ),
        ],
    );
    assert_eq!(run_capturing(compile(&dir.join("main.sau"))).trim(), "2\n4");
}

#[test]
fn a_namespace_import_also_brings_every_name_in_bare() {
    let dir = project(
        "namespace_bare",
        &[
            (
                "kit.sau",
                "export class Box\n  size: integer\n  fn init(size: integer)\n    self.size = size\n  end\nend\n\
                 export fn twice(n: integer) -> integer\n  return n * 2\nend\n",
            ),
            (
                "main.sau",
                "import kit\n\
                 local a: Box = Box(1)\n\
                 local b: kit.Box = kit.Box(2)\n\
                 println(twice(a.size) + kit.twice(b.size))\n",
            ),
        ],
    );
    assert_eq!(run_capturing(compile(&dir.join("main.sau"))).trim(), "6");
}

#[test]
fn any_module_can_re_export() {
    // Not only a folder's `init.sau`: a plain file passes on what it names.
    let dir = project(
        "reexport_plain",
        &[
            (
                "shapes.sau",
                "export class Base\n  fn init()\n    self.a = 1\n  end\n  a: integer\nend\n",
            ),
            ("middle.sau", "export from shapes import Base\n"),
            (
                "main.sau",
                "from middle import Base\n\
                 class Main\n\
                 \x20 static fn main()\n    println(Base().a)\n  end\n\
                 end\n",
            ),
        ],
    );
    assert_eq!(run_capturing(compile(&dir.join("main.sau"))).trim(), "1");
}

#[test]
fn a_namespace_import_reaches_classes_functions_and_types() {
    let dir = project(
        "namespace_import",
        &[
            (
                "kit/shapes.sau",
                "export class Box\n\
                 \x20 size: integer\n\
                 \x20 fn init(size: integer)\n    self.size = size\n  end\n\
                 \x20 fn grown() -> Box\n    return Box(self.size + 1)\n  end\n\
                 end\n\
                 export fn twice(n: integer) -> integer\n  return n * 2\nend\n\
                 export enum Tone\n  Warm\n  Cold\nend\n",
            ),
            ("kit/init.sau", "export from shapes import *\n"),
            (
                "main.sau",
                "import kit\n\
                 import \"kit/shapes\" as raw\n\
                 local b: kit.Box = kit.Box(2)\n\
                 local g = b.grown()\n\
                 local t: kit.Tone = kit.Tone.Cold\n\
                 println(g.size)\n\
                 println(kit.twice(raw.twice(1)))\n\
                 println(t == kit.Tone.Cold)\n",
            ),
        ],
    );
    assert_eq!(
        run_capturing(compile(&dir.join("main.sau"))).trim(),
        "3\n4\ntrue"
    );
}

#[test]
fn an_imported_generic_interface_keeps_its_type_parameters() {
    // The import seed carried an interface's parents and methods but not its
    // type parameters, so the importer took `Box` for an interface declaring
    // none and refused `implements Box<integer>`.
    let dir = project(
        "imported_generic_interface",
        &[
            (
                "boxes.sau",
                "export interface Box<T>\n\
                 \x20 fn get() -> T\n\
                 end\n",
            ),
            (
                "main.sau",
                "from boxes import Box\n\
                 class IntBox implements Box<integer>\n\
                 \x20 v: integer = 5\n\
                 \x20 fn get() -> integer\n\
                 \x20   return self.v\n\
                 \x20 end\n\
                 end\n\
                 fn unbox(b: Box<integer>) -> integer\n\
                 \x20 return b.get() + 1\n\
                 end\n\
                 println(unbox(IntBox()))\n",
            ),
        ],
    );
    assert_eq!(run_capturing(compile(&dir.join("main.sau"))).trim(), "6");
}

#[test]
fn an_uncaught_throw_from_an_imported_function_is_drawn_against_its_own_file() {
    // The throw's span is an offset into `lib.sau`, and the caller draws a
    // report against the file it ran. Before the throw carried its file,
    // the report read past the end of `main.sau`: "Failed to read contents
    // for label".
    let dir = project(
        "imported_throw_source",
        &[
            (
                "lib.sau",
                "-- a comment long enough to put the throw past main.sau's end\n\
                 export fn boom() -> integer\n\
                 \x20 throw Error(\"kaboom\")\n\
                 end\n",
            ),
            ("main.sau", "from lib import boom\nprintln(boom())\n"),
        ],
    );
    saule_runtime::init();
    let err =
        saule_vm::run_program(compile(&dir.join("main.sau"))).expect_err("the throw is not caught");
    // What a renderer does: read the label's span out of the error's own
    // source, which a caller's `with_source_code` does not override.
    use miette::Diagnostic;
    let source = err.source_code().expect("the throw carries lib.sau");
    let label = err.labels().and_then(|mut l| l.next()).expect("a label");
    let span = source
        .read_span(label.inner(), 0, 0)
        .expect("the label is inside the file it points into");
    // Named as the loader labels a module, from its canonical path, which
    // is not the path the test wrote on every platform.
    let lib = dir.join("lib.sau").canonicalize().unwrap();
    assert_eq!(
        span.name(),
        Some(saule_runtime::project::pretty_path(&lib).as_str())
    );
    assert_eq!(
        std::str::from_utf8(span.data()).unwrap(),
        "throw Error(\"kaboom\")"
    );
}

#[test]
fn an_uncaught_throw_in_the_entry_file_names_it_as_the_caller_does() {
    // The other half: a throw in the file that was run carries nothing of
    // its own, so the report keeps the name the caller gave it.
    let dir = project(
        "entry_throw_source",
        &[("main.sau", "throw Error(\"top\")\n")],
    );
    saule_runtime::init();
    let err =
        saule_vm::run_program(compile(&dir.join("main.sau"))).expect_err("the throw is not caught");
    assert!(
        miette::Diagnostic::source_code(&err).is_none(),
        "an entry-file throw is drawn against the caller's source"
    );
}

#[test]
fn a_callbacks_failure_in_another_module_keeps_its_message() {
    // A failure is anchored in the module that raised it, and that wrapper's
    // one-line text is only the module's name. A native turning a callback's
    // failure into its own message has to use the failure's message instead.
    let dir = project(
        "callback_failure_message",
        &[
            (
                "lib.sau",
                "export fn cmp(a: integer, b: integer) -> boolean\n\
                 \x20 local x: integer? = nil\n\
                 \x20 return x! < b\n\
                 end\n",
            ),
            (
                "main.sau",
                "from lib import cmp\n\
                 try\n\
                 \x20 Table.sort({2, 1}, cmp)\n\
                 catch e: RuntimeError\n\
                 \x20 println(e.message)\n\
                 end\n\
                 local co: Coroutine<integer> = Coroutine.create(fn(c)\n\
                 \x20 Table.sort({2, 1}, cmp)\n\
                 end)\n\
                 co.resume()\n\
                 println(co.error() ?? \"none\")\n",
            ),
        ],
    );
    let out = run_capturing(compile(&dir.join("main.sau")));
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 2, "{out}");
    for line in lines {
        assert!(line.contains("force-unwrapped a `nil` value"), "{out}");
        assert!(!line.contains("runtime error in"), "{out}");
    }
}

#[test]
fn self_super_calls_a_method_of_a_parent_from_another_module() {
    // The parent's method is compiled into the module that declares it, so
    // the call has to name that module's proto, not the importer's.
    let dir = project(
        "super_method_across_modules",
        &[
            (
                "animals.sau",
                "export class Animal\n\
                 \x20 fn sound() -> string\n\
                 \x20   return \"...\"\n\
                 \x20 end\n\
                 end\n\
                 export class Dog extends Animal\n\
                 \x20 fn sound() -> string\n\
                 \x20   return \"woof \" .. self.super.sound()\n\
                 \x20 end\n\
                 end\n",
            ),
            (
                "main.sau",
                "from animals import Animal, Dog\n\
                 class Puppy extends Dog\n\
                 \x20 fn sound() -> string\n\
                 \x20   return \"yip \" .. self.super.sound()\n\
                 \x20 end\n\
                 end\n\
                 class Cat extends Animal\n\
                 \x20 fn sound() -> string\n\
                 \x20   return \"meow \" .. self.super.sound()\n\
                 \x20 end\n\
                 end\n\
                 println(Puppy().sound())\n\
                 println(Cat().sound())\n",
            ),
        ],
    );
    assert_eq!(
        run_capturing(compile(&dir.join("main.sau"))).trim(),
        "yip woof ...\nmeow ..."
    );
}

#[test]
fn a_named_import_wins_over_a_wildcard_or_namespace_written_first() {
    // `import shine` then `from wm import Node` in saule-wm: the name the
    // file asks for by name is the one it means, whichever import comes
    // first, and the other module's stays reachable qualified (#178).
    let wide = "export class Node\n  size: integer = 1\nend\n";
    let own = "export class Node\n  client: string = \"terminal\"\nend\n";
    for (name, first) in [
        ("named_after_wildcard", "from wide import *"),
        ("named_after_namespace", "import wide"),
    ] {
        let main = format!(
            "{first}\nfrom own import Node\n\
             class Main\n\
             \x20 static fn main()\n\
             \x20   println(Node().client)\n\
             \x20 end\n\
             end\n"
        );
        let dir = project(
            name,
            &[("wide.sau", wide), ("own.sau", own), ("main.sau", &main)],
        );
        assert_eq!(
            run_capturing(compile(&dir.join("main.sau"))).trim(),
            "terminal",
            "{first}"
        );
    }
    let dir = project(
        "namespace_still_qualified",
        &[
            ("wide.sau", wide),
            ("own.sau", own),
            (
                "main.sau",
                "import wide\nfrom own import Node\nprintln(wide.Node().size)\n",
            ),
        ],
    );
    assert_eq!(run_capturing(compile(&dir.join("main.sau"))).trim(), "1");
}
