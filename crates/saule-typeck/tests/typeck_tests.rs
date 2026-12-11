//! Integration tests for `saule_typeck::check`.
//!
//! These drive the public entry point over real source, after running
//! `saule_semantic::analyze` to populate the class / interface / enum
//! registries the checker reads — the same order the CLI and the LSP use.
//!
//! The emphasis is on the properties that make a static type system worth
//! having: that an annotation is a *guarantee*. Each `rejects` case is a
//! program that would misbehave at runtime if the checker let it through,
//! and several of them are regression tests for holes that were once open.
//!
//! Note that prelude names (`print`, `assert`, …) are supplied by the
//! interpreter through `sigs::set_initializer`, which isn't installed
//! here, so these tests deliberately avoid stdlib calls and exercise the
//! type rules directly.

use saule_ast::Module;
use saule_typeck::{TypeCheckError, check};

fn parse(src: &str) -> Module {
    let tokens = saule_lexer::Lexer::new(src)
        .tokenize()
        .unwrap_or_else(|e| panic!("source should lex: {e:?}\n{src}"));
    saule_parser::parse(tokens).unwrap_or_else(|e| panic!("source should parse: {e:?}\n{src}"))
}

fn errors(src: &str) -> Vec<TypeCheckError> {
    let module = parse(src);
    // Populate the registries the checker consults. Its diagnostics are
    // irrelevant here — the semantic pass has its own test suite.
    let _ = saule_semantic::analyze(&module);
    check(&module)
}

/// Assert `src` typechecks cleanly.
fn accepts(src: &str) {
    let errs = errors(src);
    assert!(
        errs.is_empty(),
        "expected no type errors, got {errs:?}\n--- source ---\n{src}"
    );
}

/// Assert `src` is rejected with a message mentioning `needle`.
fn rejects(src: &str, needle: &str) {
    let errs = errors(src);
    assert!(
        !errs.is_empty(),
        "expected a type error mentioning {needle:?}, got none\n--- source ---\n{src}"
    );
    let joined = errs
        .iter()
        .map(|e| e.to_string())
        .collect::<Vec<_>>()
        .join(" | ");
    assert!(
        joined.contains(needle),
        "expected a type error mentioning {needle:?}, got: {joined}\n--- source ---\n{src}"
    );
}

/// Wrap `body` in a function so statements can be written directly.
fn in_fn(body: &str) -> String {
    format!("fn t() -> nil\n{body}\n  return\nend\n")
}

// ─── primitive assignability ────────────────────────────────────────────

#[test]
fn matching_primitive_assignment_is_accepted() {
    accepts(&in_fn("  local n: integer = 1"));
    accepts(&in_fn("  local f: float = 1.5"));
    accepts(&in_fn("  local s: string = \"x\""));
    accepts(&in_fn("  local b: boolean = true"));
}

#[test]
fn mismatched_primitive_assignment_is_rejected() {
    rejects(&in_fn("  local n: integer = \"x\""), "integer");
}

#[test]
fn integer_and_float_do_not_silently_convert() {
    // The README is explicit that Saule never converts numerics silently.
    rejects(&in_fn("  local n: integer = 1.5"), "integer");
}

#[test]
fn arithmetic_on_a_string_is_rejected() {
    rejects(
        &in_fn("  local s: string = \"a\"\n  local n: integer = s + 1"),
        "operator `+` cannot be applied",
    );
}

// ─── nullability ────────────────────────────────────────────────────────

#[test]
fn nullable_cannot_fill_a_non_nullable_slot() {
    rejects(
        &in_fn("  local a: integer? = nil\n  local b: integer = a"),
        "nullable",
    );
}

#[test]
fn nil_cannot_fill_a_non_nullable_slot() {
    rejects(&in_fn("  local n: integer = nil"), "nil");
}

#[test]
fn coalesce_collapses_nullability() {
    accepts(&in_fn(
        "  local a: integer? = nil\n  local b: integer = a ?? 0",
    ));
}

#[test]
fn force_unwrap_collapses_nullability() {
    accepts(&in_fn("  local a: integer? = nil\n  local b: integer = a!"));
}

#[test]
fn narrowing_through_a_nil_check_is_accepted() {
    accepts(&in_fn(
        "  local a: integer? = nil\n  if a != nil then\n    local b: integer = a\n  end",
    ));
}

// ─── class subtyping and variance ───────────────────────────────────────

const HIERARCHY: &str = "\
class Animal
end
class Dog extends Animal
end
";

#[test]
fn a_subclass_is_assignable_to_its_parent_slot() {
    accepts(&format!(
        "{HIERARCHY}{}",
        in_fn("  local a: Animal = Dog()")
    ));
}

#[test]
fn a_parent_is_not_assignable_to_a_subclass_slot() {
    rejects(
        &format!("{HIERARCHY}{}", in_fn("  local d: Dog = Animal()")),
        "Dog",
    );
}

#[test]
fn function_return_types_are_covariant_not_contravariant() {
    // A `fn() -> Animal` cannot stand in for a `fn() -> Dog`: callers of
    // the latter would receive a bare Animal.
    rejects(
        &format!(
            "{HIERARCHY}{}",
            in_fn(
                "  local mk: fn() -> Animal = fn() -> Animal\n    return Animal()\n  end\n  \
                 local d: fn() -> Dog = mk"
            )
        ),
        "Dog",
    );
}

#[test]
fn overriding_with_a_narrower_parameter_is_rejected() {
    // Parameters are contravariant: `DogHandler.handle(Dog)` would break
    // any caller holding a `Handler` and passing a plain `Animal`.
    rejects(
        &format!(
            "{HIERARCHY}\
class Handler
  fn handle(a: Animal) -> nil
    return
  end
end
class DogHandler extends Handler
  fn handle(d: Dog) -> nil
    return
  end
end
"
        ),
        "handle",
    );
}

#[test]
fn overriding_with_an_identical_signature_is_accepted() {
    accepts(&format!(
        "{HIERARCHY}\
class Handler
  fn handle(a: Animal) -> nil
    return
  end
end
class Sub extends Handler
  fn handle(a: Animal) -> nil
    return
  end
end
"
    ));
}

#[test]
fn a_static_field_read_off_the_class_has_the_declared_type() {
    // Regression: the receiver of `Cursors.requested` is a class *name*, not a
    // value, so inferring it as an expression answered "no information" and
    // every annotated use failed with `UndeterminedType` — even from inside
    // the class that declared the field.
    accepts(
        "class Cursors\n\
        \x20 static local requested: string = \"\"\n\
        \x20 static fn apply() -> string\n\
        \x20   local wanted: string = Cursors.requested\n\
        \x20   return wanted\n\
        \x20 end\n\
        end\n",
    );
}

#[test]
fn a_static_field_read_still_has_to_match_the_slot() {
    // The inference above must not be a free pass: now that the read has a
    // type, a mismatched binding is a real error rather than a silent skip.
    rejects(
        "class Cursors\n\
        \x20 static requested: string = \"\"\n\
        end\n\
        fn t() -> integer\n\
        \x20 local n: integer = Cursors.requested\n\
        \x20 return n\n\
        end\n",
        "integer",
    );
}

#[test]
fn a_local_shadowing_a_class_name_wins_over_the_static_lookup() {
    // `Cursors` here is a table-typed local, so `.requested` is map sugar for
    // `Cursors["requested"]` and yields the table's value type — the class of
    // the same name must not hijack the read.
    rejects(
        "class Cursors\n\
        \x20 static requested: string = \"\"\n\
        end\n\
        fn t() -> integer\n\
        \x20 local Cursors: table<string, integer> = {}\n\
        \x20 local s: string = Cursors.requested\n\
        \x20 return 0\n\
        end\n",
        "string",
    );
}

// ─── tables ─────────────────────────────────────────────────────────────

#[test]
fn table_element_types_are_enforced() {
    rejects(&in_fn("  local xs: table<integer> = {1, \"two\"}"), "table");
}

#[test]
fn an_empty_literal_fills_any_table_slot() {
    // `{}` has no element type yet, so it must satisfy every table slot.
    accepts(&in_fn("  local xs: table<integer> = {}"));
    accepts(&in_fn("  local ys: table<string> = {}"));
}

#[test]
fn iterating_an_empty_literal_accepts_any_binding_type() {
    // Zero iterations means nothing can be bound, so nothing can be bound
    // wrongly — this must not be read as an `any` downcast.
    accepts(&in_fn("  for v: integer in {} do\n  end"));
}

#[test]
fn a_typed_table_cannot_be_aliased_as_table_any() {
    // Regression: tables are mutable and shared by reference, so widening
    // `table<integer>` to `table<any>` hands out a window through which
    // the container can be poisoned with values its element type forbids.
    rejects(
        &in_fn("  local nums: table<integer> = {1}\n  local anys: table<any> = nums"),
        "table",
    );
}

#[test]
fn a_table_literal_argument_is_checked_element_wise() {
    // Regression: the literal was inferred bottom-up as `table<Dog>` and
    // then compared against `table<Animal>` under the invariance rule, so
    // an argument position rejected the very literal a binding accepted.
    // A literal at the point of use has no second name to be reached by,
    // so there is no aliasing for invariance to protect against.
    accepts(&format!(
        "{HIERARCHY}\
class Pack
  fn init(members: table<Animal>)
    return
  end
end
{}",
        in_fn("  local p: Pack = Pack({ Dog() })")
    ));
}

#[test]
fn a_table_literal_argument_still_rejects_a_foreign_element() {
    // Element-wise checking is not a free pass — it points at the entry
    // that is actually wrong instead of at the whole braces.
    rejects(
        &format!(
            "{HIERARCHY}\
class Rock
end
class Pack
  fn init(members: table<Animal>)
    return
  end
end
{}",
            in_fn("  local p: Pack = Pack({ Dog(), Rock() })")
        ),
        "Animal",
    );
}

#[test]
fn a_named_table_argument_is_still_invariant() {
    // The soundness rule the literal case sidesteps must stay in force for
    // anything with a name: `Pack` could store a `Cat` through the wider
    // alias, which the `table<Dog>` binding forbids.
    rejects(
        &format!(
            "{HIERARCHY}\
class Pack
  fn init(members: table<Animal>)
    return
  end
end
{}",
            in_fn("  local dogs: table<Dog> = { Dog() }\n  local p: Pack = Pack(dogs)")
        ),
        "table",
    );
}

#[test]
fn a_member_read_off_a_bare_table_is_any() {
    // `data: table` has no element types, so `data.handle` is Lua map
    // sugar whose value is genuinely dynamic. That is `any` — the
    // checker's explicit "could be anything", which then has to go
    // through `as` — not an absence of type information.
    accepts(&format!(
        "{HIERARCHY}\
class El
  data: table
  fn init()
    self.data = {{}}
  end
end
{}",
        in_fn("  local e: El = El()\n  local a: Animal = (e.data.pet as Animal)!")
    ));
}

#[test]
fn a_bare_table_member_still_needs_a_cast() {
    // The `any` answer must not become a silent downcast: assigning it
    // straight into a concrete slot is the direction `as` exists for.
    rejects(
        &format!(
            "{HIERARCHY}\
class El
  data: table
  fn init()
    self.data = {{}}
  end
end
{}",
            in_fn("  local e: El = El()\n  local a: Animal = e.data.pet")
        ),
        "any",
    );
}

// ─── `any` soundness and the `as` escape ────────────────────────────────

#[test]
fn widening_into_any_is_always_allowed() {
    accepts(&in_fn("  local a: any = 5"));
    accepts(&in_fn("  local a: any = \"text\""));
    accepts(&in_fn("  local a: any = {1, 2}"));
}

#[test]
fn any_cannot_flow_into_a_concrete_slot() {
    // Regression: this used to be accepted, leaving a `string` sitting in
    // a variable annotated `integer` with no error anywhere.
    rejects(
        &in_fn("  local a: any = \"text\"\n  local n: integer = a"),
        "integer",
    );
}

#[test]
fn any_cannot_flow_into_a_nullable_concrete_slot_either() {
    rejects(
        &in_fn("  local a: any = \"text\"\n  local n: integer? = a"),
        "integer",
    );
}

// ─── generic receivers ──────────────────────────────────────────────────
//
// A method call's receiver used to be resolved to its class only when its
// type was a plain name. A *generic* receiver — `Sink<integer>` — matched
// nothing, so its calls had no argument checking, no unknown-member check,
// and no slot types for lambda arguments.

const SINK: &str = "class Sink<T>\n  fn put(v: T)\n  end\n  fn each(f: fn(T) -> nil)\n  end\nend\n";

#[test]
fn a_generic_receivers_method_checks_its_arguments() {
    rejects(
        &format!(
            "{SINK}{}",
            in_fn("  local s: Sink<integer> = Sink()\n  s.put(\"x\")")
        ),
        "Sink.put",
    );
    accepts(&format!(
        "{SINK}{}",
        in_fn("  local s: Sink<integer> = Sink()\n  s.put(1)")
    ));
}

#[test]
fn a_generic_receivers_unknown_member_is_reported() {
    rejects(
        &format!(
            "{SINK}{}",
            in_fn("  local s: Sink<integer> = Sink()\n  s.nope()")
        ),
        "nope",
    );
}

#[test]
fn a_lambda_argument_takes_its_parameter_type_from_a_generic_receiver() {
    // `x` is an `integer` because `s` is a `Sink<integer>`: using it as a
    // string is caught.
    rejects(
        &format!(
            "{SINK}{}",
            in_fn(
                "  local s: Sink<integer> = Sink()\n  s.each(fn(x)\n    local t: string = x\n  end)"
            )
        ),
        "string",
    );
}

const MAKER: &str = "class Gen<T>\n  static fn make<T>(body: fn(Sink<T>) -> nil) -> Gen<T>\n    return Gen()\n  end\nend\n";

