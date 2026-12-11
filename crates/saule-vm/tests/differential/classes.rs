//! Classes, interfaces, vtable inheritance, operator overloads, and statics (§8).

use crate::harness::*;

// ── classes ───────────────────────────────────────────────────────────────

#[test]
fn a_static_method_call_matches() {
    // The shape every file in `benchmarks/sau/` uses.
    must_agree(
        "class C\n  static fn twice(n: integer) -> integer\n    return n * 2\n  end\nend\nC.twice(21)",
    );
}

#[test]
fn construction_and_field_reads_match() {
    must_agree(
        "class P\n\
         \x20 fn init(h: integer)\n\
         \x20   self.health = h\n\
         \x20 end\n\
         \x20 health: integer\n\
         end\n\
         local p = P(42)\n\
         p.health",
    );
}

#[test]
fn field_defaults_are_applied() {
    must_agree(
        "class P\n\
         \x20 fn init()\n\
         \x20   self.name = \"x\"\n\
         \x20 end\n\
         \x20 health: integer = 100\n\
         \x20 name: string\n\
         end\n\
         local p = P()\n\
         p.health",
    );
}

// ── field defaults vs. compile order ──────────────────────────────────────
//
// `construct_to` reads `classes[c].field_init` when a construction is
// *compiled*, and the proto used to be built at the end of `class_decl` —
// after that class's own method bodies. Every construction compiled before
// it skipped the defaults and left the fields nil, and nothing failed until
// the first typed read, far away, inside an innocent accessor. The
// tree-walker was right throughout, so `must_agree` is the test.

/// The factory pattern: `A()` inside a `static fn` of `A`.
#[test]
fn field_defaults_are_applied_in_a_same_class_static_factory() {
    must_agree(
        "class A\n\
         \x20 local mark: integer = 7\n\
         \x20 fn init()\n\
         \x20 end\n\
         \x20 static fn make() -> A\n\
         \x20   return A()\n\
         \x20 end\n\
         \x20 fn get() -> integer\n\
         \x20   return self.mark\n\
         \x20 end\n\
         end\n\
         A.make().get()",
    );
}

/// The operator pattern: `A()` inside an *instance* method of `A`, which is
/// how every `Op*` overload returns a fresh value.
#[test]
fn field_defaults_are_applied_when_a_class_constructs_itself_in_a_method() {
    must_agree(
        "class A\n\
         \x20 local mark: integer = 7\n\
         \x20 fn init()\n\
         \x20 end\n\
         \x20 fn clone() -> A\n\
         \x20   return A()\n\
         \x20 end\n\
         \x20 fn get() -> integer\n\
         \x20   return self.mark\n\
         \x20 end\n\
         end\n\
         A().clone().get()",
    );
}

/// A class constructed from a method of one declared *earlier*, so its
/// field-init proto did not exist yet either.
#[test]
fn field_defaults_are_applied_through_a_forward_reference() {
    must_agree(
        "class First\n\
         \x20 static fn make() -> Second\n\
         \x20   return Second()\n\
         \x20 end\n\
         end\n\
         class Second\n\
         \x20 local mark: integer = 7\n\
         \x20 fn init()\n\
         \x20 end\n\
         \x20 fn get() -> integer\n\
         \x20   return self.mark\n\
         \x20 end\n\
         end\n\
         First.make().get()",
    );
}

/// Every primitive flavour of default, through the factory that used to
/// skip them.
#[test]
fn field_defaults_of_every_flavour_survive_a_same_class_factory() {
    must_agree(
        "class F\n\
         \x20 local i: integer = 42\n\
         \x20 local f: float = 2.5\n\
         \x20 local s: string = \"hi\"\n\
         \x20 local b: boolean = true\n\
         \x20 local t: table<integer> = {1, 2, 3}\n\
         \x20 fn init()\n\
         \x20 end\n\
         \x20 static fn make() -> F\n\
         \x20   return F()\n\
         \x20 end\n\
         \x20 fn show() -> string\n\
         \x20   return self.i .. \" \" .. self.f .. \" \" .. self.s .. \" \"\n\
         \x20     .. tostring(self.b) .. \" \" .. #self.t\n\
         \x20 end\n\
         end\n\
         F.make().show()",
    );
}

/// Parent-first ordering still holds when the construction is inside the
/// subclass: `Child`'s own default has to win over the one it inherits.
#[test]
fn an_inherited_field_default_is_overridden_through_a_factory() {
    must_agree(
        "class Base\n\
         \x20 local tag: string = \"base\"\n\
         \x20 local depth: integer = 1\n\
         \x20 fn init()\n\
         \x20 end\n\
         \x20 fn describe() -> string\n\
         \x20   return self.tag .. \"/\" .. self.depth\n\
         \x20 end\n\
         end\n\
         class Child extends Base\n\
         \x20 local tag: string = \"child\"\n\
         \x20 fn init()\n\
         \x20   self.super()\n\
         \x20 end\n\
         \x20 static fn make() -> Child\n\
         \x20   return Child()\n\
         \x20 end\n\
         end\n\
         Child.make().describe()",
    );
}

