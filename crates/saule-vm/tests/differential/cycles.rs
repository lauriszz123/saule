//! The cycle collector on the shapes it used to leak (#89): a closure that
//! captured the object holding it, a cycle through an enum payload, and a
//! closure kept in one of its own captured variables. Each is made three
//! times in a loop and left behind, then counted by `gc::collect`; and each
//! is kept alive somewhere through a collection, then used, to show live
//! ones are left alone.

use crate::harness::*;

/// Run `src` and return what one collection afterwards cleared.
fn cleared_after(src: &str) -> usize {
    let module = front_end(src);
    let chunk = saule_vm::compile(&module, "cycles.sau", src).expect("compiles");
    // Anything an earlier test left on this thread's registry.
    saule_runtime::gc::collect();
    saule_vm::run_chunk(std::rc::Rc::new(chunk)).expect("runs");
    saule_runtime::gc::collect()
}

const BUTTON: &str =
    "class Button\n  onClick: (fn() -> string)? = nil\n  label: string = \"ok\"\nend\n";
const LINK: &str = "class Node\n  next: Link? = nil\n  label: string = \"ok\"\nend\nenum Link\n  To(node: Node)\nend\n";

/// Each button and the cell its closure captured it in are cleared; the
/// closure goes with them.
#[test]
fn a_closure_that_captured_its_owner_is_collected() {
    let src = format!(
        "{BUTTON}local i: integer = 0\nwhile i < 3 do\n  local b = Button()\n  b.onClick = fn() -> string\n    return b.label\n  end\n  i = i + 1\nend\n0"
    );
    assert_eq!(cleared_after(&src), 6);
}

/// Each node is cleared; the variant cannot be, and goes with it.
#[test]
fn a_cycle_through_an_enum_payload_is_collected() {
    let src = format!(
        "{LINK}local i: integer = 0\nwhile i < 3 do\n  local n = Node()\n  n.next = Link.To(n)\n  i = i + 1\nend\n0"
    );
    assert_eq!(cleared_after(&src), 3);
}

/// The cell holding the function is cleared.
#[test]
fn a_closure_kept_in_its_own_captured_variable_is_collected() {
    let src = "local i: integer = 0\nwhile i < 3 do\n  local f: (fn(integer) -> integer)? = nil\n  f = fn(n: integer) -> integer\n    if n == 0 then return 0 end\n    return f!(n - 1)\n  end\n  i = i + 1\nend\n0";
    assert_eq!(cleared_after(src), 3);
}

/// One of each shape is kept in a local while 20 000 more are made and
/// dropped, more than enough stores for the collector to run on its own,
/// and more than once. All three still work afterwards.
#[test]
fn live_cycles_of_each_shape_survive_collection() {
    let src = format!(
        "{BUTTON}{LINK}\
local keep = Button()\n\
keep.onClick = fn() -> string\n  return keep.label .. \"!\"\nend\n\
local node = Node()\n\
node.next = Link.To(node)\n\
local count: (fn(integer) -> integer)? = nil\n\
count = fn(n: integer) -> integer\n  if n == 0 then return 0 end\n  return 1 + count!(n - 1)\nend\n\
local i: integer = 0\n\
while i < 20000 do\n\
\x20 local b = Button()\n  b.onClick = fn() -> string\n    return b.label\n  end\n\
\x20 local n = Node()\n  n.next = Link.To(n)\n\
\x20 i = i + 1\n\
end\n\
local through = match node.next!\n  case Link.To(m) then m.label\nend\n\
keep.onClick!() .. through .. count!(3)"
    );
    let module = front_end(&src);
    let got = vm(&module, &src).expect("compiles");
    assert_eq!(format!("{got:?}"), "Value(\"string:ok!ok3\")", "{src}");
}