#[test]
fn a_generic_static_methods_parameter_is_learned_from_where_its_value_goes() {
    // Nothing in `fn(s) … end` says what `T` is; the declaration does, and
    // the body is then checked with `s: Sink<integer>`.
    accepts(&format!(
        "{SINK}{MAKER}{}",
        in_fn("  local g: Gen<integer> = Gen.make(fn(s)\n    s.put(1)\n  end)")
    ));
    rejects(
        &format!(
            "{SINK}{MAKER}{}",
            in_fn("  local g: Gen<integer> = Gen.make(fn(s)\n    s.put(\"x\")\n  end)")
        ),
        "Sink.put",
    );
}

#[test]
fn a_return_types_its_value_the_way_a_declaration_does() {
    accepts(&format!(
        "{SINK}{MAKER}fn build() -> Gen<integer>\n  return Gen.make(fn(s)\n    s.put(1)\n  end)\nend\n"
    ));
    rejects(
        &format!(
            "{SINK}{MAKER}fn build() -> Gen<integer>\n  return Gen.make(fn(s)\n    s.put(\"x\")\n  end)\nend\n"
        ),
        "Sink.put",
    );
}

#[test]
fn an_argument_types_its_value_from_the_parameter_it_fills() {
    accepts(&format!(
        "{SINK}{MAKER}fn use(g: Gen<integer>)\nend\n{}",
        in_fn("  use(Gen.make(fn(s)\n    s.put(1)\n  end))")
    ));
}

#[test]
fn the_destination_does_not_override_what_the_arguments_say() {
    // The body is annotated `Sink<string>`, so the call makes a
    // `Gen<string>` — and that, not the declaration, is what is checked.
    rejects(
        &format!(
            "{SINK}{MAKER}{}",
            in_fn(
                "  local g: Gen<integer> = Gen.make(fn(s: Sink<string>)\n    s.put(\"x\")\n  end)"
            )
        ),
        "Gen<string>",
    );
}

#[test]
fn a_parameter_only_any_says_anything_about_binds_to_any() {
    accepts(&format!(
        "{SINK}{MAKER}{}",
        in_fn("  local g: Gen<any> = Gen.make(fn(s)\n    s.put(1)\n    s.put(\"x\")\n  end)")
    ));
}

#[test]
fn for_in_over_a_generic_iterable_binds_its_element_type() {
    let bag = "class Bag<T> implements Iterable<T>\n  local items: table<T>\n  fn init()\n    self.items = {}\n  end\n  fn iter() -> fn() -> T?\n    local i: integer = 0\n    return fn() -> T?\n      i = i + 1\n      return self.items[i]\n    end\n  end\nend\n";
    accepts(&format!(
        "{bag}{}",
        in_fn("  local b: Bag<integer> = Bag()\n  for v in b do\n    local n: integer = v\n  end")
    ));
    rejects(
        &format!(
            "{bag}{}",
            in_fn(
                "  local b: Bag<integer> = Bag()\n  for v in b do\n    local s: string = v\n  end"
            )
        ),
        "string",
    );
    rejects(
        &format!(
            "{bag}{}",
            in_fn("  local b: Bag<integer> = Bag()\n  for v: string in b do\n  end")
        ),
        "`v`",
    );
}

#[test]
fn a_method_call_on_an_any_receiver_is_any() {
    // As `x.field` on an `any` is `any`, so is `x.method()`. It used to be
    // no type at all, which made the result of every dynamic call unusable
    // in any checked position — even one declared `any`.
    accepts(&in_fn(
        "  local a: any = 5\n  local r: any = a.anything(1, \"two\")",
    ));
    accepts(&in_fn(
        "  local a: any = 5\n  local n: integer = (a.count() as integer)!",
    ));
    // Chained: each call off an `any` is another `any`.
    accepts(&in_fn(
        "  local a: any = 5\n  local r: any = a.first().second()",
    ));
}

#[test]
fn a_method_calls_any_result_still_needs_a_cast() {
    // `any` is explicit uncertainty, not a free downcast: the result of a
    // dynamic call into a concrete slot is the direction `as` exists for.
    rejects(
        &in_fn("  local a: any = 5\n  local n: integer = a.count()"),
        "integer",
    );
}

#[test]
fn a_cast_yields_a_nullable_of_the_target_type() {
    accepts(&in_fn(
        "  local a: any = 5\n  local n: integer? = a as integer",
    ));
}

#[test]
fn a_cast_result_is_nullable_and_must_be_handled() {
    // `a as integer` is `integer?`, so it cannot fill a non-nullable slot
    // without `??` or `!`.
    rejects(
        &in_fn("  local a: any = 5\n  local n: integer = a as integer"),
        "nullable",
    );
}

#[test]
fn a_cast_composes_with_coalesce_and_force_unwrap() {
    accepts(&in_fn(
        "  local a: any = 5\n  local n: integer = a as integer ?? 0",
    ));
    accepts(&in_fn(
        "  local a: any = 5\n  local n: integer = (a as integer)!",
    ));
}

#[test]
fn casting_to_the_type_a_value_already_has_is_rejected() {
    rejects(
        &in_fn("  local n: integer = 5\n  local m = n as integer"),
        "already",
    );
}

/// The other end of the rule: a pair with no conversion is an error too,
/// rather than a cast that quietly produces `nil` forever.
#[test]
fn a_cast_with_no_conversion_is_rejected() {
    rejects(
        &in_fn("  local n: integer = 5\n  local b = n as boolean"),
        "no cast",
    );
}

/// A typed value converts. `int()` / `float()` used to be the only way to
/// say these, and the cast now says them without a call.
#[test]
fn a_typed_value_converts() {
    accepts(&in_fn("  local x: integer = 10f as integer"));
    accepts(&in_fn("  local y: float = 3 as float"));
    accepts(&in_fn("  local s: string = 42 as string"));
    // Parsing is the direction that can fail, so it stays nullable.
    accepts(&in_fn("  local n: integer? = \"42\" as integer"));
    rejects(&in_fn("  local n: integer = \"42\" as integer"), "nullable");
    // As does a conversion off a nullable operand.
    accepts(&in_fn(
        "  local f: float? = 1.5\n  local n: integer? = f as integer",
    ));
}

#[test]
fn a_cast_binds_tighter_than_binary_operators() {
    // `a as integer ?? 0` must parse as `(a as integer) ?? 0`; if `as`
    // bound looser this would not typecheck as an integer.
    accepts(&in_fn(
        "  local a: any = 5\n  local n: integer = a as integer ?? 0\n  local m: integer = n + 1",
    ));
}

#[test]
fn casting_to_a_class_type_is_allowed() {
    accepts(&format!(
        "{HIERARCHY}{}",
        in_fn("  local a: any = Dog()\n  local d: Dog? = a as Dog")
    ));
}

// ─── calls ──────────────────────────────────────────────────────────────

#[test]
fn argument_types_are_checked() {
    rejects(
        "fn f(n: integer) -> nil\n  return\nend\nfn t() -> nil\n  f(\"x\")\n  return\nend\n",
        "integer",
    );
}

#[test]
fn too_many_arguments_are_rejected() {
    rejects(
        "fn f(n: integer) -> nil\n  return\nend\nfn t() -> nil\n  f(1, 2)\n  return\nend\n",
        "argument",
    );
}

#[test]
fn a_returned_value_must_match_the_declared_return_type() {
    rejects("fn f() -> integer\n  return \"x\"\nend\n", "integer");
}

#[test]
fn a_nil_match_arm_does_not_widen_the_result_to_any() {
    // Regression: `case _ then nil` used to contribute `nil` as an arm *base*,
    // which then disagreed with the `string` arms and widened the whole match
    // to `any?` — rejecting a correct `-> string?` function.
    accepts(
        "fn f(e: integer) -> string?\n  return match e\n\
         \x20   case 110 then \"\\n\"\n\
         \x20   case 116 then \"\\t\"\n\
         \x20   case _ then nil\n  end\nend\n",
    );
}

#[test]
fn genuinely_mixed_match_arms_still_widen() {
    // The nil-arm fix must not disable the widening it was hiding: arms of
    // truly different shapes are still `any`, so a `string?` return is wrong.
    rejects(
        "fn f(e: integer) -> string?\n  return match e\n\
         \x20   case 110 then \"\\n\"\n\
         \x20   case 116 then 1\n\
         \x20   case _ then nil\n  end\nend\n",
        "string?",
    );
}

#[test]
fn default_parameters_may_be_omitted() {
    accepts(
        "fn f(a: integer, b: integer = 2) -> integer\n  return a + b\nend\n\
         fn t() -> integer\n  return f(1)\nend\n",
    );
}

// ─── generics ───────────────────────────────────────────────────────────

#[test]
fn a_generic_identity_function_preserves_its_argument_type() {
    accepts(
        "fn id<T>(v: T) -> T\n  return v\nend\n\
         fn t() -> nil\n  local n: integer = id(1)\n  return\nend\n",
    );
}

#[test]
fn a_generic_return_is_checked_against_the_binding() {
    rejects(
        "fn id<T>(v: T) -> T\n  return v\nend\n\
         fn t() -> nil\n  local s: string = id(1)\n  return\nend\n",
        "string",
    );
}

/// A type parameter has to be able to bind to a *nullable* type. This is
/// the shape of `Table.insert<V>(table<V>, V)` called with a `table<any?>`:
/// binding `V := any` instead of `V := any?` left `V` unbound (the binder
/// refuses to bind `any`) and every argument was then rejected against the
/// bare parameter name.
#[test]
fn a_type_parameter_binds_to_a_nullable_element_type() {
    accepts(
        "fn push<V>(t: table<V>, v: V) -> nil\n  return\nend\n\
         fn t() -> nil\n  local a: table<any?> = {}\n  local v: any? = nil\n  \
         push(a, v)\n  return\nend\n",
    );
}

#[test]
fn a_nullable_element_type_still_constrains_later_arguments() {
    rejects(
        "fn push<V>(t: table<V>, v: V) -> nil\n  return\nend\n\
         fn t() -> nil\n  local a: table<string?> = {}\n  push(a, 42)\n  return\nend\n",
        "string?",
    );
}

/// A type parameter the arguments haven't pinned down yet is *unknown*, not
/// a concrete type that happens to be spelled `V`. `table<any>` never binds
/// it (binding `V := any` would erase the constraint for later arguments),
/// so the element slot has to stay permissive rather than reject everything.
#[test]
fn an_unbound_type_parameter_accepts_an_any_argument() {
    accepts(
        "fn push<V>(t: table<V>, v: V) -> nil\n  return\nend\n\
         fn t() -> nil\n  local a: table<any> = {}\n  local x: any = 1\n  \
         push(a, x)\n  return\nend\n",
    );
}

/// …but only at the parameter's own position. The structure around it is
/// still checked, so a non-table can't fill a `table<V>` slot.
#[test]
fn an_unbound_type_parameter_still_checks_the_surrounding_shape() {
    rejects(
        "fn push<V>(t: table<V>, v: V) -> nil\n  return\nend\n\
         fn t() -> nil\n  local n: integer = 1\n  push(n, 1)\n  return\nend\n",
        "table<V>",
    );
}

// ─── interfaces ─────────────────────────────────────────────────────────

#[test]
fn a_class_is_assignable_to_an_interface_it_implements() {
    accepts(
        "\
interface Drawable
  fn draw() -> nil
end
class Square implements Drawable
  fn draw() -> nil
    return
  end
end
fn t() -> nil
  local d: Drawable = Square()
  return
end
",
    );
}

#[test]
fn a_class_is_not_assignable_to_an_unimplemented_interface() {
    rejects(
        "\
interface Drawable
  fn draw() -> nil
end
class Blob
end
fn t() -> nil
  local d: Drawable = Blob()
  return
end
",
        "Drawable",
    );
}

// ─── returns ────────────────────────────────────────────────────────────

/// A class with an `any?` slot — the shape that made the hole visible: a
/// read off it is `any?`, which no concrete return type accepts.
const BOX: &str = "\
class Box
  slot: any?
  fn init()
    self.slot = nil
  end
end
";

#[test]
fn a_return_of_a_local_declared_in_a_nested_block_is_checked() {
    // Regression: returns used to be checked by a *second* walk over the
    // body, carrying the scope the first walk finished with. That scope
    // held the parameters and the body's top-level locals, but nothing
    // bound inside an `if` or a `while` — those went into clones that were
    // dropped. So `infer` answered `None` for such a name and the check
    // was skipped, letting an `any` reach a concrete return type and fail
    // at runtime instead.
    for block in ["if true then", "while true do", "for i = 1, 3 do"] {
        rejects(
            &format!(
                "{BOX}\
fn probe(b: Box) -> string
  {block}
    local found = b.slot
    return found
  end
  return \"x\"
end
"
            ),
            "string",
        );
    }
}

#[test]
fn a_return_of_a_top_level_local_is_still_checked() {
    // The case that always worked must keep working.
    rejects(
        &format!(
            "{BOX}\
fn probe(b: Box) -> string
  local found = b.slot
  return found
end
"
        ),
        "string",
    );
}

#[test]
fn a_lambda_return_is_not_checked_against_the_enclosing_function() {
    // A `return` inside a lambda returns from the lambda. Checking it
    // against the enclosing signature would reject correct code — the
    // failure mode of hanging the return type on a thread-local without
    // pushing a fresh one per body.
    accepts(
        "fn outer() -> string\n\
        \x20 local pick: fn() -> integer = fn()\n\
        \x20   return 42\n\
        \x20 end\n\
        \x20 return \"ok\"\n\
        end\n",
    );
}

#[test]
fn a_lambda_with_a_declared_return_type_is_still_checked() {
    // Isolation must not become exemption — including for a `return`
    // nested inside a block within the lambda.
    rejects(
        "fn outer() -> string\n\
        \x20 local bad: fn() -> integer = fn()\n\
        \x20   if true then\n\
        \x20     local s = \"nope\"\n\
        \x20     return s\n\
        \x20   end\n\
        \x20   return 0\n\
        \x20 end\n\
        \x20 return \"ok\"\n\
        end\n",
        "integer",
    );
}