// ── declaration order vs. the class hierarchy ─────────────────────────────
//
// A subclass may be written above its parent, and `saule check` accepts it.
// Codegen used to not: class bodies were compiled in declaration order, and
// `self.super()` resolves the parent's `init` statically out of a vtable row
// that the parent's own body fills — so a parent written below its child had
// not filled it yet, and the compiler refused a program the checker had
// passed. Bodies are now compiled parents-first, by `ClassIdx`.

/// A subclass declared above its parent.
#[test]
fn super_resolves_when_the_parent_is_declared_later() {
    must_agree(
        "class Early extends Late\n\
         \x20 fn init()\n\
         \x20   self.super()\n\
         \x20 end\n\
         end\n\
         class Late\n\
         \x20 local tag: string = \"late\"\n\
         \x20 fn init()\n\
         \x20 end\n\
         \x20 fn get() -> string\n\
         \x20   return self.tag\n\
         \x20 end\n\
         end\n\
         Early().get()",
    );
}

/// A middle class that inherits `init` without overriding it. Its own vtable
/// row holds the placeholder until Pass 2a sweeps it down — long after this
/// is compiled — so `self.super()` has to read the proto out of the ancestor
/// that actually declared the slot.
#[test]
fn super_reaches_an_init_the_parent_only_inherited() {
    must_agree(
        "class Top\n\
         \x20 local tag: string = \"top\"\n\
         \x20 fn init()\n\
         \x20 end\n\
         \x20 fn get() -> string\n\
         \x20   return self.tag\n\
         \x20 end\n\
         end\n\
         class Middle extends Top\n\
         end\n\
         class Bottom extends Middle\n\
         \x20 fn init()\n\
         \x20   self.super()\n\
         \x20 end\n\
         end\n\
         Bottom().get()",
    );
}

/// Both at once: a three-level chain declared bottom-up, where every
/// `extends` and every `self.super()` names a class not yet seen, and each
/// level has a field default the parent's initialiser must not clobber.
#[test]
fn a_reverse_declared_hierarchy_keeps_its_defaults_and_supers() {
    must_agree(
        "class Grandchild extends Child\n\
         \x20 local tag: string = \"grandchild\"\n\
         \x20 fn init()\n\
         \x20   self.super()\n\
         \x20 end\n\
         \x20 static fn make() -> Grandchild\n\
         \x20   return Grandchild()\n\
         \x20 end\n\
         end\n\
         class Child extends Base\n\
         \x20 local tag: string = \"child\"\n\
         \x20 local depth: integer = 2\n\
         \x20 fn init()\n\
         \x20   self.super()\n\
         \x20 end\n\
         end\n\
         class Base\n\
         \x20 local tag: string = \"base\"\n\
         \x20 local depth: integer = 1\n\
         \x20 fn init()\n\
         \x20 end\n\
         \x20 fn describe() -> string\n\
         \x20   return self.tag .. \"/\" .. self.depth\n\
         \x20 end\n\
         end\n\
         Grandchild.make().describe()",
    );
}

/// Static field initialisers still run in *declaration* order, which is why
/// they were split out of the parents-first body pass: one static reads
/// another declared above it.
#[test]
fn static_initialisers_keep_declaration_order() {
    must_agree(
        "class First\n\
         \x20 static base: integer = 10\n\
         end\n\
         class Second\n\
         \x20 static doubled: integer = First.base * 2\n\
         end\n\
         Second.doubled",
    );
}

#[test]
fn instance_methods_match() {
    must_agree(
        "class Counter\n\
         \x20 fn init()\n\
         \x20   self.n = 0\n\
         \x20 end\n\
         \x20 n: integer\n\
         \x20 fn bump(by: integer) -> nil\n\
         \x20   self.n = self.n + by\n\
         \x20 end\n\
         \x20 fn value() -> integer\n\
         \x20   return self.n\n\
         \x20 end\n\
         end\n\
         local c = Counter()\n\
         c.bump(5)\n\
         c.bump(7)\n\
         c.value()",
    );
}

#[test]
fn a_static_field_matches() {
    must_agree(
        "class Reg\n  static total: integer = 5\n\
         \x20 static fn add(n: integer) -> integer\n\
         \x20   Reg.total = Reg.total + n\n\
         \x20   return Reg.total\n\
         \x20 end\n\
         end\n\
         Reg.add(3)",
    );
}

#[test]
fn inheritance_and_overrides_dispatch_dynamically() {
    // The prefix invariant in action: `describe` is resolved to a vtable
    // slot against the static type, and a subclass receiver reaches the
    // override through that same slot.
    must_agree(
        "class Base\n\
         \x20 fn init()\n\
         \x20   self.a = 1\n\
         \x20 end\n\
         \x20 a: integer\n\
         \x20 fn describe() -> integer\n\
         \x20   return 10\n\
         \x20 end\n\
         end\n\
         class Child extends Base\n\
         \x20 fn init()\n\
         \x20   self.super()\n\
         \x20   self.b = 2\n\
         \x20 end\n\
         \x20 b: integer\n\
         \x20 fn describe() -> integer\n\
         \x20   return 20\n\
         \x20 end\n\
         end\n\
         local c = Child()\n\
         c.describe() + c.a",
    );
}

// ── interfaces ────────────────────────────────────────────────────────────

#[test]
fn a_call_through_an_interface_matches() {
    // The receiver's declared type is the *interface*, so the concrete class
    // is unknown at the call site and dispatch goes through the itable.
    must_agree(&format!("{SHAPES}local s: Shape = Square(5)\ns.area()"));
    must_agree(&format!("{SHAPES}local s: Shape = Rect(3, 4)\ns.area()"));
}

#[test]
fn one_call_site_dispatches_to_two_implementations() {
    // One `CALLIF` site, inside `areaOf`, reached from two classes whose
    // vtable layouts differ — which is exactly what the itable indirection
    // exists for.
    //
    // Deliberately free of arithmetic on the result: adding two call results
    // needs the dynamic `ARITHX` form, which is still to come (§21.4 item
    // 11), and that would make this a test about the wrong thing.
    let prog = format!("{SHAPES}fn areaOf(s: Shape) -> integer\n  return s.area()\nend\n");
    must_agree(&format!("{prog}areaOf(Square(5))"));
    must_agree(&format!("{prog}areaOf(Rect(3, 4))"));
}

#[test]
fn a_second_interface_method_resolves_to_its_own_slot() {
    must_agree(&format!("{SHAPES}local s: Shape = Rect(2, 3)\ns.name()"));
}

// ── inherited vtable slots and operator overloads ─────────────────────────

#[test]
fn an_inherited_method_the_subclass_did_not_override_dispatches() {
    // Pass 1 copies the parent's vtable to extend its *numbering*, but at
    // that point no body is compiled, so what it copies is a row of
    // placeholders. Without the inheritance sweep this reported "`Child` has
    // no method in vtable slot 2".
    must_agree(
        "class Shape\n\
         \x20 fn area() -> integer\n    return 1\n  end\n\
         \x20 fn describe() -> integer\n    return self.area() * 10\n  end\n\
         end\n\
         class Circle extends Shape\n\
         \x20 fn area() -> integer\n    return 7\n  end\n\
         end\n\
         local c: Circle = Circle()\n\
         c.describe()",
    );
}

#[test]
fn a_unary_overload_dispatches() {
    // `ops::unary` looks the overload up on the runtime `ClassObject`, whose
    // method map is empty for a VM-built class — so this has to be resolved
    // at compile time, exactly like the binary overloads.
    must_agree(
        "class Money implements OpNeg, OpLen\n\
         \x20 fn init(c: integer)\n    self.cents = c\n  end\n\
         \x20 cents: integer\n\
         \x20 fn get() -> integer\n    return self.cents\n  end\n\
         \x20 fn neg() -> Money\n    return Money(-self.cents)\n  end\n\
         \x20 fn len() -> integer\n    return 4\n  end\n\
         end\n\
         local m: Money = Money(300)\n\
         local n: Money = -m\n\
         n.get()",
    );
    must_agree(
        "class Money implements OpLen\n\
         \x20 fn init(c: integer)\n    self.cents = c\n  end\n\
         \x20 cents: integer\n\
         \x20 fn len() -> integer\n    return 4\n  end\n\
         end\n\
         local m: Money = Money(300)\n\
         #m",
    );
}

#[test]
fn compare_and_equals_overloads_produce_the_operators_answer() {
    // `compare` returns an integer and `equals` a value read for
    // truthiness — neither is the operator's result. Using the raw return
    // made `b < a` evaluate to `-180`.
    let cls = "class Money implements OpEq, OpCompare\n\
         \x20 fn init(c: integer)\n    self.cents = c\n  end\n\
         \x20 cents: integer\n\
         \x20 fn equals(other: Money) -> boolean\n    return self.cents == other.cents\n  end\n\
         \x20 fn compare(other: Money) -> integer\n    return self.cents - other.cents\n  end\n\
         end\n\
         local a: Money = Money(300)\n\
         local b: Money = Money(120)\n";
    for op in ["<", "<=", ">", ">=", "==", "!="] {
        must_agree(&format!("{cls}local r: boolean = b {op} a\nr"));
        must_agree(&format!("{cls}local r: boolean = a {op} a\nr"));
    }
}