#[test]
fn a_method_return_is_checked_inside_nested_blocks_too() {
    // The method walk sets and restores the return type the same way the
    // free-function walk does; `Theme.of`'s shape is a static method with
    // the return buried in a loop.
    rejects(
        &format!(
            "{BOX}\
class T
  static fn of(b: Box) -> string
    while true do
      local found = b.slot
      if found != nil then
        return found
      end
    end
    return \"x\"
  end
end
"
        ),
        "string",
    );
}

// ── calls through function-typed values, and rigid type parameters ─────

#[test]
fn applying_a_callback_to_the_wrong_type_param_is_rejected() {
    // The motivating case: `f` is declared `fn(U) -> U` but applied to an
    // element of `table<T>`. Nothing proves a `T` is a `U`, and the call
    // goes through a *value* of function type, which used to be checked
    // nowhere at all.
    rejects(
        "fn map<T, U>(items: table<T>, f: fn(U) -> U) -> table<U>\n\
        \x20 local out: table<U> = {}\n\
        \x20 for item: T in items do\n\
        \x20   out[#out + 1] = f(item)\n\
        \x20 end\n\
        \x20 return out\n\
        end\n",
        "argument 1 of `f`",
    );
}

#[test]
fn the_same_function_with_matching_type_params_is_accepted() {
    // The corrected signature — `f: fn(T) -> U` — must stay clean, or the
    // rule above would make generic higher-order code unwritable.
    accepts(
        "fn map<T, U>(items: table<T>, f: fn(T) -> U) -> table<U>\n\
        \x20 local out: table<U> = {}\n\
        \x20 for item: T in items do\n\
        \x20   out[#out + 1] = f(item)\n\
        \x20 end\n\
        \x20 return out\n\
        end\n",
    );
}

#[test]
fn one_type_param_does_not_satisfy_another() {
    // The same rule outside a call: two type parameters are independent,
    // so neither can fill the other's slot.
    rejects(
        "fn convert<T, U>(a: T) -> U\n\
        \x20 local x: U = a\n\
        \x20 return x\n\
        end\n",
        "`U`",
    );
}

#[test]
fn a_type_param_slot_accepts_a_value_of_that_same_param() {
    // What a rigid `T` *does* accept: another `T`. This is the shape
    // nearly all generic code is built from, and it must stay clean.
    accepts(
        "fn wrap<T>(x: T) -> table<T>\n\
        \x20 local out: table<T> = {}\n\
        \x20 out[1] = x\n\
        \x20 return out\n\
        end\n",
    );
}

/// A type parameter is universally quantified: the *caller* decides what
/// it stands for, so inside the body nothing proves a `T` is an
/// `integer`. Letting it through made the annotation a lie — the value
/// flowed on unchecked and failed much later, at the first operation
/// that cared about the real type.
#[test]
fn a_type_param_does_not_satisfy_a_concrete_type() {
    rejects(
        "fn firstAsInt<T>(items: table<T>) -> integer\n\
        \x20 for item: T in items do\n\
        \x20   local n: integer = item\n\
        \x20   return n\n\
        \x20 end\n\
        \x20 return 0\n\
        end\n",
        "`integer`",
    );
}

/// And the reverse: `T` may well be `string`, so an `integer` cannot
/// fill a `T` slot either.
#[test]
fn a_concrete_type_does_not_satisfy_a_type_param() {
    rejects(
        "fn seed<T>() -> T\n\
        \x20 local acc: T = 0\n\
        \x20 return acc\n\
        end\n",
        "`T`",
    );
}

/// Widening stays free — `any` accepts everything, type parameters
/// included. This is what keeps `print(item)` and every other
/// `any`-taking call writable inside a generic body.
#[test]
fn a_type_param_widens_into_any() {
    accepts(
        "fn box<T>(x: T) -> any\n\
        \x20 local slot: any = x\n\
        \x20 return slot\n\
        end\n",
    );
}

/// With the direct assignment closed, `as` is how a body narrows a `T` —
/// the same checked escape `any` uses. It yields `integer?`, so the
/// failure case has to be handled.
#[test]
fn a_type_param_can_be_narrowed_with_a_checked_cast() {
    accepts(
        "fn firstAsInt<T>(items: table<T>) -> integer\n\
        \x20 for item: T in items do\n\
        \x20   local n: integer? = item as integer\n\
        \x20   return n ?? 0\n\
        \x20 end\n\
        \x20 return 0\n\
        end\n",
    );
}

/// Opening `as` up to type parameters must not open it to everything: on
/// a value whose type is already known the cast is a conversion, and it is
/// held to the conversion table rather than narrowing anything.
#[test]
fn a_cast_on_a_concrete_value_converts_instead_of_narrowing() {
    // `string` -> `integer` is a parse, and a parse can fail: `integer?`.
    accepts(
        "fn ok(x: string) -> integer\n\
        \x20 local n: integer? = x as integer\n\
        \x20 return n ?? 0\n\
        end\n",
    );
    rejects(
        "fn nope(x: string) -> integer\n\
        \x20 local n: integer = x as integer\n\
        \x20 return n\n\
        end\n",
        "nullable",
    );
    // And a pair off the table is still an error, type parameters or not.
    rejects(
        "fn nope(x: string) -> boolean\n\
        \x20 local b: boolean = x as boolean\n\
        \x20 return b\n\
        end\n",
        "no cast",
    );
}

/// A generic *signature* being called into is the opposite case: its
/// parameters are inference variables, so one the arguments haven't
/// pinned down still binds to whatever this position supplies. Sharing
/// one set with the body's rigid parameters is what made the rule above
/// unenforceable.
#[test]
fn an_unbound_param_of_a_called_signature_stays_permissive() {
    accepts(
        "fn insert<V>(into: table<V>, item: V) -> nil\n\
        end\n\
        fn fill(bag: table<any>, x: any) -> nil\n\
        \x20 insert(bag, x)\n\
        end\n",
    );
}

/// Everybody names their type parameter `T`, and two of them are still
/// unrelated. The callee's parameters are renamed apart before the call
/// is checked, so the caller's rigid `T` stays rigid — comparing by
/// spelling alone let a `T` fill an `integer` slot whenever the callee
/// happened to declare a `T` of its own.
#[test]
fn a_callee_sharing_a_param_name_does_not_soften_the_callers() {
    rejects(
        "fn takesInt<T>(n: integer, item: T) -> integer\n\
        \x20 return n\n\
        end\n\
        fn caller<T>(x: T) -> integer\n\
        \x20 return takesInt(x, x)\n\
        end\n",
        "expects `integer`",
    );
}

/// The renaming must not cost the legitimate case: a callee parameter
/// binds to the caller's `T` exactly as before, whatever either calls it.
#[test]
fn a_callee_param_still_binds_to_the_callers_type_param() {
    accepts(
        "fn wrap<T>(item: T) -> table<T>\n\
        \x20 local out: table<T> = {}\n\
        \x20 out[1] = item\n\
        \x20 return out\n\
        end\n\
        fn caller<T>(x: T) -> table<T>\n\
        \x20 return wrap(x)\n\
        end\n",
    );
}

/// An untyped lambda parameter takes its type from the slot it fills.
/// It parses as `any`, and the callee's signature is the only place the
/// real type can come from — so a misuse inside the body is caught
/// instead of being absorbed by `any`.
#[test]
fn a_lambda_argument_param_takes_the_declared_slot_type() {
    rejects(
        "fn takesInt(n: integer) -> integer\n\
        \x20 return n\n\
        end\n\
        fn apply(f: fn(string) -> integer) -> integer\n\
        \x20 return 0\n\
        end\n\
        fn run() -> integer\n\
        \x20 return apply(s => takesInt(s))\n\
        end\n",
        "expects `integer`",
    );
}

/// …and the correct body is accepted, with the parameter's real type
/// driving the check rather than everything being permitted.
#[test]
fn a_lambda_argument_body_checks_against_the_real_param_type() {
    accepts(
        "fn takesStr(s: string) -> integer\n\
        \x20 return 1\n\
        end\n\
        fn apply(f: fn(string) -> integer) -> integer\n\
        \x20 return 0\n\
        end\n\
        fn run() -> integer\n\
        \x20 return apply(s => takesStr(s))\n\
        end\n",
    );
}

// ─── a lambda body is inferred with its own parameters in scope ──────────
//
// `infer`'s lambda arm used to work out the body's type in the *enclosing*
// scope, so the lambda's own parameters were unknown inside it. Anything
// whose type depended on one came back unresolved: a generic call resolved
// its type argument against a name that was not bound, and handed back the
// type *variable*. `(x: float) => identity(x)` inferred `fn(float) -> T`,
// which then failed against every `fn(float) -> float` slot it was written
// into — naming a `T` the author never wrote.
//
// In the real stdlib this hit `Math.abs`, `Math.max` and `Math.min`, whose
// signatures return the numeric-flavour variable `N`. `Math.fmod` and
// `Math.clamp` escaped by luck: they take more than one argument, so a
// concrete literal elsewhere in the call pinned `N` anyway.

/// The reported bug, with a user-defined generic standing in for
/// `Math.abs` — this suite has no stdlib signatures installed.
#[test]
fn a_generic_call_in_an_arrow_lambda_resolves_against_the_lambdas_parameter() {
    accepts(
        "fn identity<T>(v: T) -> T\n\
        \x20 return v\n\
        end\n\
        local g: fn(float) -> float = (x: float) => identity(x)\n",
    );
}

/// Argument position, the same shape — `array.map((x: float) => ...)`.
#[test]
fn a_generic_call_in_a_lambda_argument_resolves_against_its_parameter() {
    accepts(
        "fn identity<T>(v: T) -> T\n\
        \x20 return v\n\
        end\n\
        fn apply(f: fn(float) -> float, v: float) -> float\n\
        \x20 return f(v)\n\
        end\n\
        fn run() -> float\n\
        \x20 return apply((x: float) => identity(x), 1.0)\n\
        end\n",
    );
}

/// An *unannotated* parameter resolves it too: the slot supplies the
/// parameter's type, and the body is inferred with that in scope.
#[test]
fn a_generic_call_resolves_against_an_unannotated_lambda_parameter() {
    accepts(
        "fn identity<T>(v: T) -> T\n\
        \x20 return v\n\
        end\n\
        local g: fn(float) -> float = x => identity(x)\n",
    );
}

/// The same through a nullable callback slot, where the signature supplying
/// the parameters sits inside the `?`.
#[test]
fn a_generic_call_resolves_through_a_nullable_callback_slot() {
    accepts(
        "fn identity<T>(v: T) -> T\n\
        \x20 return v\n\
        end\n\
        local g: (fn(float) -> float)? = (x: float) => identity(x)\n",
    );
}

/// Resolving the parameter must not make the check *permissive*: a lambda
/// that really does return the wrong type is still rejected.
#[test]
fn a_resolved_lambda_body_is_still_checked_against_the_slot() {
    rejects(
        "fn identity<T>(v: T) -> T\n\
        \x20 return v\n\
        end\n\
        local g: fn(float) -> string = (x: float) => identity(x)\n",
        "string",
    );
}

/// A pipeline stage binds its generics from the value flowing in, so the
/// predicate's parameter is concrete by the time the body is checked.
#[test]
fn a_pipe_stage_lambda_param_is_bound_from_the_piped_value() {
    rejects(
        "fn takesStr(s: string) -> boolean\n\
        \x20 return true\n\
        end\n\
        fn filter<T>(items: table<T>, predicate: fn(T) -> boolean) -> table<T>\n\
        \x20 return items\n\
        end\n\
        fn run() -> table<integer>\n\
        \x20 return when({1, 2}):filter(x => takesStr(x))\n\
        end\n",
        "expects `string`",
    );
}

/// An unbound parameter offers no expectation, so the body is checked as
/// permissively as before rather than against a bare parameter name.
#[test]
fn an_unbound_slot_leaves_a_lambda_param_alone() {
    accepts(
        "fn build<T>(seed: integer, make: fn(T) -> T) -> integer\n\
        \x20 return seed\n\
        end\n\
        fn run() -> integer\n\
        \x20 return build(1, x => x)\n\
        end\n",
    );
}

/// The renamed parameter is an internal detail — a diagnostic quotes the
/// name the signature actually spells.
#[test]
fn a_diagnostic_never_shows_the_renamed_parameter() {
    let errs = errors(
        "fn takesInt<T>(n: integer, item: T) -> integer\n\
        \x20 return n\n\
        end\n\
        fn caller<T>(x: T) -> integer\n\
        \x20 return takesInt(x, x)\n\
        end\n",
    );
    let joined = errs
        .iter()
        .map(|e| e.to_string())
        .collect::<Vec<_>>()
        .join(" | ");
    assert!(!joined.contains('$'), "renaming leaked into: {joined}");
}

#[test]
fn a_call_through_a_function_value_checks_argument_types() {
    rejects(
        "fn apply(f: fn(integer) -> integer) -> integer\n\
        \x20 return f(\"nope\")\n\
        end\n",
        "argument 1 of `f`",
    );
}

#[test]
fn a_call_through_a_function_value_checks_arity() {
    // A function type has no defaults and no variadic slot, so its arity
    // is exact.
    rejects(
        "fn apply(f: fn(integer) -> integer) -> integer\n\
        \x20 return f(1, 2)\n\
        end\n",
        "expects 1 argument",
    );
}

#[test]
fn a_call_through_a_function_local_is_checked_too() {
    // Not just parameters — any binding of function type.
    rejects(
        "fn main()\n\
        \x20 local g: fn(integer) -> integer = x => x\n\
        \x20 local r = g(\"s\")\n\
        end\n",
        "argument 1 of `g`",
    );
}

#[test]
fn a_function_value_call_yields_its_declared_return_type() {
    // The call's result type is now known, so the binding it feeds is
    // checked rather than skipped.
    rejects(
        "fn apply(f: fn(integer) -> string) -> integer\n\
        \x20 local n: integer = f(1)\n\
        \x20 return n\n\
        end\n",
        "string",
    );
}