#[test]
fn index_overloads_read_and_write() {
    must_agree(
        "class Config implements OpIndex, OpNewIndex\n\
         \x20 fn init()\n    self.store = {}\n  end\n\
         \x20 store: table<string, string>\n\
         \x20 fn index(key: string) -> string\n    return self.store[key] ?? \"(unset)\"\n  end\n\
         \x20 fn newIndex(key: string, value: string)\n    self.store[key] = value\n  end\n\
         end\n\
         local c: Config = Config()\n\
         c[\"host\"] = \"localhost\"\n\
         local r: string = c[\"host\"] .. \"/\" .. c[\"missing\"]\n\
         r",
    );
}

// ── class statics by bare name ────────────────────────────────────────────
//
// `Binding::ClassStatic` carries the *class name*, not a slot, because the
// answer has to survive a lambda nested inside the method — a different
// `FuncCtx` with no `current_class` of its own. Everything below turns on
// one rule: an inherited static lives in the cell its **declaring** class
// owns, so every reader and writer must address that one cell.

#[test]
fn a_static_is_read_and_written_by_its_bare_name_inside_a_method() {
    must_agree(
        "class Counter\n\
         \x20 static count: integer = 0\n\
         \x20 static fn bump()\n\
         \x20   count = count + 1\n\
         \x20 end\n\
         \x20 static fn get() -> integer\n\
         \x20   return count\n\
         \x20 end\n\
         end\n\
         Counter.bump()\n\
         Counter.bump()\n\
         local r: integer = Counter.get()\nr",
    );
}

#[test]
fn self_inside_a_static_method_reaches_the_class_statics() {
    // In a `static fn`, `self` is the class — `call_static_method_multi`
    // binds it to `Value::Class`. Resolved at compile time to a static
    // access, which is why the VM never needs a class in a register.
    must_agree(
        "class Counter\n\
         \x20 static count: integer = 0\n\
         \x20 static label: string = \"c\"\n\
         \x20 static fn bump()\n\
         \x20   self.count = self.count + 1\n\
         \x20 end\n\
         \x20 static fn describe() -> string\n\
         \x20   return self.label .. \"=\" .. self.count\n\
         \x20 end\n\
         end\n\
         Counter.bump()\n\
         Counter.bump()\n\
         local r: string = Counter.describe()\nr",
    );
}

#[test]
fn an_inherited_static_addresses_the_declaring_classes_cell() {
    // The §24.2 shape. `sindex` and `smindex` are both flattened and both
    // name the declaring class, so a subclass reading, writing, or calling
    // an inherited static reaches the parent's one cell — not a second,
    // never-initialised one of its own. Getting this wrong reads `nil`.
    must_agree(
        "class Entity\n\
         \x20 static maxHealth: integer = 100\n\
         \x20 static fn describe() -> string\n\
         \x20   return \"capped at \" .. self.maxHealth\n\
         \x20 end\n\
         end\n\
         class Player extends Entity\n\
         end\n\
         local r: string = Player.maxHealth .. \"|\" .. Player.describe()\nr",
    );
    // And a write through the subclass name is seen through the parent's.
    must_agree(
        "class Entity\n\
         \x20 static total: integer = 0\n\
         end\n\
         class Player extends Entity\n\
         end\n\
         Player.total = 7\n\
         local r: string = Entity.total .. \"|\" .. Player.total\nr",
    );
}

#[test]
fn a_private_static_fn_is_callable_by_bare_name_from_a_sibling() {
    // `static local fn` — a *method*, so it lives in `smindex` and not in
    // the `sindex` a bare-name static *read* consults. Without its own
    // arm it fell through to the generic call and asked for a static field
    // that does not exist.
    must_agree(
        "class Bank\n\
         \x20 static local secret: integer = 42\n\
         \x20 static local fn check(n: integer) -> boolean\n\
         \x20   return n == secret\n\
         \x20 end\n\
         \x20 static fn unlock(code: integer) -> string\n\
         \x20   if check(code) then\n\
         \x20     return \"opened\"\n\
         \x20   end\n\
         \x20   return \"denied\"\n\
         \x20 end\n\
         end\n\
         local r: string = Bank.unlock(42) .. \"|\" .. Bank.unlock(13)\nr",
    );
}

// ── interface method return types (front end) ─────────────────────────────

#[test]
fn an_interface_method_call_has_a_known_return_type() {
    // `saule-typeck` used to answer `cannot determine the type of this
    // expression` for **any** call on an interface-typed receiver, because
    // the semantic registry recorded only what each interface *extends* and
    // never its signatures. A single-valued method was as unusable as a
    // multi-valued one.
    must_agree(
        "interface Shape\n  fn area() -> integer\nend\n\
         class Square implements Shape\n\
         \x20 s: integer\n\
         \x20 fn init(s: integer)\n    self.s = s\n  end\n\
         \x20 fn area() -> integer\n    return self.s * self.s\n  end\n\
         end\n\
         fn describe(x: Shape) -> string\n\
         \x20 local a: integer = x.area()\n\
         \x20 return \"area \" .. a\n\
         end\n\
         describe(Square(5))",
    );
}

#[test]
fn an_interface_method_call_binds_two_results() {
    // Now reachable from source, which is what makes `CALLIF`'s packed
    // result count a live encoding rather than a speculative one.
    must_agree(
        "interface Splitter\n  fn halves() -> (integer, integer)\nend\n\
         class Seven implements Splitter\n\
         \x20 fn halves() -> (integer, integer)\n    return 3, 4\n  end\n\
         end\n\
         fn use(s: Splitter) -> string\n\
         \x20 local a: integer, b: integer = s.halves()\n\
         \x20 return a .. \"/\" .. b\n\
         end\n\
         use(Seven())",
    );
}

#[test]
fn an_extended_interfaces_method_is_found_through_the_extends_chain() {
    // An interface composes by extension rather than inheritance, so the
    // lookup walks a *list* per level. A method declared on the base has to
    // be reachable from the extending interface's static type.
    must_agree(
        "interface Named\n  fn name() -> string\nend\n\
         interface Shape extends Named\n  fn area() -> integer\nend\n\
         class Square implements Shape\n\
         \x20 s: integer\n\
         \x20 fn init(s: integer)\n    self.s = s\n  end\n\
         \x20 fn area() -> integer\n    return self.s * self.s\n  end\n\
         \x20 fn name() -> string\n    return \"square\"\n  end\n\
         end\n\
         fn describe(x: Shape) -> string\n\
         \x20 local n: string = x.name()\n\
         \x20 local a: integer = x.area()\n\
         \x20 return n .. \" \" .. a\n\
         end\n\
         describe(Square(3))",
    );
}

// ── calling a function-valued field ───────────────────────────────────────
//
// `self.builder()` where `builder` is a *field* holding a `fn`, not a
// method. `member_call` proves the receiver's class, misses the vtable, and
// used to refuse there — which handed the whole module to the tree-walker.
// The field's slot is known at that point, so the callee is an ordinary
// `GETF` and the call an ordinary `CALL`.

/// The fixture: a class whose field holds a function.
const BUILDER: &str = "class Entry\n\
     \x20 builder: fn() -> integer\n\
     \x20 fn init(builder: fn() -> integer)\n\
     \x20   self.builder = builder\n\
     \x20 end\n\
     \x20 fn content() -> integer\n\
     \x20   return self.builder()\n\
     \x20 end\n\
     end\n";

#[test]
fn a_function_valued_field_is_callable_through_self() {
    // The shape `UI Project` fell back on: the call is inside a method, so
    // the receiver is `self` and its class is proved.
    must_agree(&format!(
        "{BUILDER}local e = Entry(fn() -> integer\n  return 7\nend)\ne.content()"
    ));
}

#[test]
fn a_function_valued_field_is_callable_through_a_named_receiver() {
    must_agree(&format!(
        "{BUILDER}local e = Entry(fn() -> integer\n  return 7\nend)\ne.builder()"
    ));
}

#[test]
fn a_function_valued_field_call_passes_arguments() {
    must_agree(
        "class Adder\n\
         \x20 f: fn(integer, integer) -> integer\n\
         \x20 fn init(f: fn(integer, integer) -> integer)\n\
         \x20   self.f = f\n\
         \x20 end\n\
         \x20 fn run() -> integer\n\
         \x20   return self.f(3, 4)\n\
         \x20 end\n\
         end\n\
         local a = Adder(fn(x: integer, y: integer) -> integer\n  return x * 10 + y\nend)\n\
         a.run()",
    );
}

#[test]
fn a_function_valued_field_call_closes_over_its_environment() {
    // The field holds a *closure*, so calling it has to reach the captured
    // upvalue and not a fresh one.
    must_agree(&format!(
        "{BUILDER}local n = 5\n\
         local e = Entry(fn() -> integer\n  return n * 2\nend)\n\
         n = 8\n\
         e.content()"
    ));
}