#[test]
fn a_bare_function_annotation_is_rejected() {
    // `function` carried no parameter list, so there was nothing to check
    // against and `f(1, 2, 3)` went through unexamined. The spelling is gone:
    // a slot holding a callable has to name the signature it accepts.
    rejects(
        "fn apply(f: function) -> integer\n\
        \x20 f(1, 2, 3)\n\
        \x20 return 1\n\
        end\n",
        "`function` is not a type",
    );
}

#[test]
fn a_bare_function_annotation_is_rejected_in_every_position() {
    for src in [
        "local f: function = fn() -> nil end\n",
        "local g: function? = nil\n",
        "export h: function? = nil\n",
        "fn make() -> function\n\x20 return fn() -> nil end\n end\n",
        "fn take(f: (function)?) -> nil\n end\n",
        "fn nested(fs: table<function>) -> nil\n end\n",
        "fn inner(f: fn(function) -> nil) -> nil\n end\n",
        "class C\n\x20 cb: function?\n end\n",
        "interface I\n\x20 fn cb() -> function\n end\n",
        "enum E\n\x20 Handler(f: function)\n end\n",
        "fn cast(v: any) -> nil\n\x20 local f = v as function\n end\n",
        "fn caught() -> nil\n\x20 try\n\x20 catch e: function\n\x20 end\n end\n",
        "fn iter(xs: table<any>) -> nil\n\x20 for x: function in xs do\n\x20 end\n end\n",
        "fn lam() -> nil\n\x20 local f = fn() -> function\n\x20   return fn() -> nil end\n\x20 end\n end\n",
    ] {
        rejects(src, "`function` is not a type");
    }
}

#[test]
fn a_variant_payload_binds_at_its_declared_type() {
    // The registry records each tuple variant's field types, so a match arm
    // binds the payload as declared rather than as `any`. Using `w` and `h`
    // as floats has to need no conversion.
    accepts(
        "enum Shape\n\
        \x20 Rect(w: float, h: float),\n\
        \x20 Empty\n\
        end\n\
        fn area(s: Shape) -> float\n\
        \x20 return match s\n\
        \x20   case Shape.Rect(w, h) then w * h\n\
        \x20   case Shape.Empty then 0.0\n\
        \x20 end\n\
        end\n",
    );
}

#[test]
fn a_variant_payload_used_at_the_wrong_type_is_rejected() {
    // The other half of the guarantee: binding at the declared type is only
    // worth anything if a mismatch is caught. This passed silently while the
    // payload came through as `any`.
    rejects(
        "enum Shape\n\
        \x20 Rect(w: float, h: float)\n\
        end\n\
        fn label(text: string) -> string\n\
        \x20 return text\n\
        end\n\
        fn describe(s: Shape) -> string\n\
        \x20 return match s\n\
        \x20   case Shape.Rect(w, _) then label(w)\n\
        \x20 end\n\
        end\n",
        "argument 1 of `label`",
    );
}

#[test]
fn variant_payload_types_follow_the_declaration_order() {
    // A slot is typed by its position, so reading the first one as if it were
    // the second is an error even though both names are bound.
    rejects(
        "enum Tagged\n\
        \x20 Pair(name: string, count: integer)\n\
        end\n\
        fn double(n: integer) -> integer\n\
        \x20 return n + n\n\
        end\n\
        fn total(t: Tagged) -> integer\n\
        \x20 return match t\n\
        \x20   case Tagged.Pair(name, _) then double(name)\n\
        \x20 end\n\
        end\n",
        "argument 1 of `double`",
    );
}

#[test]
fn a_bare_variant_binds_nothing_and_stays_accepted() {
    // Variants with no payload have no fields to type; they must keep working.
    accepts(
        "enum Flag\n\
        \x20 On,\n\
        \x20 Off\n\
        end\n\
        fn pick(f: Flag) -> integer\n\
        \x20 return match f\n\
        \x20   case Flag.On then 1\n\
        \x20   case Flag.Off then 0\n\
        \x20 end\n\
        end\n",
    );
}

// ─── `when(...)` pipelines over generic stages ──────────────────────────────

/// The declarations the pipeline tests below chain together: a generic
/// `filter` that preserves its element type and a generic `map` that
/// changes it.
const GENERIC_STAGES: &str = "fn filter<T>(items: table<T>, p: fn(T) -> boolean) -> table<T>\n\
    \x20 return items\n\
    end\n\
    fn map<T, U>(items: table<T>, f: fn(T) -> U) -> table<U>\n\
    \x20 local out: table<U> = {}\n\
    \x20 return out\n\
    end\n";

#[test]
fn a_generic_stage_binds_its_type_params_from_the_piped_value() {
    // `filter` declares `table<T>`; the piped `table<integer>` is what says
    // what `T` is. Comparing the two as unrelated concrete types rejected
    // every generic stage that was ever written.
    accepts(&format!(
        "{GENERIC_STAGES}local doubled = when({{1, 2, 3}}):filter(x => x % 2 == 0)\n"
    ));
}

#[test]
fn a_pipeline_threads_the_instantiated_type_into_the_next_stage() {
    // `filter` hands on `table<integer>`, not its own `table<T>` — which is
    // exactly what `map`'s `table<T>` slot then binds against.
    accepts(&format!(
        "{GENERIC_STAGES}local doubled: table<integer> = when({{1, 2, 3}})\n\
        \x20 :filter(x => x % 2 == 0)\n\
        \x20 :map(x => x * 2)\n"
    ));
}

#[test]
fn a_generic_stage_still_rejects_a_structurally_wrong_value() {
    // Binding `T` from the piped value is not the same as accepting
    // anything: a `string` has no element type for `table<T>` to bind.
    rejects(
        &format!("{GENERIC_STAGES}local err = when(\"hello\"):filter(x => true)\n"),
        "pipeline stage `filter`",
    );
}

#[test]
fn the_instantiated_type_is_what_a_later_stage_is_checked_against() {
    // `map` over a `table<integer>` produces `table<integer>`, and `join`
    // wants strings. The mismatch is only visible once the chain carries
    // instantiated types rather than parameter names.
    rejects(
        &format!(
            "{GENERIC_STAGES}fn join(parts: table<string>) -> string\n\
            \x20 return \"\"\n\
            end\n\
            local err = when({{1, 2}}):map(n => n * 2):join()\n"
        ),
        "pipeline stage `join`",
    );
}

#[test]
fn an_unbound_stage_type_param_does_not_leak_into_the_next_check() {
    // Nothing pins `U` down here, so the chain's type is unknown rather
    // than a literal `table<U>` — and an unknown value must not manufacture
    // a mismatch against the following stage.
    accepts(&format!(
        "{GENERIC_STAGES}fn make<V>(items: table<integer>) -> table<V>\n\
        \x20 local out: table<V> = {{}}\n\
        \x20 return out\n\
        end\n\
        fn join(parts: table<string>) -> string\n\
        \x20 return \"\"\n\
        end\n\
        local err = when({{1, 2}}):make():join()\n"
    ));
}

// ─── a lambda's declared return type binds its body ──────────────────────

/// The point of removing the bare `function` type: a lambda stored in a
/// declared callback slot is checked against that slot's signature. Under
/// `function` all four of these were accepted, and the mismatch surfaced at
/// the call — or, for a callback invoked from somewhere else entirely, never.
#[test]
fn rejects_a_lambda_that_does_not_match_the_declared_callback() {
    let field = "\
class Field
  onChanged: (fn(string) -> nil)?

  fn init()
    self.onChanged = nil
  end
end
";
    // Wrong parameter type.
    rejects(
        &format!(
            "{field}fn t() -> nil\n  local f: Field = Field()\n  f.onChanged = fn(n: integer)\n    print(n)\n  end\n  return\nend\n"
        ),
        "(fn(string) -> nil)?",
    );
    // Wrong arity.
    rejects(
        &format!(
            "{field}fn t() -> nil\n  local f: Field = Field()\n  f.onChanged = fn(a: string, b: string)\n    print(a)\n  end\n  return\nend\n"
        ),
        "(fn(string) -> nil)?",
    );
    // Wrong return type.
    rejects(
        &format!(
            "{field}fn t() -> nil\n  local f: Field = Field()\n  f.onChanged = fn(s: string) -> integer\n    return 1\n  end\n  return\nend\n"
        ),
        "(fn(string) -> nil)?",
    );
    // And the matching one still passes, with the parameter type supplied by
    // the slot rather than written out.
    accepts(&format!(
        "{field}fn t() -> nil\n  local f: Field = Field()\n  f.onChanged = s => print(s)\n  return\nend\n"
    ));
}

/// A lambda that declares `-> T` must actually return a `T`. The declaration
/// used to be checked against the target's signature but never against the
/// body, so the annotation guaranteed nothing about what came back.
#[test]
fn rejects_lambda_body_violating_its_own_return_type() {
    rejects(
        "\
fn apply(f: fn(integer) -> integer) -> integer
  return f(1)
end

fn t() -> nil
  apply(fn(n) -> integer
    return \"nope\"
  end)
  return
end
",
        "return",
    );
}

/// Same hole through the trailing-block spelling — it is the same tree, so it
/// must produce the same error.
#[test]
fn rejects_trailing_block_body_violating_its_own_return_type() {
    rejects(
        "\
fn apply(f: fn(integer) -> integer) -> integer
  return f(1)
end

fn t() -> nil
  apply() do (n) -> integer
    return \"nope\"
  end
  return
end
",
        "return",
    );
}

/// With no target type to check against, the lambda's own annotation is still
/// the contract its body has to meet.
#[test]
fn rejects_untargeted_lambda_body_violating_its_own_return_type() {
    rejects(
        &in_fn("  local f = fn(n: integer) -> integer\n    return \"nope\"\n  end"),
        "return",
    );
}

/// A lambda that omits its return type still inherits the target's, so the
/// pre-existing inference path is untouched.
#[test]
fn rejects_lambda_body_violating_the_targets_return_type() {
    rejects(
        "\
fn apply(f: fn(integer) -> integer) -> integer
  return f(1)
end

fn t() -> nil
  apply(fn(n)
    return \"nope\"
  end)
  return
end
",
        "return",
    );
}

/// The honest cases keep passing: a declared return type that the body meets,
/// through both spellings.
#[test]
fn accepts_lambda_and_trailing_block_meeting_their_return_type() {
    accepts(
        "\
fn apply(f: fn(integer) -> integer) -> integer
  return f(1)
end

fn t() -> nil
  apply(fn(n) -> integer
    return n * 2
  end)
  apply() do (n) -> integer
    return n * 3
  end
  return
end
",
    );
}