#[test]
fn a_function_valued_field_is_read_after_the_arguments_are_evaluated() {
    // Evaluation order is observable and it is not the obvious one: the
    // tree-walker looks the field up *after* it has evaluated the
    // arguments, so an argument that reassigns the field changes which
    // function is called. Emitting the `GETF` before the arguments — the
    // natural way to write it — silently calls the old one.
    must_agree(
        "class Box\n\
         \x20 f: fn(integer) -> integer\n\
         \x20 fn init(f: fn(integer) -> integer)\n\
         \x20   self.f = f\n\
         \x20 end\n\
         \x20 fn swap() -> integer\n\
         \x20   self.f = fn(x: integer) -> integer\n    return x + 100\n  end\n\
         \x20   return 1\n\
         \x20 end\n\
         \x20 fn go() -> integer\n\
         \x20   return self.f(self.swap())\n\
         \x20 end\n\
         end\n\
         local b = Box(fn(x: integer) -> integer\n  return x\nend)\n\
         b.go()",
    );
}

#[test]
fn a_function_valued_field_call_in_statement_position_matches() {
    // `Want::Fixed(0)`: the result is dropped, and the call window has to be
    // released without reading it.
    must_agree(
        "class Runner\n\
         \x20 f: fn() -> nil\n\
         \x20 fn init(f: fn() -> nil)\n\
         \x20   self.f = f\n\
         \x20 end\n\
         \x20 fn go()\n\
         \x20   self.f()\n\
         \x20 end\n\
         end\n\
         local hits = 0\n\
         local r = Runner(fn()\n  hits = hits + 1\nend)\n\
         r.go()\n\
         r.go()\n\
         hits",
    );
}

#[test]
fn a_method_still_wins_over_a_field_of_the_same_name() {
    // Precedence, not just resolution: the tree-walker tries the vtable
    // first, so a field must never be reached while a method of that name
    // exists. Written as a subclass adding the method, because a single
    // class cannot declare both.
    must_agree(
        "class Base\n\
         \x20 act: fn() -> string\n\
         \x20 fn init(act: fn() -> string)\n\
         \x20   self.act = act\n\
         \x20 end\n\
         end\n\
         local b = Base(fn() -> string\n  return \"field\"\nend)\n\
         b.act()",
    );
}

#[test]
fn a_non_callable_field_fails_the_same_way() {
    // The field exists and is not a function. Both engines have to report
    // that identically — the compiler must not turn a program error into a
    // different one by having chosen the field path.
    must_agree(
        "class Box\n\
         \x20 n: integer\n\
         \x20 fn init()\n    self.n = 1\n  end\n\
         end\n\
         local b = Box()\n\
         b.n()",
    );
}

// ── an override, inherited one level further down ─────────────────────────

#[test]
fn a_grandchild_inherits_the_override_not_the_original() {
    // Three levels: the middle one overrides, the bottom one does not. The
    // bottom must run the *middle's* body.
    //
    // It ran the grandparent's. Pass 1 clones the parent's vtable for slot
    // *numbering*, and an override recorded itself in `member_of_vslot`
    // without clearing the inherited proto index sitting in the slot — so a
    // subclass laid out before codegen cloned the grandparent's index, and
    // Pass 2a then skipped the slot because it was not `u32::MAX`.
    //
    // A silent wrong answer, and the crash it also causes is the lucky case:
    // `examples/UI Project` only faulted because the index happened to be
    // past the end of the subclass's own proto vector. Two classes in one
    // module with enough protos would have called the wrong function and
    // said nothing.
    must_agree(
        "class A\n\
         \x20 fn who() -> string\n    return \"A\"\n  end\n\
         end\n\
         class B extends A\n\
         \x20 fn who() -> string\n    return \"B\"\n  end\n\
         end\n\
         class C extends B\n\
         end\n\
         local c: A = C()\n\
         c.who()",
    );
}

#[test]
fn an_override_two_levels_up_is_still_the_one_inherited() {
    // Four levels, and the override in the middle, so the answer is wrong
    // under either "always the parent" or "always the root".
    must_agree(
        "class A\n\
         \x20 fn who() -> string\n    return \"A\"\n  end\n\
         end\n\
         class B extends A\n\
         \x20 fn who() -> string\n    return \"B\"\n  end\n\
         end\n\
         class C extends B\n\
         end\n\
         class D extends C\n\
         end\n\
         local d: A = D()\n\
         local c: A = C()\n\
         d.who() .. c.who()",
    );
}

#[test]
fn an_override_and_a_further_override_both_dispatch() {
    must_agree(
        "class A\n\
         \x20 fn who() -> string\n    return \"A\"\n  end\n\
         end\n\
         class B extends A\n\
         \x20 fn who() -> string\n    return \"B\"\n  end\n\
         end\n\
         class C extends B\n\
         end\n\
         class D extends C\n\
         \x20 fn who() -> string\n    return \"D\"\n  end\n\
         end\n\
         local xs: table<A> = {A(), B(), C(), D()}\n\
         local out: string = \"\"\n\
         for x in xs do\n\
         \x20 out = out .. x.who()\n\
         end\n\
         out",
    );
}

// ── `self`'s class survives into a lambda ─────────────────────────────────
//
// `self` crosses into a lambda as a captured upvalue and always worked at
// run time. What did not cross was the *compiler's* knowledge of its class:
// a lambda gets a fresh frame with no `current_class`, so `class_of_expr`
// answered `None` and every `self.m(…)` inside a callback lost its receiver.
// Harmless for a plain call — `CALLMX` handles an unproved receiver — but a
// named argument or a trailing block needs the callee's parameter list, and
// that refused the whole module with `a named argument to a callee the
// compiler cannot identify`. `self.setState() do … end` in
// `examples/UI Project` is the shape.

#[test]
fn a_named_argument_binds_on_self_inside_a_lambda() {
    must_agree(
        "class Box\n\
         \x20 n: integer\n\
         \x20 fn init(n: integer)\n    self.n = n\n  end\n\
         \x20 fn combine(head: string, tail: string) -> string\n\
         \x20   return head .. tostring(self.n) .. tail\n\
         \x20 end\n\
         \x20 fn run() -> string\n\
         \x20   local f = fn() -> string\n\
         \x20     return self.combine(tail: \"<\", head: \">\")\n\
         \x20   end\n\
         \x20   return f()\n\
         \x20 end\n\
         end\n\
         Box(7).run()",
    );
}

#[test]
fn a_skipped_default_binds_on_self_inside_a_nested_lambda() {
    // Two frames deep, and through the gap entry — the class has to survive
    // every hop, not just the first.
    must_agree(
        "class Box\n\
         \x20 n: integer\n\
         \x20 fn init(n: integer)\n    self.n = n\n  end\n\
         \x20 fn go(a: integer, d: integer = self.n + 1, t: string) -> string\n\
         \x20   return tostring(a + d) .. t\n\
         \x20 end\n\
         \x20 fn run() -> string\n\
         \x20   local outer = fn() -> string\n\
         \x20     local inner = fn() -> string\n\
         \x20       return self.go(a: 1, t: \"!\")\n\
         \x20     end\n\
         \x20     return inner()\n\
         \x20   end\n\
         \x20   return outer()\n\
         \x20 end\n\
         end\n\
         Box(10).run()",
    );
}

#[test]
fn a_static_methods_lambda_has_no_receiver() {
    // The other side of the rule. `self` in a `static fn` is the class, and
    // `self.count` there is a *static* read — the class must not be
    // inherited as a receiver by a lambda, or a field read inside one would
    // compile as a static read.
    must_agree(
        "class Counter\n\
         \x20 static total: integer = 5\n\
         \x20 static fn bump() -> integer\n\
         \x20   local f = fn() -> integer\n\
         \x20     return Counter.total + 1\n\
         \x20   end\n\
         \x20   return f()\n\
         \x20 end\n\
         end\n\
         Counter.bump()",
    );
}

#[test]
fn a_field_read_inside_a_lambda_is_still_a_field_read() {
    // The regression the `self_class` / `current_class` split exists to
    // prevent: inheriting `current_class` into a lambda would have made
    // `!in_method && current_class` true there, and `self.n` would have
    // compiled as a static read of a field that is not static.
    must_agree(
        "class Box\n\
         \x20 n: integer\n\
         \x20 fn init(n: integer)\n    self.n = n\n  end\n\
         \x20 fn run() -> integer\n\
         \x20   local f = fn() -> integer\n\
         \x20     return self.n * 2\n\
         \x20   end\n\
         \x20   return f()\n\
         \x20 end\n\
         end\n\
         Box(21).run()",
    );
}

// ── classes as values ─────────────────────────────────────────────────────
//
// A class is a compile-time index to the compiler, so nothing it emitted
// wrote the module slot a class's name is bound to — `local k = Counter`
// read `nil`, silently. And the VM kept statics in slots the class object
// could not see, so a read by name through such a value found nothing.

#[test]
fn a_class_held_in_a_local_reads_and_writes_its_statics() {
    must_agree(
        "class Counter\n\
         \x20 static count: integer = 4\n\
         end\n\
         class Sub extends Counter\n\
         end\n\
         local k = Counter\n\
         local s = Sub\n\
         s.count = k.count + 10\n\
         tostring(k) .. \":\" .. Counter.count .. \":\" .. Sub.count",
    );
}

#[test]
fn bare_self_in_a_static_method_is_the_class() {
    must_agree(
        "class Reg\n\
         \x20 static count: integer = 0\n\
         \x20 static fn bump() -> Reg\n\
         \x20   self.count += 1\n\
         \x20   local me = self\n\
         \x20   me.count = me.count + 10\n\
         \x20   return self\n\
         \x20 end\n\
         end\n\
         local r = Reg.bump()\n\
         r.count",
    );
    let src = "class C\n  static fn me() -> C\n    return self\n  end\nend\ntostring(C.me())";
    must_agree(src);
}