/// A trailing block binds to the callee's last **function-typed** parameter,
/// not to the last parameter outright. `MenuItem`'s callback is followed by a
/// `boolean`, and binding the block there reported the block as a `boolean`
/// mismatch — for a call that is perfectly well-formed.
#[test]
fn accepts_a_trailing_block_when_a_non_callback_parameter_follows_it() {
    accepts(
        "\
class MenuItem
  label: string
  onSelected: fn() -> nil
  enabled: boolean

  fn init(label: string = \"\", onSelected: fn() -> nil = () => nil, enabled: boolean = true)
    self.label = label
    self.onSelected = onSelected
    self.enabled = enabled
  end
end

fn t() -> nil
  local a: MenuItem = MenuItem(\"Open\") do
    print(\"open\")
  end
  return
end
",
    );
}

/// Same call written with the lambda inside the parentheses — the same tree,
/// so it must resolve to the same slot.
#[test]
fn accepts_a_paren_form_callback_when_a_non_callback_parameter_follows_it() {
    accepts(
        "\
class MenuItem
  onSelected: fn() -> nil
  enabled: boolean

  fn init(label: string = \"\", onSelected: fn() -> nil = () => nil, enabled: boolean = true)
    self.onSelected = onSelected
    self.enabled = enabled
  end
end

fn t() -> nil
  local a: MenuItem = MenuItem(label: \"Open\", fn()
    print(\"open\")
  end)
  return
end
",
    );
}

/// The callback slot has to be *free*. Here a positional argument already
/// filled it, so the block falls through to the last parameter and the
/// mismatch is reported rather than silently absorbed.
#[test]
fn rejects_a_trailing_block_when_the_callback_slot_is_already_taken() {
    rejects(
        "\
class MenuItem
  fn init(label: string = \"\", onSelected: fn() -> nil = () => nil, enabled: boolean = true)
  end
end

fn t() -> nil
  local a: MenuItem = MenuItem(\"Open\", () => nil) do
    print(\"open\")
  end
  return
end
",
        "boolean",
    );
}

/// An expression-bodied lambda was always checked against the return type its
/// target supplies; guard against a regression from the block-body fix.
#[test]
fn rejects_arrow_lambda_violating_its_return_type() {
    rejects(
        &in_fn("  local f: fn(integer) -> integer = n => \"nope\""),
        "integer",
    );
}

// ── Compound assignment ──────────────────────────────────────────────────
//
// `a op= b` is typed as `a = a op b`: the operator's own operand rules
// apply, and the *result* is what the target's declared type must accept.

#[test]
fn compound_assignment_accepts_matching_types() {
    accepts("local n: integer = 1\nn += 2");
    accepts("local f: float = 1.0\nf *= 2.0");
    accepts("local s: string = \"a\"\ns ..= \"b\"");
    accepts("local n: integer = 2\nn ^= 3");
}

#[test]
fn compound_assignment_enforces_operand_rules() {
    rejects("local s: string = \"a\"\ns += 1", "`+`");
    rejects("local n: integer = 1\nn *= \"x\"", "`*`");
}

#[test]
fn compound_assignment_does_not_promote_numeric_kinds() {
    // Same rule as `n = n / 2.0`: Saule never mixes `integer` and `float`.
    rejects("local n: integer = 1\nn /= 2.0", "integer");
    rejects("local f: float = 1.0\nf += 1", "float");
}

#[test]
fn compound_assignment_checks_the_result_against_the_target_type() {
    // `..` on an integer is legal, but the `string` result is not
    // assignable back into an `integer` binding.
    rejects("local n: integer = 1\nn ..= \"x\"", "integer");
}

#[test]
fn compound_assignment_enforces_declared_field_types() {
    rejects(
        r#"
        class C
            label: string
            fn init()
                self.label = "a"
            end
        end
        local c: C = C()
        c.label += 5
        "#,
        "`+`",
    );
}

#[test]
fn compound_assignment_enforces_table_element_types() {
    rejects("local t: table<string> = {\"a\"}\nt[1] += 1", "`+`");
    accepts("local t: table<integer> = {1}\nt[1] += 1");
}

#[test]
fn compound_assignment_allows_operator_overloads() {
    accepts(
        r#"
        class Vec implements OpAdd<Vec, Vec>
            x: integer
            fn init(x: integer)
                self.x = x
            end
            fn add(other: Vec) -> Vec
                return Vec(self.x + other.x)
            end
        end
        local v: Vec = Vec(1)
        v += Vec(2)
        "#,
    );
}

// ── Bitwise operators ────────────────────────────────────────────────────

#[test]
fn bitwise_operators_accept_integers() {
    accepts(
        r#"
        local a: integer = 0b1100
        local b: integer = 0b1010
        local band: integer = a & b
        local bor: integer = a | b
        local bxor: integer = a ~ b
        local shl: integer = a << 2
        local shr: integer = a >> 2
        local bnot: integer = ~a
        "#,
    );
}

#[test]
fn bitwise_operators_reject_floats() {
    // Stricter than Lua 5.3, which converts a float with no fractional
    // part. Saule never mixes the two numeric kinds implicitly, and a bit
    // pattern is a property only an `integer` has.
    rejects("local f: float = 6.0\nlocal x: integer = f & 1", "`&`");
    rejects("local f: float = 6.0\nlocal x: integer = f | 1", "`|`");
    rejects("local f: float = 6.0\nlocal x: integer = f ~ 1", "`~`");
    rejects("local f: float = 6.0\nlocal x: integer = 1 << f", "`<<`");
    rejects("local f: float = 6.0\nlocal x: integer = 1 >> f", "`>>`");
    // Unary `~f` is deliberately absent: the checker validates operand
    // *kinds* for binary operators only — `-s` on a string is a runtime
    // error too — so `~` on a float is caught by the interpreter. See
    // `bitwise_complement_rejects_a_float` in the interpreter suite.
}

#[test]
fn bitwise_operators_reject_strings() {
    rejects("local s: string = \"x\"\nlocal n: integer = s & 1", "`&`");
    rejects("local s: string = \"x\"\nlocal n: integer = 1 << s", "`<<`");
}

#[test]
fn bitwise_result_is_an_integer_whatever_the_shift_count() {
    // The result follows the operator, not the operands — unlike
    // arithmetic, where `float + float` is a `float`.
    accepts("local n: integer = 1 << 3");
    rejects("local f: float = 1 << 3", "float");
    rejects("local s: string = 8 >> 1", "string");
}

#[test]
fn bitwise_compound_assignment_enforces_the_same_rules() {
    accepts("local n: integer = 1\nn &= 3\nn |= 4\nn <<= 2\nn >>= 1");
    rejects("local f: float = 1.0\nf &= 3", "`&`");
    rejects("local s: string = \"a\"\ns <<= 1", "`<<`");
}

#[test]
fn bitwise_operators_allow_operator_overloads() {
    accepts(
        r#"
        class Mask implements OpBAnd<Mask, Mask>, OpBOr<Mask, Mask>, OpBNot<Mask>
            bits: integer
            fn init(bits: integer)
                self.bits = bits
            end
            fn band(other: Mask) -> Mask
                return Mask(self.bits & other.bits)
            end
            fn bor(other: Mask) -> Mask
                return Mask(self.bits | other.bits)
            end
            fn bnot() -> Mask
                return Mask(~self.bits)
            end
        end
        local m: Mask = Mask(0b1100) & Mask(0b1010)
        local n: Mask = m | Mask(1)
        local o: Mask = ~n
        "#,
    );
}

#[test]
fn a_class_without_the_contract_cannot_be_shifted() {
    rejects(
        r#"
        class Mask
            bits: integer
            fn init(bits: integer)
                self.bits = bits
            end
        end
        local m: Mask = Mask(1)
        local n: Mask = m << 2
        "#,
        "`<<`",
    );
}

// ── OpIndex / OpNewIndex / Assignable ─────────────────────────────────────────

/// A `Str` wrapping a `string`, exposing only what it declares itself.
///
/// `string` is a type and has no members; `String` is a separate class of
/// static functions. A wrapper writes the methods it wants to expose.
fn with_str(body: &str) -> String {
    format!(
        r#"
        class Str implements Assignable<string>
            str: string
            fn init(str: string)
                self.str = str
            end
            static fn of(s: string) -> Str return Str(s) end
            fn value() -> string return self.str end
        end
        {body}
        "#
    )
}

#[test]
fn op_index_types_the_element_from_its_own_method() {
    accepts(
        r#"
        class Cfg implements OpIndex<string, integer>
            fn index(key: string) -> integer return 1 end
        end
        local c: Cfg = Cfg()
        local n: integer = c["a"]
        "#,
    );
    rejects(
        r#"
        class Cfg implements OpIndex<string, integer>
            fn index(key: string) -> integer return 1 end
        end
        local c: Cfg = Cfg()
        local s: string = c["a"]
        "#,
        "integer",
    );
}

#[test]
fn op_index_checks_the_key_type() {
    rejects(
        r#"
        class Cfg implements OpIndex<string, integer>
            fn index(key: string) -> integer return 1 end
        end
        local c: Cfg = Cfg()
        local n: integer = c[42]
        "#,
        "Cfg.index",
    );
}

#[test]
fn indexing_a_class_without_op_index_is_rejected() {
    rejects(
        r#"
        class Plain
            n: integer
            fn init()
                self.n = 1
            end
        end
        local p: Plain = Plain()
        local x: any = p["k"]
        "#,
        "`[]`",
    );
}

#[test]
fn assignable_applies_at_an_annotated_binding() {
    accepts(&with_str("local s: Str = \"hello\""));
    // …and to a nullable slot, which names the same target for a non-nil
    // value.
    accepts(&with_str("local s: Str? = \"hello\""));
}

#[test]
fn assignable_applies_to_a_function_parameter() {
    accepts(&with_str(
        "fn take(s: Str) -> string return s.value() end\nlocal out: string = take(\"hi\")",
    ));
}

#[test]
fn assignable_does_not_leak_to_sites_that_never_convert() {
    // The soundness boundary. The interpreter converts only at annotated
    // bindings and parameters, so relaxing anywhere else would typecheck a
    // value that is never built — leaving a raw `string` where a `Str` is
    // expected. Each of these must stay rejected.
    rejects(&with_str("local all: table<Str> = {\"a\"}"), "Str");
    rejects(&with_str("local s: Str = \"a\"\ns = \"b\""), "Str");
    rejects(
        r#"
        class Str implements Assignable<string>
            str: string
            fn init(str: string)
                self.str = str
            end
            static fn of(s: string) -> Str return Str(s) end
        end
        class Box
            held: Str
            fn init()
                self.held = Str("x")
            end
            fn set() self.held = "raw" end
        end
        "#,
        "Str",
    );
}

#[test]
fn assignable_needs_a_static_method() {
    // An *instance* `of` is a different thing and must not silently
    // become a conversion — the contract is explicitly static.
    rejects(
        r#"
        class Str implements Assignable<string>
            str: string
            fn init(str: string)
                self.str = str
            end
            fn of(s: string) -> Str return Str(s) end
        end
        local s: Str = "hello"
        "#,
        "Str",
    );
}

// ── Cast resolution ─────────────────────────────────────────────────────

/// Collect the [`CastKind`] of every `as` in `src`, in source order, after
/// running the resolving check.
fn cast_kinds(src: &str) -> Vec<saule_ast::CastKind> {
    let mut module = parse(src);
    let _ = saule_semantic::analyze(&module);
    let _ = saule_typeck::check_and_resolve(&mut module);

    let mut kinds = Vec::new();
    saule_ast::visit_exprs(&module, &mut |e| {
        if let saule_ast::Expr::Cast { kind, .. } = &e.value {
            kinds.push(*kind);
        }
    });
    kinds
}

/// The stamping pass is what carries the checker's decision to the two
/// engines. A cast it misses runs as the type test, which is silently the
/// wrong answer for a conversion — so "every cast got a kind" is the
/// property worth pinning, not just the kinds themselves.
#[test]
fn every_cast_is_stamped_with_the_reading_the_checker_chose() {
    use saule_ast::CastKind::{Checked, Convert};

    let kinds = cast_kinds(&in_fn(
        "  local a: any = 1\n\
        \x20 local w = a as integer\n\
        \x20 local x = 10.5 as integer\n\
        \x20 local y = \"42\" as float\n\
        \x20 local z = true as string",
    ));
    assert_eq!(kinds, vec![Checked, Convert, Convert, Convert]);
}

/// A lambda body lives behind an `Arc`, so the resolving walk has to write
/// *through* one to reach a cast inside it. Getting this wrong leaves the
/// body unstamped and the conversion silently returning `nil`.
#[test]
fn a_cast_inside_a_lambda_body_is_stamped() {
    let kinds = cast_kinds(&in_fn("  local f = (n: float) => n as integer"));
    assert_eq!(kinds, vec![saule_ast::CastKind::Convert]);
}

/// Resolution must not disturb the numbering: the type table and the
/// binding table are both keyed by `NodeId`, and the bytecode compiler
/// reads all three together.
#[test]
fn resolving_leaves_node_ids_alone() {
    let src = in_fn("  local a: any = 1\n  local n = a as integer");
    let before = parse(&src);
    let mut after = parse(&src);
    let _ = saule_semantic::analyze(&after);
    let _ = saule_typeck::check_and_resolve(&mut after);

    let ids = |m: &Module| {
        let mut v = Vec::new();
        saule_ast::visit_exprs(m, &mut |e| v.push(e.id));
        v
    };
    assert_eq!(ids(&before), ids(&after));
}

// ─── generic declarations ───────────────────────────────────────────────
//
// `enum Result<T>`, `class Box<T>` and `interface Repo<T>` all carry real
// type arguments. These used to be parsed and discarded, so `Box<integer>`
// and `Box<string>` were the same type and the argument meant nothing.

const GENERIC_BOX: &str = "\
class Box<T>
  value: T
  fn init(value: T)
    self.value = value
  end
  fn get() -> T
    return self.value
  end
end
";

const RESULT: &str = "\
enum Result<T>
  Ok(value: T),
  Err(message: string)
end
";

#[test]
fn generic_class_member_takes_the_receivers_type_argument() {
    accepts(&format!(
        "{GENERIC_BOX}{}",
        in_fn("  local b: Box<integer> = Box(1)\n  local n: integer = b.get()")
    ));
}

#[test]
fn generic_class_member_rejects_the_other_instantiations_type() {
    rejects(
        &format!(
            "{GENERIC_BOX}{}",
            in_fn("  local b: Box<integer> = Box(1)\n  local s: string = b.get()")
        ),
        "cannot assign",
    );
}

/// A field declared `T` gets the same substitution a method's return does.
#[test]
fn generic_class_field_takes_the_receivers_type_argument() {
    accepts(&format!(
        "{GENERIC_BOX}{}",
        in_fn("  local b: Box<string> = Box(\"hi\")\n  local s: string = b.value")
    ));
}

/// Instantiations are distinct types. They share one declaration, but a
/// `Box<string>` in a `Box<integer>` slot is an alias through which the
/// element type could be violated.
#[test]
fn generic_arguments_are_invariant() {
    rejects(
        &format!(
            "{GENERIC_BOX}{}",
            in_fn("  local b: Box<integer> = Box(\"no\")")
        ),
        "cannot assign",
    );
}

#[test]
fn generic_class_infers_its_argument_from_the_constructor() {
    accepts(&format!(
        "{GENERIC_BOX}{}",
        in_fn("  local b = Box(1)\n  local n: integer = b.get()")
    ));
}

#[test]
fn generic_argument_count_must_match_the_declaration() {
    rejects(
        &format!(
            "{GENERIC_BOX}{}",
            in_fn("  local b: Box<integer, string> = Box(1)")
        ),
        "expects 1 type argument",
    );
}

#[test]
fn a_non_generic_declaration_takes_no_type_arguments() {
    rejects(
        &format!(
            "class Plain\n  x: integer\n  fn init(x: integer)\n    self.x = x\n  end\nend\n{}",
            in_fn("  local p: Plain<integer> = Plain(1)")
        ),
        "is not generic",
    );
}

/// The bare name means "some instantiation, unknown which", so it is
/// accepted against any of them — in both directions.
#[test]
fn a_bare_generic_name_is_compatible_with_any_instantiation() {
    accepts(&format!(
        "{GENERIC_BOX}{}",
        in_fn("  local b: Box = Box(1)\n  local c: Box<integer> = b")
    ));
}

#[test]
fn generic_enum_binds_its_payload_at_the_type_argument() {
    accepts(&format!(
        "{RESULT}{}",
        in_fn(
            "  local r: Result<integer> = Result.Ok(1)\n  \
             local n: integer = match r\n    \
             case Result.Ok(v) then v\n    \
             case Result.Err(m) then 0\n  end"
        )
    ));
}

#[test]
fn generic_enum_payload_is_not_the_other_instantiations_type() {
    rejects(
        &format!(
            "{RESULT}{}",
            in_fn(
                "  local r: Result<integer> = Result.Ok(1)\n  \
                 local s: string = match r\n    \
                 case Result.Ok(v) then v\n    \
                 case Result.Err(m) then m\n  end"
            )
        ),
        "incompatible types",
    );
}

/// `Err` says nothing about `T`, so the construction cannot contradict the
/// annotation — and the annotation is what supplies the instantiation.
#[test]
fn a_variant_that_pins_nothing_down_fits_any_instantiation() {
    accepts(&format!(
        "{RESULT}{}",
        in_fn("  local r: Result<integer> = Result.Err(\"boom\")")
    ));
}

#[test]
fn generic_enum_still_requires_exhaustive_arms() {
    rejects(
        &format!(
            "{RESULT}{}",
            in_fn(
                "  local r: Result<integer> = Result.Ok(1)\n  \
                 local n: integer = match r\n    \
                 case Result.Ok(v) then v\n  end"
            )
        ),
        "non-exhaustive",
    );
}

/// Two parameters bind independently, from the positions they appear in.
#[test]
fn multiple_type_parameters_bind_independently() {
    accepts(&format!(
        "class Pair<A, B>\n  left: A\n  right: B\n  \
         fn init(left: A, right: B)\n    self.left = left\n    self.right = right\n  end\n  \
         fn first() -> A\n    return self.left\n  end\nend\n{}",
        in_fn("  local p = Pair(1, \"x\")\n  local n: integer = p.first()")
    ));
}

/// A type parameter is in scope for the declaration's own members — without
/// that, `class Box<T>` fails on its own field.
#[test]
fn a_type_parameter_is_in_scope_for_its_declarations_members() {
    accepts(GENERIC_BOX);
}

#[test]
fn a_generic_interface_is_implemented_at_a_concrete_instantiation() {
    accepts(
        "interface Repo<T>\n  fn find(id: integer) -> T?\nend\n\
         class IntRepo implements Repo<integer>\n  \
         local items: table<integer>\n  \
         fn init()\n    self.items = {}\n  end\n  \
         fn find(id: integer) -> integer?\n    return self.items[id]\n  end\nend\n",
    );
}

// ── §Unknown type names ─────────────────────────────────────────────────

/// An annotation naming a type that isn't there is the whole point of the
/// annotation failing: nothing declares it, so nothing can be checked
/// against it, and every later use of the binding was silently unconstrained.
mod unknown_types {
    use super::*;

    /// The shape that started this: a type declared in a sibling module and
    /// used without the `import` that brings it into scope.
    #[test]
    fn an_unimported_type_is_rejected() {
        rejects("local blocks: table<Block> = {}\n", "Block");
    }

    /// Every position an annotation can occupy, not just the ones that
    /// happened to trip an assignment mismatch on the way past.
    #[test]
    fn every_annotation_position_is_checked() {
        rejects("local a: Nope = 1\n", "Nope");
        rejects("fn f(x: Nope) end\n", "Nope");
        rejects("fn g() -> Nope\n  return 1\nend\n", "Nope");
        rejects("class C\n  field: Nope\nend\n", "Nope");
        rejects("local h: Nope? = nil\n", "Nope");
        rejects("local t: table<string, Nope> = {}\n", "Nope");
        rejects("local fnv: fn(Nope) -> nil = fn(x: any) end\n", "Nope");
        rejects("fn k(cb: fn() -> Nope) end\n", "Nope");
    }

    /// Declared types resolve — including the ones a class or enum brings.
    #[test]
    fn declared_types_are_accepted() {
        accepts("class Thing end\nlocal t: Thing? = nil\n");
        accepts("enum Colour Red, Green end\nlocal c: Colour? = nil\n");
        accepts("interface Shape\n  fn area() -> integer\nend\nfn f(s: Shape) end\n");
        accepts("class Box\nend\nlocal b: table<Box> = {}\n");
    }

    /// A type parameter is a real type inside the declaration that binds it
    /// — in the signature as much as in the body.
    #[test]
    fn type_parameters_are_not_unknown() {
        accepts("fn id<T>(v: T) -> T\n  return v\nend\n");
        accepts("fn wrap<T>(x: T) -> table<T>\n  local out: table<T> = {}\n  return out\nend\n");
        accepts("class Box<T>\n  item: T\n  fn init(item: T)\n    self.item = item\n  end\nend\n");
        accepts("fn hof<T>(f: fn(T) -> T) end\n");
        accepts("enum Result<T> Ok(value: T), Err end\n");
        accepts("class Holder<T>\n  fn map<U>(f: fn(T) -> U) -> U?\n    return nil\n  end\nend\n");
    }

    /// `self` is the parser's placeholder for an explicit `self` parameter,
    /// not a name anything declares.
    #[test]
    fn an_explicit_self_parameter_is_not_unknown() {
        accepts("class P\n  fn greet(self) -> string\n    return \"hi\"\n  end\nend\n");
    }

    /// The two names that look like types and aren't keep their own, more
    /// useful, diagnostics rather than being lumped in as unknown.
    #[test]
    fn the_non_types_keep_their_own_message() {
        rejects("local n: number = 1\n", "`number` is not a type");
        rejects("local f: function = 1\n", "`function` is not a type");
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Inferred return types
// ──────────────────────────────────────────────────────────────────────────────

/// A method that declares no return type is typed from its body, and that
/// type is a guarantee at the call site like any written one.
#[test]
fn rejects_a_call_site_that_disagrees_with_an_inferred_return_type() {
    rejects(
        "\
class Counter
  n: integer

  fn init(n: integer)
    self.n = n
  end

  fn get()
    return self.n
  end
end

fn go(c: Counter)
  local s: string = c.get()
end
",
        "string",
    );
}

/// The same type is accepted, so the inference is a real type and not just
/// a blanket rejection.
#[test]
fn accepts_a_call_site_that_agrees_with_an_inferred_return_type() {
    accepts(
        "\
class Counter
  n: integer

  fn init(n: integer)
    self.n = n
  end

  fn get()
    return self.n
  end
end

fn go(c: Counter)
  local n: integer = c.get()
end
",
    );
}

/// A body that can fall off the end also hands back nil, so the inferred
/// type is nullable and a non-nullable binding must reject it.
#[test]
fn rejects_a_non_nullable_binding_of_a_fall_through_body() {
    rejects(
        "\
class Finder
  fn first(ok: boolean)
    if ok then
      return 1
    end
  end
end

fn go(f: Finder)
  local n: integer = f.first(true)
end
",
        "integer",
    );
}

/// Returns that disagree infer nothing, so the call site is left exactly
/// as it was before this pass existed: a call whose type can't be
/// determined, reported as such rather than as a mismatch against a type
/// the inference made up.
#[test]
fn a_function_whose_returns_disagree_is_left_undetermined() {
    rejects(
        "\
class Odd
  fn pick(flag: boolean)
    if flag then
      return 1
    else
      return 'one'
    end
  end
end

fn go(o: Odd)
  local s: string = o.pick(true)
end
",
        "cannot determine the type",
    );
}

/// `recv?.method()` is typed by the method it reaches, with the chain's
/// own nullability on top. Before this the call inferred as "no type",
/// which meant nothing downstream of a safe call was checked at all.
#[test]
fn a_safe_call_is_typed_by_the_method_it_reaches() {
    accepts(
        "\
class Box
  fn name() -> string
    return \"b\"
  end
end

fn go(b: Box?)
  local n: string? = b?.name()
end
",
    );
}

/// The other half of that: the `?` is not decoration. A safe call can
/// yield nil however total the method is, so its result does not satisfy
/// a non-nullable annotation.
#[test]
fn rejects_a_safe_call_assigned_to_a_non_nullable() {
    rejects(
        "\
class Box
  fn name() -> string
    return \"b\"
  end
end

fn go(b: Box?)
  local n: string = b?.name()
end
",
        "string",
    );
}

/// A safe call checks its arguments the way a plain one does. Before this,
/// the `Call` arm only inferred the `SafeMember` receiver, so nothing
/// compared `"no"` with the declared `integer` and the program reached the
/// VM, which trapped inside the method.
#[test]
fn rejects_a_wrong_argument_to_a_safe_method_call() {
    rejects(
        "\
class G
  fn twice(n: integer) -> integer
    return n * 2
  end
end

fn go(g: G?)
  local n: integer? = g?.twice(\"no\")
end
",
        "string",
    );
}

/// The control for the above: the declared type is accepted, so the new
/// check rejects the wrong argument and not the safe call itself.
#[test]
fn accepts_the_declared_argument_type_in_a_safe_method_call() {
    accepts(
        "\
class G
  fn twice(n: integer) -> integer
    return n * 2
  end
end

fn go(g: G?)
  local n: integer? = g?.twice(2)
end
",
    );
}

/// A top-level `fn` is inferred the same way, and an unannotated one whose
/// body returns a constructor call really does produce that class.
#[test]
fn rejects_a_call_site_that_disagrees_with_an_inferred_free_function() {
    rejects(
        "\
class Doc
  fn init()
  end
end

fn make()
  return Doc()
end

fn go()
  local n: integer = make()
end
",
        "integer",
    );
}

// ── `byte`: an integer restricted to 0..=255 ───────────────────────────────

#[test]
fn a_byte_literal_in_range_needs_no_cast() {
    // The range is visible at the literal, so the checker can see it fits.
    accepts("local b: byte = 200");
    accepts("local lo: byte = 0");
    accepts("local hi: byte = 255");
}

#[test]
fn a_byte_literal_out_of_range_is_rejected_at_the_literal() {
    rejects("local b: byte = 256", "byte");
    rejects("local b: byte = 300", "byte");
    rejects("local b: byte = -1", "byte");
}

#[test]
fn a_byte_widens_into_an_integer_but_not_the_reverse() {
    // Widening is free: a `byte` already *is* an `integer` at run time.
    accepts("local b: byte = 7\nlocal n: integer = b");
    accepts("local b: byte = 7\nlocal n: integer? = b");
    // Narrowing is the direction that can fail, so it needs the cast.
    rejects("local n: integer = someLength()\nlocal b: byte = n", "byte");
}

#[test]
fn narrowing_to_byte_goes_through_a_checked_cast() {
    // `as byte` is fallible, so its result is `byte?` and has to be treated
    // as one — assigning it to a bare `byte` is the nullable error.
    accepts("local n: integer = 7\nlocal b: byte? = n as byte");
    rejects("local n: integer = 7\nlocal b: byte = n as byte", "byte");
    accepts("local f: float = 7.9\nlocal b: byte? = f as byte");
}

#[test]
fn a_byte_is_numeric_and_its_arithmetic_widens() {
    // Every numeric operator applies, because a byte is an integer.
    accepts("local b: byte = 7\nlocal s: string = \"n=\" .. b");
    accepts("local b: byte = 7\nlocal m: integer = b & 0x0f");
    // But the result is `integer`: `200 + 100` is not a byte, and a result
    // that stayed `byte` would be a lie.
    accepts("local b: byte = 200\nlocal sum: integer = b + 100");
    rejects("local b: byte = 200\nlocal sum: byte = b + 100", "byte");
    accepts("local b: byte = 200\nlocal neg: integer = -b");
}

#[test]
fn byte_mixes_with_integer_but_not_with_float() {
    // `byte` counts as `integer` for the mixed-kind rule, so this is fine…
    accepts("local b: byte = 7\nlocal n: integer = 1\nlocal s: integer = b + n");
    // …and mixing with a `float` is the error it is for any integer.
    rejects(
        "local b: byte = 7\nlocal f: float = 1.5\nlocal s: float = b + f",
        "",
    );
}

#[test]
fn the_array_sugar_applies_to_byte() {
    // `byte[]` is `table<integer, byte>`, interchangeably.
    accepts("local a: byte[] = {}\nlocal b: table<integer, byte> = a");
    accepts("local a: table<byte> = {}\nlocal b: byte[] = a");
}

#[test]
fn a_byte_parameter_takes_a_literal_in_range() {
    // The reason the type is worth having: a `byte` parameter is checked at
    // the call, so the callee never re-validates what it was handed.
    let decl = "\
class Dev
    static fn write(b: byte) -> integer
        return b
    end
end
";
    accepts(&format!("{decl}local n: integer = Dev.write(200)"));
    accepts(&format!("{decl}local n: integer = Dev.write(0)"));
    accepts(&format!("{decl}local n: integer = Dev.write(255)"));
    // Out of range is caught at the call site, not at run time.
    rejects(&format!("{decl}local n: integer = Dev.write(256)"), "byte");
    rejects(&format!("{decl}local n: integer = Dev.write(-1)"), "byte");
    // And a computed integer has to narrow explicitly.
    rejects(
        &format!("{decl}local x: integer = 7\nlocal n: integer = Dev.write(x)"),
        "byte",
    );
    // A `byte` variable is of course fine.
    accepts(&format!(
        "{decl}local b: byte = 9\nlocal n: integer = Dev.write(b)"
    ));
}

#[test]
fn a_nullable_byte_parameter_takes_a_literal_too() {
    // The `?` is about absence, not range, so it does not change the
    // reading of a literal that fits.
    let decl = "\
class Dev
    static fn maybe(b: byte?) -> integer
        return b ?? 0
    end
end
";
    accepts(&format!("{decl}local n: integer = Dev.maybe(200)"));
    accepts(&format!("{decl}local n: integer = Dev.maybe(nil)"));
    rejects(&format!("{decl}local n: integer = Dev.maybe(300)"), "byte");
}

#[test]
fn byte_literals_fill_a_byte_table_literal() {
    // An element fills a declared slot the same way an argument does.
    accepts("local bs: byte[] = {1, 2, 255}");
    rejects("local bs: byte[] = {1, 300}", "byte");
    accepts("local bs: table<integer, byte> = {0}");
}

// ─── `type` aliases ─────────────────────────────────────────────────────
//
// An alias is the type it stands for, in both directions and everywhere a
// type is read. These pin that the checker cannot tell the two apart.

#[test]
fn an_alias_and_its_type_are_interchangeable() {
    let decl = "type Id = integer\n";
    accepts(&format!("{decl}local a: Id = 1\nlocal b: integer = a\nlocal c: Id = b\n"));
    accepts(&format!("{decl}fn next(i: Id) -> Id\n  return i + 1\nend\nlocal n: integer = next(41)\n"));
    rejects(&format!("{decl}local a: Id = \"one\"\n"), "integer");
    rejects(&format!("{decl}local a: Id = 1.5\n"), "integer");
}

/// Two aliases of one type are that one type: nothing nominal is added.
#[test]
fn two_aliases_of_one_type_are_the_same_type() {
    accepts(
        "type Metres = float\ntype Seconds = float\n\
         local d: Metres = 3.0\nlocal t: Seconds = d\nlocal speed: float = d / t\n",
    );
}

#[test]
fn a_mismatch_names_the_type_behind_the_alias() {
    rejects("type Id = integer\nlocal a: Id = \"x\"\n", "`integer`");
    rejects(
        "type Handler = fn(string) -> nil\nlocal h: Handler = 3\n",
        "fn(string) -> nil",
    );
}

#[test]
fn a_function_alias_is_callable_and_checked() {
    let decl = "type Predicate = fn(integer) -> boolean\n\
                fn test(p: Predicate, n: integer) -> boolean\n  return p(n)\nend\n";
    accepts(&format!(
        "{decl}local even: Predicate = fn(n: integer) -> boolean\n  return n % 2 == 0\nend\n\
         local yes: boolean = test(even, 4)\n"
    ));
    // The argument is checked against what the alias stands for…
    rejects(
        &format!("{decl}local r = test(fn(s: string) -> boolean\n  return true\nend, 4)\n"),
        "argument 1",
    );
    // …and so is the result, and a call through a value of the alias type.
    rejects(
        &format!("{decl}local p: Predicate = fn(n: integer) -> boolean\n  return true\nend\nlocal s: string = p(1)\n"),
        "string",
    );
    rejects(
        &format!("{decl}local p: Predicate = fn(n: integer) -> boolean\n  return true\nend\nlocal b = p(\"one\")\n"),
        "integer",
    );
}

#[test]
fn a_lambda_is_checked_against_a_function_alias() {
    let decl = "type Mapper = fn(integer) -> string\n";
    rejects(
        &format!("{decl}local m: Mapper = fn(n: integer) -> integer\n  return n\nend\n"),
        "fn(integer) -> string",
    );
    rejects(
        &format!("{decl}local m: Mapper = fn(n: integer, extra: integer) -> string\n  return \"\"\nend\n"),
        "fn(integer) -> string",
    );
}

#[test]
fn a_table_alias_checks_its_elements() {
    let decl = "type Names = table<string>\ntype Scores = table<string, integer>\n";
    accepts(&format!("{decl}local n: Names = {{\"a\", \"b\"}}\nlocal first: string? = n[1]\n"));
    accepts(&format!("{decl}local s: Scores = {{ann: 3}}\nlocal a: integer? = s[\"ann\"]\n"));
    rejects(&format!("{decl}local n: Names = {{1, 2}}\n"), "string");
    rejects(&format!("{decl}local s: Scores = {{ann: \"three\"}}\n"), "integer");
    rejects(
        &format!("{decl}local s: Scores = {{}}\nlocal a: string? = s[\"ann\"]\n"),
        "integer",
    );
}

#[test]
fn a_nullable_alias_has_to_be_narrowed() {
    let decl = "type MaybeName = string?\n";
    accepts(&format!("{decl}local n: MaybeName = nil\nlocal m: MaybeName = \"x\"\n"));
    rejects(&format!("{decl}local n: MaybeName = nil\nlocal s: string = n\n"), "string");
    accepts(&format!("{decl}local n: MaybeName = nil\nlocal s: string = n ?? \"none\"\n"));
    accepts(&format!(
        "{decl}fn len(n: MaybeName) -> integer\n  if n != nil then\n    return #n\n  end\n  return 0\nend\n"
    ));
}

#[test]
fn a_generic_alias_is_checked_with_its_arguments() {
    let decl = "type Pair<A, B> = table<A, B>\ntype Maybe<T> = T?\ntype Check<T> = fn(T) -> boolean\n";
    accepts(&format!("{decl}local p: Pair<string, integer> = {{a: 1}}\n"));
    rejects(&format!("{decl}local p: Pair<string, integer> = {{a: \"one\"}}\n"), "integer");
    accepts(&format!("{decl}local m: Maybe<integer> = nil\nlocal n: Maybe<integer> = 3\n"));
    rejects(&format!("{decl}local m: Maybe<integer> = \"x\"\n"), "integer");
    accepts(&format!(
        "{decl}local c: Check<string> = fn(s: string) -> boolean\n  return #s > 0\nend\nlocal ok: boolean = c(\"a\")\n"
    ));
    rejects(
        &format!("{decl}local c: Check<string> = fn(n: integer) -> boolean\n  return true\nend\n"),
        "fn(string) -> boolean",
    );
}

/// An alias applied to a function's own type parameter takes part in
/// inference like the type it stands for.
#[test]
fn a_generic_alias_over_a_type_parameter_infers() {
    let decl = "type Check<T> = fn(T) -> boolean\n\
                fn count<T>(items: table<T>, want: Check<T>) -> integer\n\
                \x20 local n = 0\n\
                \x20 for item in items do\n\
                \x20   if want(item) then\n\
                \x20     n += 1\n\
                \x20   end\n\
                \x20 end\n\
                \x20 return n\n\
                end\n";
    accepts(&format!(
        "{decl}local n: integer = count({{1, 2, 3}}, fn(i: integer) -> boolean\n  return i > 1\nend)\n"
    ));
    rejects(
        &format!(
            "{decl}local n = count({{1, 2, 3}}, fn(s: string) -> boolean\n  return true\nend)\n"
        ),
        "argument 2",
    );
}

#[test]
fn an_alias_of_a_class_is_that_class() {
    let decl = "class Point\n  x: integer = 0\n  y: integer = 0\n  fn sum() -> integer\n    return self.x + self.y\n  end\nend\n\
                type Position = Point\ntype Path = table<Position>\n";
    accepts(&format!(
        "{decl}local p: Position = Point()\nlocal x: integer = p.x\nlocal s: integer = p.sum()\n"
    ));
    accepts(&format!("{decl}local path: Path = {{Point(), Point()}}\n"));
    rejects(&format!("{decl}local p: Position = Point()\nlocal s: string = p.x\n"), "integer");
    rejects(&format!("{decl}local p: Position = Point()\nlocal z = p.z\n"), "z");
    rejects(&format!("{decl}local p: Position = 3\n"), "Point");
}

#[test]
fn an_alias_of_a_subclass_fits_its_parent() {
    accepts(
        "class Animal\nend\nclass Dog extends Animal\nend\n\
         type Pet = Dog\nlocal d: Pet = Dog()\nlocal a: Animal = d\n",
    );
    rejects(
        "class Animal\nend\nclass Dog extends Animal\nend\n\
         type Pet = Dog\nlocal a: Animal = Animal()\nlocal d: Pet = a\n",
        "Dog",
    );
}

#[test]
fn an_alias_of_an_interface_and_of_an_enum() {
    accepts(
        "interface Shape\n  fn area() -> float\nend\n\
         class Square implements Shape\n  fn area() -> float\n    return 4.0\n  end\nend\n\
         type Drawable = Shape\nlocal s: Drawable = Square()\nlocal a: float = s.area()\n",
    );
    accepts(
        "enum Colour\n  Red\n  Green\nend\n\
         type Paint = Colour\nlocal c: Paint = Colour.Red\n\
         local name: string = match c\n  case Colour.Red then \"red\"\n  case Colour.Green then \"green\"\nend\n",
    );
    // Exhaustiveness is still the enum's.
    rejects(
        "enum Colour\n  Red\n  Green\nend\n\
         type Paint = Colour\nlocal c: Paint = Colour.Red\n\
         local name: string = match c\n  case Colour.Red then \"red\"\nend\n",
        "Green",
    );
}

#[test]
fn an_alias_types_fields_methods_and_statics() {
    let decl = "type Id = integer\ntype Handler = fn(Id) -> nil\n\
                class Registry\n\
                \x20 next: Id = 1\n\
                \x20 static count: Id = 0\n\
                \x20 handlers: table<Handler> = {}\n\
                \x20 fn add(h: Handler) -> Id\n\
                \x20   self.next += 1\n\
                \x20   return self.next\n\
                \x20 end\n\
                end\n";
    accepts(&format!(
        "{decl}local r = Registry()\nlocal id: integer = r.add(fn(i: integer) -> nil end)\nlocal n: integer = r.next\n"
    ));
    rejects(
        &format!("{decl}local r = Registry()\nlocal id = r.add(fn(s: string) -> nil end)\n"),
        "argument 1",
    );
    rejects(&format!("{decl}local r = Registry()\nlocal s: string = r.next\n"), "integer");
    rejects(&format!("{decl}local r = Registry()\nr.next = \"two\"\n"), "integer");
}

#[test]
fn an_alias_works_in_an_interface_signature() {
    let decl = "type Id = integer\n\
                interface Store\n  fn get(id: Id) -> Id?\nend\n\
                class Memory implements Store\n  fn get(id: integer) -> integer?\n    return nil\n  end\nend\n";
    accepts(&format!("{decl}local s: Store = Memory()\nlocal v: integer? = s.get(1)\n"));
    // A call through the interface answers with what the alias stands for.
    rejects(
        &format!("{decl}local s: Store = Memory()\nlocal v: string? = s.get(1)\n"),
        "integer?",
    );
}

#[test]
fn an_alias_works_in_an_enum_payload() {
    let decl = "type Id = integer\nenum Event\n  Opened(id: Id)\n  Closed\nend\n";
    accepts(&format!("{decl}local e = Event.Opened(3)\n"));
    accepts(&format!(
        "{decl}fn which(e: Event) -> integer\n  return match e\n    case Event.Opened(id) then id\n    case Event.Closed then 0\n  end\nend\n"
    ));
    // What the pattern binds is an `integer`, not a name the arms cannot
    // be compared through.
    rejects(
        &format!(
            "{decl}fn which(e: Event) -> string\n  return match e\n    case Event.Opened(id) then id\n    case Event.Closed then \"closed\"\n  end\nend\n"
        ),
        "`integer` vs `string`",
    );
}

#[test]
fn an_alias_works_as_a_cast_target() {
    let decl = "type Id = integer\ntype Names = table<string>\n";
    accepts(&format!("{decl}local v: any = 3\nlocal i: integer? = v as Id\n"));
    accepts(&format!("{decl}local v: any = {{}}\nlocal n: table<string>? = v as Names\n"));
    rejects(&format!("{decl}local v: any = 3\nlocal s: string? = v as Id\n"), "integer");
}

#[test]
fn an_alias_works_as_an_explicit_type_argument() {
    let decl = "type Id = integer\nfn first<T>(items: table<T>) -> T?\n  return items[1]\nend\n";
    accepts(&format!("{decl}local a: integer? = first<Id>({{1, 2}})\n"));
    rejects(&format!("{decl}local a: integer? = first<Id>({{\"a\"}})\n"), "integer");
}

#[test]
fn an_alias_works_in_a_loop_and_a_catch() {
    accepts(
        "type Id = integer\nfn total(ids: table<Id>) -> Id\n  local sum: Id = 0\n  for id: Id in ids do\n    sum += id\n  end\n  return sum\nend\n",
    );
    rejects(
        "type Id = integer\nfn total(ids: table<string>) -> nil\n  for id: Id in ids do\n  end\n  return\nend\n",
        "integer",
    );
    // The built-in `Error` belongs to the runtime, which this crate's tests
    // run without: an interface is the other thing a `catch` can name.
    accepts(
        "interface Oops\n  fn why() -> string\nend\ntype Failure = Oops\nfn guarded() -> nil\n  try\n  catch e: Failure\n  end\n  return\nend\n",
    );
    rejects(
        "type Failure = string\nfn guarded() -> nil\n  try\n  catch e: Failure\n  end\n  return\nend\n",
        "`catch` takes an `Error`",
    );
}

#[test]
fn an_alias_works_as_a_generic_classs_argument() {
    let decl = "type Id = integer\nclass Box<T>\n  value: T\n  fn init(value: T)\n    self.value = value\n  end\n  fn get() -> T\n    return self.value\n  end\nend\n\
                type IdBox = Box<Id>\n";
    accepts(&format!("{decl}local b: IdBox = Box(3)\nlocal v: integer = b.get()\n"));
    accepts(&format!("{decl}local b: Box<Id> = Box(3)\nlocal v: Id = b.get()\n"));
    rejects(&format!("{decl}local b: IdBox = Box(3)\nlocal v: string = b.get()\n"), "integer");
}

/// The class's parameter keeps its meaning where an alias shares its name.
#[test]
fn a_type_parameter_is_not_mistaken_for_an_alias() {
    let decl = "type Key = string\n\
                class Slot<Key>\n  held: Key\n  fn init(held: Key)\n    self.held = held\n  end\n  fn get() -> Key\n    return self.held\n  end\nend\n";
    // `Slot<integer>` holds integers: `Key` there is the parameter.
    accepts(&format!("{decl}local s: Slot<integer> = Slot(3)\nlocal v: integer = s.get()\n"));
    // Outside the class, `Key` is the alias.
    accepts(&format!("{decl}local k: Key = \"a\"\n"));
    rejects(&format!("{decl}local k: Key = 3\n"), "string");
}

#[test]
fn an_unknown_type_in_an_alias_is_reported_once_where_it_is_declared() {
    let src = "type Things = table<Thnig>\nlocal a: Things = {}\nlocal b: Things = {}\n\
               fn f(t: Things) -> Things\n  return t\nend\n";
    let errs = errors(src);
    let unknown: Vec<String> = errs
        .iter()
        .map(|e| e.to_string())
        .filter(|m| m.contains("unknown type"))
        .collect();
    assert_eq!(unknown, ["unknown type `Thnig`"], "{errs:?}");
}

/// The quiet only covers names an alias introduced: an unknown type
/// written directly is reported where it is written, as always.
#[test]
fn an_unknown_type_written_directly_is_still_reported() {
    rejects("type Id = integer\nlocal a: Missing = nil\n", "unknown type `Missing`");
    let errs = errors("type Id = integer\nlocal a: Missing = nil\nlocal b: Missing = nil\n");
    assert_eq!(
        errs.iter().filter(|e| e.to_string().contains("unknown type")).count(),
        2,
        "{errs:?}"
    );
}

#[test]
fn an_alias_has_to_stand_for_a_type() {
    rejects("type Nothing = nil\n", "nil");
    rejects("type N = number\n", "number");
    rejects("type F = function\n", "function");
    // `nil` is a result, though, and a nullable is a type.
    accepts("type Done = fn() -> nil\ntype Maybe = string?\n");
}

#[test]
fn an_aliass_own_parameters_are_types_on_its_right() {
    accepts("type Pair<A, B> = table<A, B>\ntype Fn2<A, B, R> = fn(A, B) -> R\n");
    rejects("type Pair<A> = table<A, B>\n", "unknown type `B`");
}

/// The checker is handed the tree by shared reference here, and must not
/// have rewritten it.
#[test]
fn checking_leaves_the_callers_tree_as_written() {
    let module = parse("type Id = integer\nlocal a: Id = 1\n");
    let _ = saule_semantic::analyze(&module);
    assert!(check(&module).is_empty());
    match &module.stmts[1].value {
        saule_ast::Stmt::Local {
            ty: Some(saule_ast::Type::Named(n)),
            ..
        } => assert_eq!(n, "Id"),
        other => panic!("expected the local as written, got {other:?}"),
    }
}

/// `check_and_resolve` is what an execution path calls, and what comes
/// after it reads types out of the tree: the alias has to be gone.
#[test]
fn resolving_writes_the_aliases_out_for_the_compiler() {
    let mut module = parse("type Id = integer\nlocal v: any = 1\nlocal a = v as Id\n");
    let _ = saule_semantic::analyze(&module);
    let errs = saule_typeck::check_and_resolve(&mut module);
    assert!(errs.is_empty(), "{errs:?}");
    let saule_ast::Stmt::Local { value: Some(v), .. } = &module.stmts[2].value else {
        panic!("expected a local");
    };
    match &v.value {
        saule_ast::Expr::Cast {
            ty: saule_ast::Type::Named(n),
            ..
        } => assert_eq!(n, "integer"),
        other => panic!("expected a cast to the type itself, got {other:?}"),
    }
}

// ─── `is` ───────────────────────────────────────────────────────────────

const ZOO: &str = "\
interface Named
  fn name() -> string
end
class Animal
  legs: integer = 4
end
class Dog extends Animal implements Named
  fn name() -> string
    return \"dog\"
  end
  fn bark() -> string
    return \"woof\"
  end
end
class Cat extends Animal
  lives: integer = 9
end
enum Colour
  Red
  Green
end
";

#[test]
fn a_type_test_is_a_boolean() {
    accepts("local v: any = 1\nlocal yes: boolean = v is integer\nlocal no: boolean = v is not string\n");
    rejects("local v: any = 1\nlocal n: integer = v is integer\n", "boolean");
    accepts("local v: any = 1\nif v is integer and v is not string or v is float then\nend\n");
}

#[test]
fn a_type_test_narrows_an_any() {
    accepts(&in_fn("local v: any = 1\nif v is integer then\n  local n: integer = v + 1\nend"));
    accepts(&in_fn("local v: any = 1\nif v is string then\n  local n: integer = #v\n  local s: string = v .. \"!\"\nend"));
    accepts(&in_fn("local v: any = 1\nif v is table<integer> then\n  local first: integer? = v[1]\nend"));
    // …to that type, and no other.
    rejects(
        &in_fn("local v: any = 1\nif v is string then\n  local n: integer = v\nend"),
        "string",
    );
    rejects(
        &in_fn("local v: any = 1\nif v is integer then\n  local s: string = v\nend"),
        "integer",
    );
}

#[test]
fn each_branch_of_a_chain_sees_its_own_test() {
    accepts(&in_fn(
        "local v: any = 1\n\
         if v is integer then\n  local a: integer = v\n\
         elseif v is float then\n  local b: float = v\n\
         elseif v is string then\n  local c: string = v\n\
         end",
    ));
    rejects(
        &in_fn(
            "local v: any = 1\n\
             if v is integer then\n  local a: integer = v\n\
             elseif v is float then\n  local b: integer = v\n\
             end",
        ),
        "float",
    );
}

#[test]
fn a_type_test_narrows_a_class_to_a_subclass() {
    accepts(&format!(
        "{ZOO}fn f(a: Animal) -> string\n  if a is Dog then\n    return a.bark()\n  end\n  return \"\"\nend\n"
    ));
    accepts(&format!(
        "{ZOO}fn f(a: Animal) -> integer\n  if a is Cat then\n    return a.lives\n  end\n  return a.legs\nend\n"
    ));
    // Without the test the member is not there.
    rejects(
        &format!("{ZOO}fn f(a: Animal) -> string\n  return a.bark()\nend\n"),
        "bark",
    );
    // And it is not there after the branch either.
    rejects(
        &format!(
            "{ZOO}fn f(a: Animal) -> string\n  if a is Dog then\n    return a.bark()\n  end\n  return a.bark()\nend\n"
        ),
        "bark",
    );
}

#[test]
fn a_type_test_narrows_to_an_interface() {
    accepts(&format!(
        "{ZOO}fn f(a: Animal) -> string\n  if a is Named then\n    return a.name()\n  end\n  return \"\"\nend\n"
    ));
}

/// A test for something wider takes nothing away.
#[test]
fn a_test_against_a_wider_type_keeps_the_narrower_one() {
    accepts(&format!(
        "{ZOO}fn f(d: Dog) -> string\n  if d is Animal then\n    return d.bark()\n  end\n  return \"\"\nend\n"
    ));
    accepts(&format!(
        "{ZOO}fn f(d: Dog) -> string\n  if d is Named then\n    return d.bark()\n  end\n  return \"\"\nend\n"
    ));
}

#[test]
fn a_type_test_rules_nil_out_of_a_nullable() {
    accepts("fn f(s: string?) -> string\n  if s is string then\n    return s\n  end\n  return \"\"\nend\n");
    rejects("fn f(s: string?) -> string\n  return s\nend\n", "string");
    // Testing against the nullable type itself leaves it nullable.
    rejects(
        "fn f(s: string?) -> string\n  if s is string? then\n    return s\n  end\n  return \"\"\nend\n",
        "string",
    );
    accepts(&format!(
        "{ZOO}fn f(a: Animal?) -> string\n  if a is Dog then\n    return a.bark()\n  end\n  return \"\"\nend\n"
    ));
}

#[test]
fn is_not_narrows_past_a_guard() {
    accepts("fn f(v: any) -> integer\n  if v is not integer then\n    return 0\n  end\n  return v + 1\nend\n");
    accepts(&format!(
        "{ZOO}fn f(a: Animal) -> string\n  if a is not Dog then\n    return \"\"\n  end\n  return a.bark()\nend\n"
    ));
    // Its own branch learns nothing positive.
    rejects(
        &format!(
            "{ZOO}fn f(a: Animal) -> string\n  if a is not Dog then\n    return a.bark()\n  end\n  return \"\"\nend\n"
        ),
        "bark",
    );
    // `not (v is T)` is the same guard.
    accepts("fn f(v: any) -> integer\n  if not (v is integer) then\n    return 0\n  end\n  return v + 1\nend\n");
}

#[test]
fn a_type_test_narrows_the_else_of_its_negation() {
    accepts("fn f(v: any) -> integer\n  if v is not integer then\n    return 0\n  else\n    return v + 1\n  end\nend\n");
}

#[test]
fn a_type_test_narrows_through_and() {
    accepts("fn f(v: any) -> boolean\n  return v is string and #v > 3\nend\n");
    accepts(&format!(
        "{ZOO}fn f(a: Animal, b: Animal) -> string\n  if a is Dog and b is Cat then\n    return a.bark() .. b.lives\n  end\n  return \"\"\nend\n"
    ));
}

#[test]
fn a_type_test_narrows_a_loop_condition() {
    accepts(&format!(
        "{ZOO}fn f(list: table<Animal>) -> string\n  local out = \"\"\n  local i = 1\n  local a: Animal? = list[1]\n  while a is Dog do\n    out = out .. a.bark()\n    i += 1\n    a = list[i]\n  end\n  return out\nend\n"
    ));
}

/// A write puts back what the local was declared as: the narrowing was a
/// fact about the value that was there.
#[test]
fn an_assignment_undoes_the_narrowing() {
    rejects(
        &format!(
            "{ZOO}fn f(a: Animal) -> string\n  if a is Dog then\n    a = Cat()\n    return a.bark()\n  end\n  return \"\"\nend\n"
        ),
        "bark",
    );
    // The write itself is checked against the declared type, not the
    // narrowed one.
    accepts(&format!(
        "{ZOO}fn f(a: Animal) -> integer\n  if a is Dog then\n    a = Cat()\n  end\n  return a.legs\nend\n"
    ));
}

/// Only a local is narrowed: a field could be written between the test and
/// the use by anything the branch calls.
#[test]
fn a_field_is_not_narrowed() {
    rejects(
        &format!(
            "{ZOO}class Pen\n  holds: Animal = Animal()\n  fn f() -> string\n    if self.holds is Dog then\n      return self.holds.bark()\n    end\n    return \"\"\n  end\nend\n"
        ),
        "bark",
    );
}

#[test]
fn a_test_that_can_only_say_no_is_refused() {
    rejects("local n: integer = 1\nlocal b = n is string\n", "always false");
    rejects("local n: integer = 1\nlocal b = n is float\n", "always false");
    rejects("local s: string = \"\"\nlocal b = s is table\n", "always false");
    rejects("local s: string = \"\"\nlocal b = s is not boolean\n", "always false");
    rejects(&format!("{ZOO}local d = Dog()\nlocal b = d is Cat\n"), "always false");
    rejects(&format!("{ZOO}local d = Dog()\nlocal b = d is string\n"), "always false");
    rejects(&format!("{ZOO}local d = Dog()\nlocal b = d is Colour\n"), "always false");
    rejects(&format!("{ZOO}local c = Colour.Red\nlocal b = c is Animal\n"), "always false");
    rejects("local t: table<integer> = {}\nlocal b = t is string\n", "always false");
}

/// Nothing is refused that could be true.
#[test]
fn a_test_that_could_be_true_is_allowed() {
    // Up, down, and across to an interface a subclass might implement.
    accepts(&format!("{ZOO}local d = Dog()\nlocal b = d is Animal\n"));
    accepts(&format!("{ZOO}local a: Animal = Dog()\nlocal b = a is Dog\n"));
    accepts(&format!("{ZOO}local a: Animal = Cat()\nlocal b = a is Named\n"));
    accepts(&format!("{ZOO}local n: Named = Dog()\nlocal b = n is Cat\n"));
    // Same type: always true, and harmless.
    accepts("local n: integer = 1\nlocal b = n is integer\n");
    // A nullable against its own type is the nil test.
    accepts("local s: string? = nil\nlocal b = s is string\n");
    accepts("local s: string? = nil\nlocal b = s is integer?\n");
    // Tables are told apart by their contents, which the types do not fix.
    accepts("local t: table<any> = {}\nlocal b = t is table<integer>\n");
    // A `byte` is an integer in a range.
    accepts("local n: integer = 1\nlocal b = n is byte\n");
    // And `any` says nothing.
    accepts("local v: any = 1\nlocal b = v is string\n");
}

#[test]
fn a_leading_not_is_explained() {
    use miette::Diagnostic;
    let errs = errors("local v: any = 1\nlocal b = not v is string\n");
    let help: Vec<String> = errs
        .iter()
        .filter_map(|e| e.help().map(|h| h.to_string()))
        .collect();
    assert!(
        help.iter().any(|h| h.contains("v is not T")),
        "the help should give the spelling that was meant: {help:?}"
    );
}

#[test]
fn nil_cannot_stand_after_is() {
    rejects("local v: any = 1\nlocal b = v is nil\n", "`nil` is a value, not a type");
    accepts("local v: any? = nil\nlocal b = v is string?\nlocal c = v == nil\n");
}

#[test]
fn a_type_parameter_cannot_stand_after_is() {
    rejects(
        "fn f<T>(v: any) -> boolean\n  return v is T\nend\n",
        "type parameter `T`",
    );
    rejects(
        "fn f<T>(v: any) -> boolean\n  return v is table<T>\nend\n",
        "type parameter `T`",
    );
    rejects(
        "class Box<T>\n  fn holds(v: any) -> boolean\n    return v is T\n  end\nend\n",
        "type parameter `T`",
    );
    // A value *of* the parameter's type can be tested against a real one.
    accepts("fn f<T>(v: T) -> boolean\n  return v is string\nend\n");
}

#[test]
fn the_type_after_is_has_to_exist() {
    rejects("local v: any = 1\nlocal b = v is Widget\n", "unknown type `Widget`");
    rejects("local v: any = 1\nlocal b = v is table<Widget>\n", "unknown type `Widget`");
    rejects("local v: any = 1\nlocal b = v is number\n", "number");
    rejects("local v: any = 1\nlocal b = v is function\n", "function");
}

#[test]
fn a_type_test_reads_through_an_alias() {
    let decl = "type Id = integer\ntype Label = string?\n";
    accepts(&format!(
        "{decl}fn f(v: any) -> integer\n  if v is Id then\n    return v + 1\n  end\n  return 0\nend\n"
    ));
    accepts(&format!("{decl}local v: any? = nil\nlocal b = v is Label\n"));
    rejects(&format!("{decl}local s: string = \"\"\nlocal b = s is Id\n"), "always false");
}

/// Narrowing an enum keeps its `match` exhaustive.
#[test]
fn a_type_test_narrows_to_an_enum() {
    accepts(&format!(
        "{ZOO}fn f(v: any) -> string\n  if v is Colour then\n    return match v\n      case Colour.Red then \"red\"\n      case Colour.Green then \"green\"\n    end\n  end\n  return \"\"\nend\n"
    ));
}