#[test]
fn an_enum_held_in_a_local_reaches_its_variants() {
    must_agree(
        "enum Color\n  Red\n  Green\nend\n\
         local e = Color\n\
         e.Green.name",
    );
}

/// One call site that sees many receiver classes, in rotation.
///
/// The site's cache widens one class at a time — one entry, then up to
/// four, then it stops caching — and every step of that is a chance to call
/// the wrong method: a stale entry, an entry written against the wrong
/// class, a lookup that keeps answering after the site gave up. Six classes
/// in strict rotation pass the site through all of it, twice over, and each
/// class's method returns its own number, so a cross-wired dispatch changes
/// the sum.
#[test]
fn a_call_site_dispatches_correctly_while_its_cache_widens() {
    must_agree(
        r#"
class Shape
  fn area() -> integer
    return 0
  end
end
class A extends Shape
  fn area() -> integer
    return 1
  end
end
class B extends Shape
  fn area() -> integer
    return 10
  end
end
class C extends Shape
  fn area() -> integer
    return 100
  end
end
class D extends Shape
  fn area() -> integer
    return 1000
  end
end
class E extends Shape
  fn area() -> integer
    return 10000
  end
end
class F extends Shape
  fn area() -> integer
    return 100000
  end
end

local shapes: table<Shape> = {A(), B(), C(), D(), E(), F()}
local total: integer = 0
for round = 1, 3 do
  for i = 1, #shapes do
    total = total + shapes[i]!.area() * round
  end
end
total"#,
    );
}

/// The same through an interface, where the site is a `CALLIF` and the
/// classes have nothing in common but the contract.
#[test]
fn an_interface_call_site_dispatches_correctly_while_its_cache_widens() {
    must_agree(
        r#"
interface Weighed
  fn weight() -> integer
end
class P implements Weighed
  fn weight() -> integer
    return 2
  end
end
class Q implements Weighed
  fn weight() -> integer
    return 3
  end
end
class R implements Weighed
  fn weight() -> integer
    return 5
  end
end
class S implements Weighed
  fn weight() -> integer
    return 7
  end
end
class T implements Weighed
  fn weight() -> integer
    return 11
  end
end

local items: table<Weighed> = {P(), Q(), R(), S(), T(), P(), R(), T()}
local product: integer = 1
for i = 1, #items do
  product = product * items[i]!.weight()
end
product"#,
    );
}

#[test]
fn statics_of_classes_past_the_256th_match() {
    // A program of the window manager's size: more classes than an 8-bit
    // operand can number. The last ones' statics are read, written and
    // called — by name, from inside the class and from outside it — and
    // must not land on the first classes' cells.
    let mut src = String::new();
    for i in 0..300 {
        src.push_str(&format!(
            "class C{i}\n\
             \x20 static count: integer = {i}\n\
             \x20 static fn get() -> integer\n\
             \x20   return count\n\
             \x20 end\n\
             \x20 static fn bump(by: integer) -> integer\n\
             \x20   count = count + by\n\
             \x20   return get()\n\
             \x20 end\n\
             end\n"
        ));
    }
    src.push_str(
        "C299.count = C299.count + 1\n\
         local a = C299.bump(10)\n\
         local b = C260.get()\n\
         local c = C0.get()\n\
         a * 1000000 + b * 1000 + c + C257.count",
    );
    must_agree(&src);
}

#[test]
fn methods_past_the_255th_are_called() {
    // A class of the window manager's `Session` size: more methods than
    // `CALLM`'s `C` can number. The later ones are called for a value,
    // as a statement, through `?.`, from a subclass, and from inside the
    // class, and must not land on the first methods.
    let mut src = String::from("class Big\n  total: integer = 0\n");
    for i in 0..300 {
        src.push_str(&format!(
            "  fn m{i}(x: integer) -> integer\n\
             \x20   self.total = self.total + {i}\n\
             \x20   return x + {i}\n\
             \x20 end\n"
        ));
    }
    src.push_str(
        "  fn both() -> integer\n\
         \x20   return self.m299(1) + self.m0(1)\n\
         \x20 end\n\
         end\n\
         class Bigger extends Big\n\
         \x20 fn m280(x: integer) -> integer\n\
         \x20   return x * 2\n\
         \x20 end\n\
         end\n\
         local b = Big()\n\
         local a = b.m299(1)\n\
         b.m256(0)\n\
         local maybe: Big? = b\n\
         local c = maybe?.m270(5) ?? 0\n\
         local d = b.both()\n\
         local g: Big = Bigger()\n\
         local e = g.m280(21) + g.m257(0)\n\
         a * 1000000 + c * 1000 + d + e + b.total",
    );
    must_agree(&src);
}
