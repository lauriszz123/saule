use super::*;

/// Complete at the `@` marker. Mirrors the request handler minus the
/// cross-file seeding, which needs a real workspace.
fn complete(marked: &str) -> Vec<String> {
    let offset = marked.find('@').expect("no `@` caret marker");
    let src = marked.replace('@', "");
    let (patched, prefix) = splice_sentinel(&src, offset).expect("splice");
    if let Some((keywords, detail)) = line_keywords(&src, offset) {
        return filter(keyword_items(&keywords, detail), &prefix)
            .into_iter()
            .map(|i| i.label)
            .collect();
    }
    let Some(module) = parse_tolerant(&patched, None) else {
        return Vec::new();
    };
    let _ = saule_semantic::analyze(&module);
    let Some(found) = Walk::run(&module) else {
        if Walk::in_interface_body(&module, offset - prefix.len()) {
            return filter(
                keyword_items(INTERFACE_KEYWORDS, "interface member"),
                &prefix,
            )
            .into_iter()
            .map(|i| i.label)
            .collect();
        }
        return Vec::new();
    };
    let items = match &found.ctx {
        Ctx::Member(recv, checked) => member_items(recv, checked.as_ref(), &found),
        Ctx::BaseClass { exclude } => class_items(exclude),
        Ctx::Interfaces { exclude } => interface_items(exclude),
        Ctx::TypeName => type_items(),
        Ctx::Value { stmt_start } => value_items(&found, &module, *stmt_start),
        Ctx::AfterExport => export_items(),
        Ctx::Pattern { scrutinee } => pattern_items(scrutinee.as_ref(), &found),
        Ctx::VariantName { enum_name } => enum_variants(enum_name),
        Ctx::ClassMember {
            is_static,
            is_private,
            is_const,
        } => class_member_items(*is_static, *is_private, *is_const),
        _ => Vec::new(),
    };
    filter(items, &prefix)
        .into_iter()
        .map(|i| i.label)
        .collect()
}

/// Complete at `@` and return `(label, detail)` pairs, so tests can assert on
/// the type a binding is offered with and not merely that it is offered.
fn complete_detailed(marked: &str) -> Vec<(String, Option<String>)> {
    let offset = marked.find('@').expect("no `@` caret marker");
    let src = marked.replace('@', "");
    let (patched, prefix) = splice_sentinel(&src, offset).expect("splice");
    let Some(module) = parse_tolerant(&patched, None) else {
        return Vec::new();
    };
    let _ = saule_semantic::analyze(&module);
    let Some(found) = Walk::run(&module) else {
        return Vec::new();
    };
    let items = match &found.ctx {
        Ctx::Value { stmt_start } => value_items(&found, &module, *stmt_start),
        _ => Vec::new(),
    };
    filter(items, &prefix)
        .into_iter()
        .map(|i| (i.label, i.detail))
        .collect()
}

/// Complete at `@` and return the labels in the order a client that honours
/// `sortText` puts them in — which is the order the author actually sees.
fn complete_ranked(marked: &str) -> Vec<String> {
    let offset = marked.find('@').expect("no `@` caret marker");
    let src = marked.replace('@', "");
    let (patched, prefix) = splice_sentinel(&src, offset).expect("splice");
    let Some(module) = parse_tolerant(&patched, None) else {
        return Vec::new();
    };
    let _ = saule_semantic::analyze(&module);
    let Some(found) = Walk::run(&module) else {
        return Vec::new();
    };
    let items = match &found.ctx {
        Ctx::Value { stmt_start } => value_items(&found, &module, *stmt_start),
        Ctx::Pattern { scrutinee } => pattern_items(scrutinee.as_ref(), &found),
        Ctx::VariantName { enum_name } => enum_variants(enum_name),
        _ => return Vec::new(),
    };
    let items = if found.expected.is_none() {
        case_first(items, &prefix)
    } else {
        items
    };
    let mut items = filter(items, &prefix);
    items.sort_by(|a, b| a.sort_text.cmp(&b.sort_text));
    items.into_iter().map(|i| i.label).collect()
}

/// The detail string a completion offers for `name`, or `None` when the name
/// isn't offered at all.
fn detail_of(marked: &str, name: &str) -> Option<Option<String>> {
    complete_detailed(marked)
        .into_iter()
        .find(|(l, _)| l == name)
        .map(|(_, d)| d)
}

const DECLS: &str = "\
class Entity end
class Actor extends Entity end
interface Drawable
    fn draw()
end
interface Sized
    fn size() -> integer
end
enum Colour Red, Green end
";

/// Classes and nothing else — the interfaces and the enum declared above
/// are not base classes.
#[test]
fn extends_offers_classes_only() {
    let got = complete(&format!("{DECLS}class Player extends @"));
    assert!(got.contains(&"Entity".to_string()));
    assert!(got.contains(&"Actor".to_string()));
    for absent in ["Drawable", "Sized", "Colour", "string"] {
        assert!(!got.contains(&absent.to_string()), "{absent} offered");
    }
}

#[test]
fn extends_filters_by_prefix() {
    let got = complete(&format!("{DECLS}class Player extends En@"));
    assert_eq!(got, vec!["Entity"]);
}

/// A class can extend neither itself nor one of its own descendants.
#[test]
fn extends_excludes_cycles() {
    let got = complete(&format!("{DECLS}class Entity2 extends @\nend\n"));
    assert!(got.contains(&"Actor".to_string()));

    let got = complete(&format!("{DECLS}class Entity extends @"));
    assert!(!got.contains(&"Entity".to_string()));
    assert!(!got.contains(&"Actor".to_string()), "Actor extends Entity");
}

/// Interfaces — including the built-in ones — and nothing else. The
/// classes and the enum declared above must not show up.
#[test]
fn implements_offers_interfaces_only() {
    let got = complete(&format!("{DECLS}class Player implements @"));
    assert!(got.contains(&"Drawable".to_string()));
    assert!(got.contains(&"Sized".to_string()));
    assert!(got.contains(&"Iterable".to_string()), "built-in interface");
    for absent in ["Entity", "Actor", "Colour", "string"] {
        assert!(!got.contains(&absent.to_string()), "{absent} offered");
    }
}

/// Later entries in the list drop what's already been named.
#[test]
fn implements_drops_names_already_listed() {
    let got = complete(&format!("{DECLS}class Player implements Drawable, @"));
    assert!(!got.contains(&"Drawable".to_string()));
    assert!(got.contains(&"Sized".to_string()));
}

#[test]
fn interface_extends_offers_interfaces_minus_self() {
    let got = complete(&format!("{DECLS}interface Widget extends @"));
    assert!(got.contains(&"Drawable".to_string()));
    assert!(got.contains(&"Sized".to_string()));

    let got = complete(&format!("{DECLS}interface Drawable extends @"));
    assert!(!got.contains(&"Drawable".to_string()));
    assert!(got.contains(&"Sized".to_string()));
}

/// The header still parses once the body is there.
#[test]
fn works_with_a_complete_class_body() {
    let got = complete(&format!(
        "{DECLS}class Player extends @\n    name: string\n    fn go() end\nend\n"
    ));
    assert!(got.contains(&"Entity".to_string()));
    assert!(got.contains(&"Actor".to_string()));
}

/// The header keywords themselves, before either has been typed.
#[test]
fn a_class_header_offers_extends_and_implements() {
    assert_eq!(
        complete(&format!("{DECLS}class Player @")),
        vec!["extends", "implements"]
    );
    assert_eq!(
        complete(&format!("{DECLS}class Player ext@")),
        vec!["extends"]
    );
    assert_eq!(
        complete(&format!("{DECLS}export class Player impl@")),
        vec!["implements"]
    );
    // `extends` comes first in the header, so a parent still has a place.
    assert_eq!(
        complete(&format!("{DECLS}class Player extends Entity @")),
        vec!["implements"]
    );
    // …and once `implements` is written, it does not — the header is done,
    // and what follows is the body.
    let got = complete(&format!("{DECLS}class Player implements Drawable @"));
    assert!(
        !got.iter().any(|i| i == "extends" || i == "implements"),
        "{got:?}"
    );
}

/// An interface has no `implements`.
#[test]
fn an_interface_header_offers_only_extends() {
    assert_eq!(
        complete(&format!("{DECLS}interface Shape ext@")),
        vec!["extends"]
    );
}

/// The class name itself is the author's to invent — nothing is offered
/// while it is being typed, and nothing inside a generic list either.
#[test]
fn nothing_before_the_keyword() {
    assert!(complete(&format!("{DECLS}class Play@")).is_empty());
    assert!(complete(&format!("{DECLS}class Player<T@")).is_empty());
    assert!(complete(&format!("{DECLS}-- class Player @")).is_empty());
}

/// A type position after the keyword still belongs to the tree, which knows
/// which names would close a cycle — the header check must not steal it.
#[test]
fn the_header_check_leaves_type_positions_alone() {
    let got = complete(&format!("{DECLS}class Player extends En@\nend\n"));
    assert_eq!(got, vec!["Entity"]);
    let got = complete(&format!("{DECLS}class Player implements Dr@\nend\n"));
    assert_eq!(got, vec!["Drawable"]);
}

/// A name the author is inventing gets no suggestions — offering the names
/// already in scope where a *new* one is being declared is pure noise. The
/// keyword positions added around these must not leak into them.
#[test]
fn a_declaration_name_is_never_completed() {
    // Each of these has something in scope that shares the typed prefix.
    for src in [
        "fn hop() end\nfn ho@\n",
        "class Hop end\nclass Ho@\n",
        "class Hop end\ninterface Ho@\n",
        "class Hop end\nenum Ho@\n",
        "fn hop() end\nfn f()\n    local ho@ = 1\nend\n",
        "fn hop() end\nexport ho@\n",
        "fn hop() end\nfn f(ho@)\nend\n",
        "fn hop() end\nfn f(a: integer, ho@)\nend\n",
        "fn hop() end\nfor ho@ in items do end\n",
        "fn hop() end\ntry\ncatch ho@\nend\n",
        "fn hop() end\nclass A\n    fn ho@()\n    end\nend\n",
        "fn hop() end\nclass A\n    ho@: integer\nend\n",
        "fn hop() end\ninterface A\n    fn ho@()\nend\n",
        "class Hop end\nenum Colour\n    Ho@\nend\n",
    ] {
        assert!(complete(src).is_empty(), "{src:?}: {:?}", complete(src));
    }
}

/// An interface body takes signatures and nothing else.
#[test]
fn an_interface_body_offers_fn() {
    assert_eq!(complete("interface Drawable\n    @\nend\n"), vec!["fn"]);
    assert_eq!(complete("interface Drawable\n    f@\nend\n"), vec!["fn"]);
    assert_eq!(
        complete("interface Drawable\n    fn draw()\n    @\nend\n"),
        vec!["fn"]
    );
    // Same line as the header, once the header itself is finished.
    assert_eq!(
        complete(&format!("{DECLS}interface Shape extends Drawable @\nend\n")),
        vec!["fn"]
    );
}

/// The interface fallback only answers where the tree found nothing — a
/// signature's own positions still resolve as themselves.
#[test]
fn an_interface_signature_is_not_a_member_position() {
    let got = complete(&format!("{DECLS}interface Shape\n    fn draw(c: @)\nend\n"));
    assert!(got.iter().any(|i| i == "string"), "{got:?}");
    let got = complete(&format!(
        "{DECLS}interface Shape\n    fn draw() -> @\nend\n"
    ));
    assert!(got.iter().any(|i| i == "Colour"), "{got:?}");
    // …and neither is the interface's own name.
    assert!(complete(&format!("{DECLS}interface Sh@")).is_empty());
}

/// A class body offers what can begin a member.
#[test]
fn a_class_body_offers_the_member_keywords() {
    assert_eq!(
        complete("class Player\n    @\nend\n"),
        vec!["static", "local", "const", "fn"]
    );
    assert_eq!(
        complete("class Player\n    name: string\n    f@\nend\n"),
        vec!["fn"]
    );
}

/// A modifier already written is not offered a second time, and the ones it
/// rules out go with it.
#[test]
fn a_class_member_modifier_is_not_repeated() {
    assert_eq!(
        complete("class Player\n    static @\nend\n"),
        vec!["local", "const", "fn"]
    );
    assert_eq!(
        complete("class Player\n    local @\nend\n"),
        vec!["static", "const", "fn"]
    );
    assert_eq!(
        complete("class Player\n    static local @\nend\n"),
        vec!["const", "fn"]
    );
    assert_eq!(
        complete("class Player\n    local static @\nend\n"),
        vec!["const", "fn"]
    );
}

/// After `const` only a field can follow: no `fn`, and no second `const`.
#[test]
fn a_const_member_offers_only_the_other_modifiers() {
    assert_eq!(
        complete("class Player\n    const @\nend\n"),
        vec!["static", "local"]
    );
    assert_eq!(
        complete("class Player\n    static const @\nend\n"),
        vec!["local"]
    );
    assert!(complete("class Player\n    local static const @\nend\n").is_empty());
}

/// `const` begins a statement and follows `export`.
#[test]
fn const_is_offered_where_a_declaration_begins() {
    let got = complete("@");
    assert!(got.iter().any(|i| i == "const"), "{got:?}");
    let got = complete("fn go()\n    @\nend\n");
    assert!(got.iter().any(|i| i == "const"), "{got:?}");
    let got = complete("export @");
    assert!(got.iter().any(|i| i == "const"), "{got:?}");
}

/// The member keywords stay inside the class body — a method body is
/// ordinary statement territory.
#[test]
fn a_method_body_is_not_a_member_position() {
    let got = complete("class Player\n    fn go()\n        @\n    end\nend\n");
    assert!(got.iter().any(|i| i == "local"), "{got:?}");
    assert!(got.iter().any(|i| i == "self"), "{got:?}");
    assert!(got.iter().any(|i| i == "if"), "{got:?}");
}

/// A field being named on the line *below* the header is not a header.
#[test]
fn a_field_name_is_not_a_header_position() {
    let got = complete(&format!("{DECLS}class Player\n    ext@\nend\n"));
    assert!(!got.iter().any(|i| i == "extends"), "{got:?}");
}

/// Type positions are unaffected — they still see enums and primitives.
#[test]
fn type_position_still_offers_everything() {
    let got = complete(&format!("{DECLS}class Player\n    hue: @\nend\n"));
    assert!(got.contains(&"Colour".to_string()));
    assert!(got.contains(&"string".to_string()));
    assert!(got.contains(&"Drawable".to_string()));
}

// ── Casts ───────────────────────────────────────────────────────────────────

/// A cast target is a type position: `v as <caret>` offers the names that
/// can stand there, not the values in scope.
#[test]
fn a_cast_target_offers_type_names() {
    let got = complete(&format!(
        "{DECLS}fn probe(v: any)\n    local x = v as @\nend\n"
    ));
    assert!(got.contains(&"integer".to_string()), "{got:?}");
    assert!(got.contains(&"Entity".to_string()), "{got:?}");
    assert!(got.contains(&"Colour".to_string()), "{got:?}");
    // The operand is a value, not a candidate for its own cast target.
    assert!(!got.contains(&"v".to_string()), "{got:?}");
}

/// Inside `table<...>` too — the target is walked as a whole type.
#[test]
fn a_nested_cast_target_offers_type_names() {
    let got = complete(&format!(
        "{DECLS}fn probe(v: any)\n    local x = v as table<@>\nend\n"
    ));
    assert!(got.contains(&"string".to_string()), "{got:?}");
}

/// The operand half stays a value position — a caret there used to be
/// invisible, because the walker had no arm for `Expr::Cast` at all.
#[test]
fn a_cast_operand_still_completes_values() {
    let src = "\
fn build()
  local speed = 10
  local n = spe@ as string
end
";
    let got = complete(src);
    assert!(got.iter().any(|i| i == "speed"), "{got:?}");
}

// ── Trailing blocks ─────────────────────────────────────────────────────────

const BLOCK_DECLS: &str = "\
fn each(items: table<integer>, body: fn(integer) -> nil) -> nil
    body(items[1])
end

fn repeated(times: integer, body: fn() -> nil) -> nil
    body()
end
";

/// A trailing block's own parameter is in scope inside it.
#[test]
fn completes_a_trailing_block_parameter_inside_the_block() {
    let src = format!(
        "{BLOCK_DECLS}
fn main() -> nil
    each({{1}}) do (item)
        @
    end
end
"
    );
    let got = complete(&src);
    assert!(got.contains(&"item".to_string()), "{got:?}");
}

/// The parameter is offered with the type the callee declared, not the `any`
/// an omitted annotation parses to.
#[test]
fn a_trailing_block_parameter_completes_with_its_inferred_type() {
    let src = format!(
        "{BLOCK_DECLS}
fn main() -> nil
    each({{1}}) do (item)
        @
    end
end
"
    );
    let detail = detail_of(&src, "item").expect("`item` should be offered");
    assert_eq!(
        detail.as_deref(),
        Some("parameter: integer"),
        "detail={detail:?}"
    );
}

/// Locals declared before the call are visible inside the block — a trailing
/// block body is an ordinary nested scope.
#[test]
fn completes_enclosing_locals_inside_a_trailing_block() {
    let src = format!(
        "{BLOCK_DECLS}
fn main() -> nil
    local label: string = \"hi\"
    repeated(times: 2) do
        @
    end
end
"
    );
    let got = complete(&src);
    assert!(got.contains(&"label".to_string()), "{got:?}");
}

/// Top-level functions stay reachable from inside a block, including the one
/// whose call the block is attached to.
#[test]
fn completes_top_level_functions_inside_a_trailing_block() {
    let src = format!(
        "{BLOCK_DECLS}
fn main() -> nil
    repeated(times: 2) do
        @
    end
end
"
    );
    let got = complete(&src);
    assert!(got.contains(&"each".to_string()), "{got:?}");
    assert!(got.contains(&"repeated".to_string()), "{got:?}");
}

/// A block's parameter is scoped to the block: it must not leak out past the
/// `end`, where the enclosing scope is what matters.
#[test]
fn a_trailing_block_parameter_does_not_leak_past_the_block() {
    let src = format!(
        "{BLOCK_DECLS}
fn main() -> nil
    each({{1}}) do (item)
        print(item)
    end
    @
end
"
    );
    let got = complete(&src);
    assert!(!got.contains(&"item".to_string()), "{got:?}");
}

/// Nested blocks stack: the inner block sees its own parameter and the outer
/// one's.
#[test]
fn completes_both_parameters_inside_nested_trailing_blocks() {
    let src = format!(
        "{BLOCK_DECLS}
fn main() -> nil
    each({{1}}) do (outer)
        each({{2}}) do (inner)
            @
        end
    end
end
"
    );
    let got = complete(&src);
    assert!(got.contains(&"outer".to_string()), "{got:?}");
    assert!(got.contains(&"inner".to_string()), "{got:?}");
}

/// The block binds to the parameter the slot rule gives it, so a named
/// argument ahead of it must not shift the type its parameter completes with.
/// Reading the block as slot 0 would type `n` as `integer`.
#[test]
fn a_trailing_block_after_a_named_argument_completes_from_the_right_slot() {
    let src = "\
fn view(spacing: integer, body: fn(string) -> nil) -> nil
    body(\"x\")
end

fn main() -> nil
    view(spacing: 10) do (n)
        @
    end
end
";
    let detail = detail_of(src, "n").expect("`n` should be offered");
    assert_eq!(
        detail.as_deref(),
        Some("parameter: string"),
        "detail={detail:?}"
    );
}

/// An explicit annotation on the block's parameter wins over the callee's.
///
/// Only a non-`any` annotation is observable: an omitted type parses to the
/// same `any` an explicit one does, so `do (item: any)` is indistinguishable
/// from `do (item)` and gets refined. That is the same rule the typechecker
/// and hover apply.
#[test]
fn an_explicit_trailing_block_param_type_is_not_overridden() {
    let src = "\
fn each(items: table<integer>, body: fn(integer) -> nil) -> nil
    body(items[1])
end

fn main() -> nil
    each({1}) do (item: string)
        @
    end
end
";
    let detail = detail_of(src, "item").expect("`item` should be offered");
    assert_eq!(
        detail.as_deref(),
        Some("parameter: string"),
        "detail={detail:?}"
    );
}

/// Refinement is not specific to the trailing spelling — the same call written
/// with an inline lambda argument completes identically.
#[test]
fn an_inline_lambda_argument_completes_with_its_inferred_type() {
    let src = "\
fn each(items: table<integer>, body: fn(integer) -> nil) -> nil
    body(items[1])
end

fn main() -> nil
    each({1}, fn(item)
        @
    end)
end
";
    let detail = detail_of(src, "item").expect("`item` should be offered");
    assert_eq!(
        detail.as_deref(),
        Some("parameter: integer"),
        "detail={detail:?}"
    );
}

/// Typing an argument offers the callee's parameter names, so
/// `Widget(back…)` completes to the `background:` keyword rather than
/// only to whatever locals happen to share the prefix.
#[test]
fn an_argument_position_offers_parameter_keywords() {
    let src = "\
class Color
end

class Widget
  fn init(background: Color?, keyRepeat: boolean, title: string)
  end
end

fn build()
  local w = Widget(@)
end
";
    let items = complete(src);
    for want in ["background:", "keyRepeat:", "title:"] {
        assert!(
            items.iter().any(|i| i == want),
            "missing {want:?}: {items:?}"
        );
    }
}

/// A parameter already supplied by name drops off the list — offering
/// it again would produce a duplicate keyword the parser rejects.
#[test]
fn parameters_already_named_are_not_offered_again() {
    let src = "\
class Widget
  fn init(alpha: integer, beta: integer, gamma: integer)
  end
end

fn build()
  local w = Widget(beta: 1, @)
end
";
    let items = complete(src);
    assert!(items.iter().any(|i| i == "alpha:"), "{items:?}");
    assert!(items.iter().any(|i| i == "gamma:"), "{items:?}");
    assert!(!items.iter().any(|i| i == "beta:"), "{items:?}");
}

/// Positional arguments consume their slots too, so only what's left
/// is offered.
#[test]
fn positional_arguments_consume_their_slots() {
    let src = "\
class Widget
  fn init(alpha: integer, beta: integer, gamma: integer)
  end
end

fn build()
  local w = Widget(1, @)
end
";
    let items = complete(src);
    assert!(!items.iter().any(|i| i == "alpha:"), "{items:?}");
    assert!(items.iter().any(|i| i == "beta:"), "{items:?}");
    assert!(items.iter().any(|i| i == "gamma:"), "{items:?}");
}

/// Past a `name:` the caret is writing a *value*, and parameter
/// keywords are the wrong suggestion there.
#[test]
fn a_named_arguments_value_is_not_a_keyword_position() {
    let src = "\
class Widget
  fn init(alpha: integer, beta: integer)
  end
end

fn build()
  local alphabet = 1
  local w = Widget(beta: al@)
end
";
    let items = complete(src);
    assert!(items.iter().any(|i| i == "alphabet"), "{items:?}");
    assert!(!items.iter().any(|i| i == "alpha:"), "{items:?}");
}

/// The innermost call wins — a nested call's parameters, not the
/// enclosing one's.
#[test]
fn a_nested_call_offers_its_own_parameters() {
    let src = "\
class Inner
  fn init(innerOne: integer)
  end
end

class Outer
  fn init(outerOne: integer)
  end
end

fn build()
  local w = Outer(Inner(@))
end
";
    let items = complete(src);
    assert!(items.iter().any(|i| i == "innerOne:"), "{items:?}");
    assert!(!items.iter().any(|i| i == "outerOne:"), "{items:?}");
}

/// Method calls get keywords too, including further down a chain —
/// `receiver_class` resolves `.font(28.0)` to `Text` so the next link
/// knows its parameters.
#[test]
fn a_method_call_in_a_chain_offers_parameter_keywords() {
    let src = "\
class Color
end

class Text
  fn font(size: float) -> Text
return self
  end
  fn foregroundStyle(color: Color) -> Text
return self
  end
end

fn build()
  local t = Text().font(28.0).foregroundStyle(@)
end
";
    let items = complete(src);
    assert!(items.iter().any(|i| i == "color:"), "{items:?}");
}

// ─── Completion survives a broken file ───────────────────────────────────────
//
// Before parser error recovery, every test below returned an empty list: one
// bad line anywhere in the buffer meant no tree, and no tree meant no
// suggestions. That is the state a file spends most of its editing life in,
// which is what made this the gap between "the plugin exists" and "the editor
// feels good".

/// A mistake *above* the caret used to take the whole file with it.
#[test]
fn a_broken_line_earlier_in_the_file_does_not_silence_completion() {
    let src = "\
fn setup()
  local half =
end

fn build()
  local speed = 10
  local total = spe@
end
";
    let items = complete(src);
    assert!(items.iter().any(|i| i == "speed"), "{items:?}");
}

/// …and so did one below it.
#[test]
fn a_broken_line_later_in_the_file_does_not_silence_completion() {
    let src = "\
fn build()
  local speed = 10
  local total = spe@
end

fn teardown()
  ) ] } =
end
";
    let items = complete(src);
    assert!(items.iter().any(|i| i == "speed"), "{items:?}");
}

/// The binding on the broken line itself stays in scope — that's what the
/// `Expr::Error` hole buys over dropping the statement.
#[test]
fn a_binding_whose_value_is_missing_is_still_offered() {
    let src = "\
fn build()
  local velocity =
  local n = velo@
end
";
    let items = complete(src);
    assert!(items.iter().any(|i| i == "velocity"), "{items:?}");
}

/// A class whose members are being typed still contributes to type contexts.
#[test]
fn a_class_with_one_broken_member_still_completes() {
    let src = "\
class Sprite
  fn = = =
  fn update(self) -> nil
  end
end

class Player extends Spr@
";
    let items = complete(src);
    assert!(items.iter().any(|i| i == "Sprite"), "{items:?}");
}

/// A lexical error is now survivable too: an unclosed quote costs its own
/// line and nothing else, where before it cost the whole file.
#[test]
fn an_unterminated_string_does_not_silence_completion() {
    let src = "\
fn build()
  local label = \"Play
  local speed = 10
  local total = spe@
end
";
    let items = complete(src);
    assert!(items.iter().any(|i| i == "speed"), "{items:?}");
}

/// And a stray character is simply not there. (`$` is the junk; `@` is this
/// harness's caret marker.)
#[test]
fn an_unexpected_character_does_not_silence_completion() {
    let src = "\
fn build()
  local speed = 10 $$
  local total = spe@
end
";
    let items = complete(src);
    assert!(items.iter().any(|i| i == "speed"), "{items:?}");
}

/// A half-typed declaration keyword at the start of a statement completes to
/// the keyword — the very first thing written in an empty file.
#[test]
fn a_statement_start_completes_declaration_keywords() {
    for (src, want) in [
        ("en@", "enum"),
        ("cl@", "class"),
        ("class A\nend\n\nen@\n", "enum"),
        ("fn main()\n  cl@\nend\n", "class"),
    ] {
        let items = complete(src);
        assert!(items.iter().any(|i| i == want), "{src:?}: {items:?}");
    }
}

/// `export en…` is still a declaration keyword position, even though a bare
/// identifier there parses as an exported variable being named.
#[test]
fn export_completes_the_declaration_keywords() {
    assert_eq!(complete("export en@\n"), vec!["enum"]);
    assert_eq!(complete("export cl@\n"), vec!["class"]);
    assert_eq!(complete("export ty@\n"), vec!["type"]);
    assert_eq!(complete("export co@\n"), vec!["const"]);
    assert_eq!(
        complete("export @\n"),
        vec!["const", "fn", "class", "interface", "enum", "type"]
    );
}

/// …but only while nothing follows it. Once the variable has a type or a
/// value, the author is naming it and keywords are the wrong suggestion.
#[test]
fn a_named_export_is_not_a_keyword_position() {
    assert!(complete("export cl@: integer = 1\n").is_empty());
}

// ── ranking by the slot being filled ────────────────────────────────────────

/// The corpus for argument ranking: a call whose parameters have real class
/// and enum types, and same-prefixed names of the wrong type to lose to them.
const SLOTS: &str = "\
class Alignment
    static fn center() -> Alignment
        return Alignment()
    end
end
class Align end
enum Axis Horizontal, Vertical end
class View
    fn aligned(alignment: Alignment) -> View
        return self
    end
end
fn stack(alignment: Alignment, axis: Axis, title: string) end
";

/// A named argument's value is ranked by the type that parameter holds — the
/// slot is the strongest signal there is, stronger than how close a name
/// looks to what has been typed.
#[test]
fn a_named_argument_ranks_the_expected_type_first() {
    let got = complete_ranked(&format!(
        "{SLOTS}fn go()\n    stack(alignment: Ali@)\nend\n"
    ));
    assert_eq!(
        got.first().map(String::as_str),
        Some("Alignment"),
        "{got:?}"
    );
    // `Align` shares the prefix and is a class, but no `Align` fits the slot.
    let alignment = got.iter().position(|i| i == "Alignment");
    let align = got.iter().position(|i| i == "Align");
    assert!(alignment < align, "{got:?}");
}

/// …and an enum slot ranks the enum, not a same-prefixed anything else.
#[test]
fn an_enum_slot_ranks_the_enum_first() {
    let got = complete_ranked(&format!("{SLOTS}fn go()\n    stack(axis: A@)\nend\n"));
    assert_eq!(got.first().map(String::as_str), Some("Axis"), "{got:?}");
}

/// A local of the right type beats every global of the wrong one.
#[test]
fn a_local_of_the_expected_type_ranks_first() {
    let got = complete_ranked(&format!(
        "{SLOTS}fn go()\n    local a: Align = Align()\n    local al: Alignment = Alignment()\n    stack(alignment: a@)\nend\n"
    ));
    assert_eq!(got.first().map(String::as_str), Some("al"), "{got:?}");
}

/// Inside a method, a member ranks on what it yields: `aligned()` returns a
/// `View`, so it wins a `View` slot and loses an `Alignment` one.
#[test]
fn a_member_ranks_on_what_it_yields() {
    let src = "\
class Alignment end
class View
    fn aligned(a: Alignment) -> View
        return self
    end
    fn alignment() -> Alignment
        return Alignment()
    end
    fn go()
        self.aligned(a: ali@)
    end
end
";
    let got = complete_ranked(src);
    let alignment = got.iter().position(|i| i == "alignment");
    let aligned = got.iter().position(|i| i == "aligned");
    assert!(alignment.is_some() && alignment < aligned, "{got:?}");
}

/// A positional argument still offers the parameter *names* ahead of
/// everything — that is what is most likely being written there.
#[test]
fn parameter_names_outrank_values_at_a_positional_argument() {
    let got = complete_ranked(&format!("{SLOTS}fn go()\n    stack(al@)\nend\n"));
    assert_eq!(
        got.first().map(String::as_str),
        Some("alignment:"),
        "{got:?}"
    );
}

/// Outside any argument there is no slot, so types do not reorder anything: a
/// local still beats a class, whatever the types are. (The case typed does, which
/// `a_lowercase_start_ranks_keywords_and_locals_before_classes` covers.)
#[test]
fn no_slot_leaves_the_order_alone() {
    let got = complete_ranked(&format!(
        "{SLOTS}fn go()\n    local align: Align = Align()\n    local x = al@\nend\n"
    ));
    assert_eq!(got.first().map(String::as_str), Some("align"), "{got:?}");
}

/// A slot declared `any` accepts everything, so it is no signal at all and
/// must not reshuffle the list.
#[test]
fn an_any_slot_is_not_a_signal() {
    let src = "\
class Alignment end
fn log(value: any) end
fn go()
    local always: Alignment = Alignment()
    log(al@)
end
";
    // The local first, then the class — the ordinary order. Were `any`
    // treated as a signal, `Alignment` would fit it and jump the queue.
    let got = complete_ranked(src);
    assert_eq!(got, vec!["always", "Alignment"], "{got:?}");
}

// ──────────────────────────────────────────────────────────────────────────────
// Enum variant payloads
// ──────────────────────────────────────────────────────────────────────────────

/// A tuple variant's payload is a type position like any other. The walker
/// used to descend into an enum's `methods` and nothing else, so the whole
/// variant list offered no suggestions at all.
#[test]
fn an_enum_variant_payload_offers_type_names() {
    let got = complete("enum Inline\n    Text(value: str@)\nend\n");
    assert!(got.contains(&"string".to_string()), "{got:?}");
}

/// …including the classes and enums declared alongside it, not just the
/// primitives.
#[test]
fn an_enum_variant_payload_offers_declared_types() {
    let src = "\
class Span end

enum Inline
    Text(value: string),
    Emph(children: Sp@)
end
";
    assert!(complete(src).contains(&"Span".to_string()));
}

/// A payload beyond the first is reached the same way.
#[test]
fn a_later_enum_variant_payload_field_offers_types() {
    let got = complete("enum Block\n    Heading(level: integer, slug: str@)\nend\n");
    assert!(got.contains(&"string".to_string()), "{got:?}");
}

/// A discriminant is an ordinary expression, so the caret in one completes
/// values rather than types.
#[test]
fn an_enum_discriminant_offers_values() {
    let src = "\
class Marker end

enum Status
    Alive = Mark@
end
";
    assert!(complete(src).contains(&"Marker".to_string()));
}

// ── match ───────────────────────────────────────────────────────────────────

const MATCH_DECLS: &str = "\
enum Colour Red, Green, Blue end
enum Event Click(x: integer, y: integer), Key(code: integer) end
";

/// `case` is what comes next inside a `match`, so it leads the list — and it
/// is offered at all, which it was not.
#[test]
fn a_match_body_offers_case() {
    // No arm typed yet: the parser stops at the missing `case` and the caret
    // lands after the `match` rather than inside it.
    let got = complete_ranked(&format!(
        "{MATCH_DECLS}fn go(c: Colour)\n    match c\n    @\n    end\nend\n"
    ));
    assert_eq!(got.first().map(String::as_str), Some("case"), "{got:?}");

    assert_eq!(
        complete(&format!(
            "{MATCH_DECLS}fn go(c: Colour)\n    match c\n    ca@\n    end\nend\n"
        )),
        vec!["case"]
    );

    // …and again after an arm, where the next one begins.
    assert_eq!(
        complete(&format!(
            "{MATCH_DECLS}fn go(c: Colour)\n    match c\n    case Colour.Red then 1\n    ca@\n    end\nend\n"
        )),
        vec!["case"]
    );
}

/// Outside a `match`, `case` is not a statement that can begin anywhere.
#[test]
fn case_is_not_offered_outside_a_match() {
    let got = complete(&format!("{MATCH_DECLS}fn go()\n    ca@\nend\n"));
    assert!(!got.iter().any(|i| i == "case"), "{got:?}");
}

/// The pattern position: the scrutinee's own variants first, spelled the way
/// they are written, so accepting one leaves a complete pattern.
#[test]
fn a_case_pattern_offers_the_scrutinees_variants() {
    let got = complete_ranked(&format!(
        "{MATCH_DECLS}fn go(c: Colour)\n    match c\n    case @\n    end\nend\n"
    ));
    assert_eq!(
        got.iter().take(3).cloned().collect::<Vec<_>>(),
        vec!["Colour.Blue", "Colour.Green", "Colour.Red"],
        "{got:?}"
    );
    // Then the literal patterns, and the other enums by name.
    for expected in ["_", "nil", "true", "false", "Event"] {
        assert!(got.iter().any(|i| i == expected), "{expected}: {got:?}");
    }
}

/// A payload variant is offered the same way — the fields are written after.
#[test]
fn a_payload_variant_is_offered_in_a_pattern() {
    let got = complete(&format!(
        "{MATCH_DECLS}fn go(e: Event)\n    match e\n    case Event.@\n    end\nend\n"
    ));
    assert_eq!(got, vec!["Click", "Key"]);
}

/// Once the enum is named, only its variants belong there.
#[test]
fn a_qualified_pattern_offers_only_that_enums_variants() {
    assert_eq!(
        complete(&format!(
            "{MATCH_DECLS}fn go(c: Colour)\n    match c\n    case Colour.@\n    end\nend\n"
        )),
        vec!["Blue", "Green", "Red"]
    );
    assert_eq!(
        complete(&format!(
            "{MATCH_DECLS}fn go(c: Colour)\n    match c\n    case Colour.R@\n    end\nend\n"
        )),
        vec!["Red"]
    );
}

/// A scrutinee completion cannot resolve still gets the literal patterns and
/// the enum names — just not a ranked set of variants.
#[test]
fn an_unresolvable_scrutinee_still_offers_the_rest() {
    let got = complete(&format!(
        "{MATCH_DECLS}fn go(n: integer)\n    match n\n    case @\n    end\nend\n"
    ));
    assert!(got.iter().any(|i| i == "_"), "{got:?}");
    assert!(got.iter().any(|i| i == "Colour"), "{got:?}");
    assert!(!got.iter().any(|i| i.contains('.')), "{got:?}");
}

/// A payload sub-pattern binds a name the author is inventing — the one
/// pattern position that should stay quiet.
#[test]
fn a_payload_binding_is_not_completed() {
    let got = complete(&format!(
        "{MATCH_DECLS}fn go(e: Event)\n    match e\n    case Event.Click(x, y@) then 1\n    end\nend\n"
    ));
    assert!(got.is_empty(), "{got:?}");
}

/// The arm body is an expression position, not an arm start: `then` requires
/// a body, so `case` has no place directly after it.
#[test]
fn an_arm_body_is_not_an_arm_start() {
    let got = complete(&format!(
        "{MATCH_DECLS}fn go(c: Colour)\n    match c\n    case Colour.Red then @\n    end\nend\n"
    ));
    assert!(!got.iter().any(|i| i == "case"), "{got:?}");
    assert!(got.iter().any(|i| i == "c"), "{got:?}");
}

/// A finished pattern is waiting for a guard or a body, and both are still
/// open until one of them is written.
#[test]
fn a_finished_pattern_offers_when_and_then() {
    let arm = |tail: &str| {
        complete(&format!(
            "{MATCH_DECLS}fn go(c: Colour, n: integer)\n    match c\n    case {tail}\n    end\nend\n"
        ))
    };
    assert_eq!(arm("Colour.Red @"), vec!["when", "then"]);
    assert_eq!(arm("Colour.Red th@"), vec!["then"]);
    assert_eq!(arm("Colour.Red wh@"), vec!["when"]);
    // A guard is written, so only the body is still to come.
    assert_eq!(arm("Colour.Red when n > 1 @"), vec!["then"]);
    // A payload pattern is finished once its brackets close.
    assert_eq!(arm("Colour.Red, Colour.Green @"), vec!["when", "then"]);
}

/// …and neither is offered where the arm has moved on.
#[test]
fn an_arm_past_its_keyword_offers_neither() {
    let arm = |tail: &str| {
        complete(&format!(
            "{MATCH_DECLS}fn go(c: Colour, n: integer)\n    match c\n    case {tail}\n    end\nend\n"
        ))
    };
    // `when <caret>` wants the guard expression itself.
    let got = arm("Colour.Red when @");
    assert!(!got.iter().any(|i| i == "when" || i == "then"), "{got:?}");
    assert!(got.iter().any(|i| i == "n"), "{got:?}");
    // Past `then` the body has started.
    let got = arm("Colour.Red then @");
    assert!(!got.iter().any(|i| i == "when" || i == "then"), "{got:?}");
    // The pattern itself is still the pattern.
    let got = arm("@");
    assert!(!got.iter().any(|i| i == "when" || i == "then"), "{got:?}");
    // An unclosed payload puts the caret inside a sub-pattern.
    assert!(arm("Event.Click(x, @").is_empty());
}

/// A condition takes `then` — and never `when`, which guards a match arm and
/// nothing else.
#[test]
fn a_condition_offers_then_but_never_when() {
    let body = |tail: &str| {
        complete(&format!(
            "{MATCH_DECLS}fn go(n: integer)\n    {tail}\n    end\nend\n"
        ))
    };
    assert_eq!(body("if n > 1 @"), vec!["then"]);
    assert_eq!(body("if n > 1 th@"), vec!["then"]);
    assert_eq!(body("if n > 1 then\n    elseif n > 2 @"), vec!["then"]);
    assert!(
        body("if n > 1 wh@").is_empty(),
        "`when` is not a condition keyword"
    );
    // Past `then`, and inside an unclosed condition, the line is not waiting
    // for a keyword at all.
    let got = body("if n > 1 then @");
    assert!(!got.iter().any(|i| i == "then"), "{got:?}");
    let got = body("if (n > 1 @");
    assert!(!got.iter().any(|i| i == "then"), "{got:?}");
}

/// `when` also *starts a pipeline*, which is a statement — so it belongs
/// where statements begin, alongside `while`.
#[test]
fn when_is_offered_where_a_pipeline_can_start() {
    let got = complete(&format!("{MATCH_DECLS}fn go(n: integer)\n    wh@\nend\n"));
    assert_eq!(got, vec!["while", "when"]);
}

/// The line is read, so quoting and commenting have to be respected: a
/// `then` inside a string is not the keyword, and a caret inside a comment
/// or a string is not a keyword position at all.
#[test]
fn the_line_reader_respects_strings_and_comments() {
    let body = |tail: &str| {
        complete(&format!(
            "{MATCH_DECLS}fn go(s: string)\n    {tail}\n    end\nend\n"
        ))
    };
    // The string is blanked, so this line is still waiting for its `then`.
    assert_eq!(body("if s == \"then\" @"), vec!["then"]);
    assert!(body("-- case Colour.Red @").is_empty());
    assert!(body("local t = \"case x @").is_empty());
}

/// A loop header takes `do`, once it is actually complete.
#[test]
fn a_loop_header_offers_do() {
    let body = |tail: &str| {
        complete(&format!(
            "{MATCH_DECLS}fn go(n: integer, items: table<integer>)\n    {tail}\n    end\nend\n"
        ))
    };
    assert_eq!(body("while n > 1 @"), vec!["do"]);
    assert_eq!(body("while n > 1 d@"), vec!["do"]);
    assert_eq!(body("for x in items @"), vec!["do"]);
    assert_eq!(body("for x, y in items @"), vec!["do"]);
    // The key/value form reaches its `do` the same way, through a call and
    // all — the brackets have to close first.
    assert_eq!(body("for k, v in Table.pairs(items) @"), vec!["do"]);
    assert_ne!(body("for k, v in Table.pairs(items @"), vec!["do"]);
    // The numeric form, with and without a step.
    assert_eq!(body("for i = 1, 10 @"), vec!["do"]);
    assert_eq!(body("for i = 1, 10, 2 @"), vec!["do"]);
}

/// …and not while the header is still being written, or once it is past.
#[test]
fn an_incomplete_loop_header_offers_no_do() {
    let body = |tail: &str| {
        complete(&format!(
            "{MATCH_DECLS}fn go(n: integer, items: table<integer>)\n    {tail}\n    end\nend\n"
        ))
    };
    // The line answers alone when it fires, so "the header keyword did not
    // fire" is exactly "the answer is not the keyword by itself". Inside a
    // loop *body* a bare `do … end` block is a legal statement, and still
    // shows up among the statement keywords — that is a different `do`.
    let no_do = |tail: &str| {
        let got = body(tail);
        assert_ne!(got, vec!["do"], "{tail:?}");
    };
    // A dangling `in` / `=` / comma wants an expression, not a keyword.
    no_do("for x in @");
    no_do("for i = @");
    no_do("for i = 1, @");
    // The numeric form still owes its upper bound.
    no_do("for i = 1 @");
    // Nothing to loop over yet.
    no_do("while @");
    // Past `do`, the body has started.
    no_do("while n > 1 do @");
    no_do("for x in items do @");
    // `then` and `when` belong to other constructs, not to a loop header.
    let got = body("while n > 1 @");
    assert!(!got.iter().any(|i| i == "then" || i == "when"), "{got:?}");
}

/// A `for` that has named its variables but committed to neither form is
/// waiting for the `in` that says what to loop over.
#[test]
fn a_for_header_offers_in() {
    let body = |tail: &str| {
        complete(&format!(
            "{MATCH_DECLS}fn go(n: integer, items: table<integer>)\n    {tail}\n    end\nend\n"
        ))
    };
    assert_eq!(body("for x @"), vec!["in"]);
    assert_eq!(body("for x i@"), vec!["in"]);
    // The key/value form, bare and annotated.
    assert_eq!(body("for k, v @"), vec!["in"]);
    assert_eq!(body("for k, v i@"), vec!["in"]);
    assert_eq!(body("for k: string, v: integer @"), vec!["in"]);
    // An annotated single loop variable is still a named one.
    assert_eq!(body("for x: integer @"), vec!["in"]);

    // …and not before there is a variable, nor once a form is chosen.
    let not_in = |tail: &str| {
        let got = body(tail);
        assert_ne!(got, vec!["in"], "{tail:?}");
    };
    not_in("for @");
    // Still naming the next variable, or still writing the type.
    not_in("for x, @");
    not_in("for x: @");
    // Committed: `in` has no second place to go, and neither form wants it.
    not_in("for x in items @");
    not_in("for i = 1, 10 @");
}

// ── loop variables and match payloads ───────────────────────────────────────

/// A class with members worth offering, reached only through a loop variable
/// bound from a match arm's payload — the chain from `examples/markdown`.
const PAYLOAD: &str = "\
class ListItem
    local blocks: table<string>
    fn init(blocks: table<string>)
        self.blocks = blocks
    end
    fn getBlocks() -> table<string>
        return self.blocks
    end
end
enum Block
    List(ordered: boolean, items: table<ListItem>),
    Rule
end
";

/// A `for` binding takes its type from what the iterable yields. The
/// annotation is optional and almost never written, so without this every
/// loop variable is untyped and `item.` answers nothing.
#[test]
fn a_loop_variable_is_typed_by_its_iterable() {
    let src = format!(
        "{PAYLOAD}fn go(items: table<ListItem>)\n    for item in items do\n        item.@\n    end\nend\n"
    );
    assert_eq!(complete(&src), vec!["getBlocks"]);

    // …and is *named* with that type, so the rest of the arm can use it.
    let src = format!(
        "{PAYLOAD}fn go(items: table<ListItem>)\n    for item in items do\n        ite@\n    end\nend\n"
    );
    assert_eq!(
        detail_of(&src, "item"),
        Some(Some("loop variable: ListItem".into()))
    );
}

/// A `table<K, V>` with two bindings yields both, and an array's implicit key
/// is an `integer` — the same rule the checker applies.
#[test]
fn a_two_variable_loop_yields_key_and_value() {
    let both = format!(
        "{PAYLOAD}fn go(m: table<string, ListItem>)\n    for k, v in m do\n        @\n    end\nend\n"
    );
    assert_eq!(
        detail_of(&both, "k"),
        Some(Some("loop variable: string".into()))
    );
    assert_eq!(
        detail_of(&both, "v"),
        Some(Some("loop variable: ListItem".into()))
    );

    let array = format!(
        "{PAYLOAD}fn go(items: table<ListItem>)\n    for i, item in items do\n        @\n    end\nend\n"
    );
    assert_eq!(
        detail_of(&array, "i"),
        Some(Some("loop variable: integer".into()))
    );
    assert_eq!(
        detail_of(&array, "item"),
        Some(Some("loop variable: ListItem".into()))
    );
}

/// A written annotation still wins over what the iterable yields.
#[test]
fn an_annotated_loop_variable_keeps_its_annotation() {
    let src = format!(
        "{PAYLOAD}fn go(items: table<ListItem>)\n    for item: string in items do\n        @\n    end\nend\n"
    );
    assert_eq!(
        detail_of(&src, "item"),
        Some(Some("loop variable: string".into()))
    );
}

/// A match arm's payload bindings are typed by the variant that declares
/// them — which is what makes the loop above have anything to iterate.
#[test]
fn a_match_payload_binding_is_typed_by_its_variant() {
    let src = format!(
        "{PAYLOAD}fn go(b: Block)\n    match b\n        case Block.List(ordered, items) then\n            @\n    end\nend\n"
    );
    assert_eq!(
        detail_of(&src, "items"),
        Some(Some("pattern binding: table<ListItem>".into()))
    );
    assert_eq!(
        detail_of(&src, "ordered"),
        Some(Some("pattern binding: boolean".into()))
    );
}

/// The whole chain, as reported: a payload binding, iterated, and a member
/// off the loop variable.
#[test]
fn a_payload_binding_can_be_looped_over() {
    let src = format!(
        "{PAYLOAD}fn go(b: Block)\n    match b\n        case Block.List(ordered, items) then\n            for item in items do\n                item.@\n            end\n    end\nend\n"
    );
    assert_eq!(complete(&src), vec!["getBlocks"]);
}

/// Stdlib signatures are registered lazily behind an initializer the
/// interpreter installs; without it every `sigs::` lookup comes back empty.
fn with_stdlib() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(saule_runtime::init);
}

/// `Io.open` returns `File?`, and `File` is a stdlib *value* type — its
/// members live in the native signature registry, not the class registry.
#[test]
fn a_native_value_type_offers_its_instance_methods() {
    with_stdlib();
    let src = "class Main\n    static fn main()\n        local file = Io.open(\"x\", IoMode.Read)\n        file.@\n    end\nend\n";
    let got = complete(src);
    for want in [
        "close",
        "flush",
        "lines",
        "read",
        "readBytes",
        "seek",
        "write",
        "writeBytes",
    ] {
        assert!(got.contains(&want.to_string()), "missing {want} in {got:?}");
    }
}

/// A prefix already typed still narrows the native members — `file.re` is
/// the shape the report actually complained about.
#[test]
fn a_native_value_type_member_narrows_by_prefix() {
    with_stdlib();
    let src = "class Main\n    static fn main()\n        local file = Io.open(\"x\", IoMode.Read)\n        file.re@\n    end\nend\n";
    // Both byte-reading and text-reading members start `re`; what the
    // prefix has to do is keep `close` / `seek` / `write` out.
    assert_eq!(complete(src), vec!["read", "readBytes"]);
}

/// `Io.stdout` is a module *constant* typed `File`, not a call — its type
/// has to carry through the member chain the same way.
#[test]
fn a_module_constant_offers_the_members_of_its_type() {
    with_stdlib();
    let src = "class Main\n    static fn main()\n        Io.stdout.wr@\n    end\nend\n";
    assert_eq!(complete(src), vec!["write", "writeBytes"]);
}

/// Force-unwrapping the optional `Io.open` hands back keeps the members.
#[test]
fn a_force_unwrapped_native_value_type_keeps_its_members() {
    with_stdlib();
    let src = "class Main\n    static fn main()\n        local file = Io.open(\"x\", IoMode.Read)\n        file!.cl@\n    end\nend\n";
    assert_eq!(complete(src), vec!["close"]);
}

/// An iterable nothing can resolve leaves the binding untyped rather than
/// guessing — the previous behaviour, kept for everything else.
#[test]
fn an_unresolvable_iterable_leaves_the_binding_untyped() {
    let src = format!("{PAYLOAD}fn go(x: any)\n    for item in x do\n        @\n    end\nend\n");
    assert_eq!(detail_of(&src, "item"), Some(Some("loop variable".into())));
}

// ──────────────────────────────────────────────────────────────────────────────
// A keyword position is not an operand position
// ──────────────────────────────────────────────────────────────────────────────

const SCANNER: &str = "\
class LineScanner
    lines: table<string>
    pos: integer

    fn peek(offset: integer = 0)
";

/// A member access part-way through an `if` condition is a member position,
/// not the `then` the line will eventually want. `line_keywords` answers a
/// request alone, so claiming the line here didn't merely add `then` — it
/// suppressed every field on `self`.
#[test]
fn a_member_inside_an_unfinished_condition_still_completes() {
    let got = complete(&format!(
        "{SCANNER}        local at = self.pos + offset\n        if at < 1 or at > #self.li@\n"
    ));
    assert_eq!(got, vec!["lines"], "{got:?}");
}

/// The same with no space before the operator, which splits into words
/// differently but is the same position.
#[test]
fn a_member_after_a_flush_operator_still_completes() {
    let got = complete(&format!("{SCANNER}        if self.pos >#self.li@\n"));
    assert_eq!(got, vec!["lines"], "{got:?}");
}

/// A loop header owes its operand too — `do` is not what comes after `<`.
#[test]
fn a_member_inside_an_unfinished_loop_header_still_completes() {
    let got = complete(&format!("{SCANNER}        while self.pos < #self.li@\n"));
    assert_eq!(got, vec!["lines"], "{got:?}");
}

/// And so does a match arm's guard.
#[test]
fn a_member_inside_an_unfinished_guard_still_completes() {
    let got = complete(&format!(
        "{SCANNER}        match offset\n        case n when n > #self.li@\n"
    ));
    assert_eq!(got, vec!["lines"], "{got:?}");
}

/// A condition that owes nothing still offers its keyword — the fix must
/// not cost the suggestion it was guarding.
#[test]
fn a_finished_condition_still_offers_then() {
    assert_eq!(
        complete(&format!("{SCANNER}        if self.pos > 1 @\n")),
        vec!["then"]
    );
    assert_eq!(
        complete(&format!("{SCANNER}        if self.pos > 1 th@\n")),
        vec!["then"]
    );
}

/// A string literal is an operand, and masking it must leave it looking
/// like one: `if s == "x" ` is a finished condition.
#[test]
fn a_string_operand_finishes_a_condition() {
    let got = complete("fn go(s: string)\n    if s == 'done' @\n");
    assert_eq!(got, vec!["then"], "{got:?}");
}

/// A `--` inside a string is not a comment, so the line is still read.
#[test]
fn a_dash_pair_inside_a_string_is_not_a_comment() {
    let got = complete("fn go(s: string)\n    if s == '--' @\n");
    assert_eq!(got, vec!["then"], "{got:?}");
}

/// `case Colour.<caret>` is a variant position, which the walk answers with
/// real variants. The arm's own keywords used to be offered here too, on a
/// line where a member name is plainly what's owed.
#[test]
fn a_variant_position_is_not_an_arm_keyword_position() {
    let got = complete(&format!(
        "{MATCH_DECLS}fn go(c: Colour)\n    match c\n    case Colour.@\n    end\nend\n"
    ));
    assert!(!got.iter().any(|i| i == "when" || i == "then"), "{got:?}");
    assert!(got.iter().any(|i| i == "Red"), "{got:?}");
}

// ──────────────────────────────────────────────────────────────────────────────
// Block keywords
// ──────────────────────────────────────────────────────────────────────────────

/// The keywords that continue or close a block used to be offered nowhere:
/// `STATEMENT_KEYWORDS` holds only the words that *begin* a statement, and
/// `else` is not one of them. Inside an `if` branch, both it and `elseif`
/// are what comes next.
#[test]
fn an_if_branch_offers_elseif_and_else() {
    let got =
        complete("fn width(ch: string)\n    if ch == ' ' then\n        local w = 1\n    els@\n");
    assert_eq!(got, vec!["elseif", "else"], "{got:?}");
}

/// …and `end`, which closes it.
#[test]
fn an_if_branch_offers_end() {
    let got = complete("fn go()\n    if true then\n        local w = 1\n    en@\n");
    assert!(got.contains(&"end".to_string()), "{got:?}");
}

/// A final `else` has nothing left to continue into — only `end`.
#[test]
fn an_else_branch_offers_only_end() {
    let got = complete(
        "fn go()\n    if true then\n        local a = 1\n    else\n        local b = 2\n    el@\n",
    );
    assert!(!got.contains(&"else".to_string()), "{got:?}");
    assert!(!got.contains(&"elseif".to_string()), "{got:?}");
}

/// A `repeat` is closed by `until`, not by `end`.
#[test]
fn a_repeat_body_offers_until_not_end() {
    let got = complete("fn go()\n    repeat\n        local a = 1\n    un@\n");
    assert_eq!(got, vec!["until"], "{got:?}");

    let got = complete("fn go()\n    repeat\n        local a = 1\n    en@\n");
    assert!(!got.contains(&"end".to_string()), "{got:?}");
}

/// A `try` body continues into `catch`.
#[test]
fn a_try_body_offers_catch() {
    let got = complete("fn go()\n    try\n        local a = 1\n    ca@\n");
    assert!(got.contains(&"catch".to_string()), "{got:?}");
}

/// A loop body is closed by `end` and continues into nothing.
#[test]
fn a_loop_body_offers_end_alone() {
    let got = complete("fn go()\n    while true do\n        local a = 1\n    e@\n");
    assert!(got.contains(&"end".to_string()), "{got:?}");
    assert!(!got.contains(&"elseif".to_string()), "{got:?}");
}

/// The module's top level closes with nothing, so none of them are offered
/// there — the point of tracking the block rather than listing the keywords
/// flat.
#[test]
fn the_top_level_offers_no_block_keywords() {
    let got = complete("cl@");
    assert!(got.contains(&"class".to_string()), "{got:?}");
    for absent in ["end", "else", "elseif", "until", "catch"] {
        assert!(
            !got.contains(&absent.to_string()),
            "{absent} offered: {got:?}"
        );
    }
}

/// A block's keywords do not leak past it: the statement after a closed
/// `if` is back at the enclosing function's block.
#[test]
fn a_nested_block_does_not_leak_its_keywords() {
    let got = complete("fn go()\n    if true then\n        local a = 1\n    end\n    el@\nend\n");
    assert!(!got.contains(&"else".to_string()), "{got:?}");
    assert!(!got.contains(&"elseif".to_string()), "{got:?}");
}

/// An `elseif` branch is still a branch — a second `elseif` and an `else`
/// may both follow it.
#[test]
fn an_elseif_branch_offers_them_again() {
    let got = complete(
        "fn go()\n    if true then\n        local a = 1\n    elseif false then\n        local b = 2\n    els@\n",
    );
    assert_eq!(got, vec!["elseif", "else"], "{got:?}");
}

// ──────────────────────────────────────────────────────────────────────────────
// The `#` operand
// ──────────────────────────────────────────────────────────────────────────────

const COUNT: &str = "\
class Bag implements OpLen
    fn init()
    end

    fn len() -> integer
        return 0
    end
end

class BlockParser
    local fn paragraph()
        local lines: table<string> = {}
        local limit: integer = 3
        local label: string = ''
        local bag: Bag = Bag()

        while true do
";

/// `#` is a prefix operator, so a condition holding one is not finished and
/// `then` is not what comes next. Leaving it out of the operand-owed set
/// meant `line_keywords` claimed the line, answered `then`, and suppressed
/// every name in scope — including the local two lines up.
#[test]
fn a_member_after_a_length_operator_still_completes() {
    let got = complete(&format!("{COUNT}            if #li@\n"));
    assert!(got.contains(&"lines".to_string()), "{got:?}");
}

/// …and the enclosing `while`/`fn` bodies do not hide it either.
#[test]
fn a_length_operand_sees_the_whole_enclosing_scope() {
    let got = complete(&format!("{COUNT}            local n = #li@\n"));
    assert!(got.contains(&"lines".to_string()), "{got:?}");
}

/// Only a table, a string or an `OpLen` class can be counted, so those rank
/// first — the rest stay on the list, just below.
#[test]
fn countable_values_rank_first_after_a_length_operator() {
    let got = complete_ranked(&format!("{COUNT}            local n = #l@\n"));
    let pos = |name: &str| got.iter().position(|i| i == name);
    let (lines, label, limit) = (pos("lines"), pos("label"), pos("limit"));
    assert!(lines.is_some() && label.is_some(), "{got:?}");
    // `limit` is an integer and cannot be counted, so it ranks below both
    // the table and the string — but it is still offered.
    assert!(
        limit.is_some(),
        "a non-match should still be listed: {got:?}"
    );
    assert!(lines < limit, "table should outrank integer: {got:?}");
    assert!(label < limit, "string should outrank integer: {got:?}");
}

/// A class implementing `OpLen` counts too, so it ranks with the tables.
#[test]
fn an_oplen_class_ranks_as_countable() {
    let got = complete_ranked(&format!("{COUNT}            local n = #@\n"));
    let pos = |name: &str| got.iter().position(|i| i == name);
    assert!(
        pos("bag") < pos("limit"),
        "OpLen class should outrank: {got:?}"
    );
}

/// Outside a `#` the order is untouched — the signal must not leak into the
/// next expression.
#[test]
fn the_countable_signal_does_not_leak() {
    let got = complete_ranked(&format!("{COUNT}            local n = #lines + l@\n"));
    let pos = |name: &str| got.iter().position(|i| i == name);
    // Back in ordinary territory, declaration order decides, not countability.
    assert!(pos("limit").is_some() && pos("lines").is_some(), "{got:?}");
}

// ── import lines and ranking ─────────────────────────────────────────────────

#[test]
fn after_a_from_module_only_import_is_offered() {
    assert_eq!(complete("from uikit @"), ["import"]);
    assert_eq!(complete("from uikit i@"), ["import"]);
    assert_eq!(complete("from \"ui/kit\" i@"), ["import"]);
    assert_eq!(complete("export from shapes @"), ["import"]);
}

#[test]
fn after_an_imported_module_or_name_as_is_offered() {
    assert_eq!(complete("import uikit @"), ["as"]);
    assert_eq!(complete("from uikit import Window @"), ["as"]);
    assert_eq!(complete("from uikit import Window, Button a@"), ["as"]);
}

#[test]
fn a_statement_can_begin_with_from() {
    assert!(complete("fr@").contains(&"from".to_string()));
}

#[test]
fn a_lowercase_start_ranks_keywords_and_locals_before_classes() {
    let src = "class Frame\nend\nlocal flag = true\nf@";
    let ranked = complete_ranked(src);
    let class_at = ranked.iter().position(|l| l == "Frame").unwrap();
    for word in ["flag", "fn", "for", "from"] {
        let at = ranked.iter().position(|l| l == word).unwrap_or(usize::MAX);
        assert!(at < class_at, "{word} after Frame: {ranked:?}");
    }
    let ranked = complete_ranked("class Frame\nend\nlocal flag = true\nF@");
    assert_eq!(
        ranked.first().map(String::as_str),
        Some("Frame"),
        "{ranked:?}"
    );
}

#[test]
fn an_unannotated_local_ranks_by_the_type_it_was_given() {
    let src = "fn take(label: string) -> nil\nend\n\
               local count = 3\nlocal name = \"x\"\nlocal joined = name .. \"y\"\n\
               take(@)";
    let ranked = complete_ranked(src);
    let after_params: Vec<&String> = ranked.iter().filter(|l| !l.ends_with(':')).collect();
    assert_eq!(after_params[..2], ["joined", "name"], "{ranked:?}");
}

#[test]
fn a_condition_ranks_booleans_first() {
    let src = "local data = 3\nlocal done = 1 < 2\nif d@";
    assert_eq!(
        complete_ranked(src).first().map(String::as_str),
        Some("done")
    );
    let src = "local data = 3\nlocal done = not true\nwhile d@";
    assert_eq!(
        complete_ranked(src).first().map(String::as_str),
        Some("done")
    );
}

#[test]
fn a_stdlib_argument_ranks_by_type_but_offers_no_parameter_names() {
    let src = "local count = 3\nlocal name = \"x\"\nprintln(String.len(@))";
    let ranked = complete_ranked(src);
    assert_eq!(
        ranked.first().map(String::as_str),
        Some("name"),
        "{ranked:?}"
    );
    assert!(!ranked.iter().any(|l| l.ends_with(':')), "{ranked:?}");
}

// ── loops over calls, un-annotated containers, and indexing ─────────────────
//
// `for e in Event.poll() do e.` offered nothing: the loop variable was typed
// only when the iterable was an annotated binding or `self.field`, so a loop
// straight over a call — the way an event loop is always written — bound an
// untyped `e`. Indexing a table (`evs[1].`) had the same gap.

/// A class reached only as the element of a table some call returns.
const PING: &str = "\
class Ping
    kind: string = \"\"
    x: float = 0.0
    fn describe() -> string
        return self.kind
    end
end
";

/// `Feed.poll() -> table<Ping>`, registered the way a native package's
/// static members are — `Event.poll()` in Shine has exactly this shape.
fn with_native_feed() {
    with_stdlib();
    saule_typeck::sigs::register(
        "Feed.poll",
        vec![],
        vec![saule_typeck::sigs::t_table(saule_typeck::sigs::t_named(
            "Ping",
        ))],
    );
}

fn offers_ping_members(src: &str) {
    let got = complete(src);
    for want in ["describe", "kind", "x"] {
        assert!(
            got.contains(&want.to_string()),
            "missing `{want}` in {got:?}\n{src}"
        );
    }
}

#[test]
fn a_loop_over_a_native_call_types_its_variable() {
    with_native_feed();
    offers_ping_members(&format!(
        "{PING}fn go()\n    for e in Feed.poll() do\n        e.@\n    end\nend\n"
    ));
    // Mid-condition, the exact position it was reported from.
    offers_ping_members(&format!(
        "{PING}fn go()\n    for e in Feed.poll() do\n        if e.@\n    end\nend\n"
    ));
}

#[test]
fn a_loop_over_an_unannotated_binding_types_its_variable() {
    with_native_feed();
    offers_ping_members(&format!(
        "{PING}fn go()\n    local evs = Feed.poll()\n    for e in evs do\n        e.@\n    end\nend\n"
    ));
}

#[test]
fn a_loop_over_a_user_function_or_method_types_its_variable() {
    let src = format!(
        "{PING}fn all() -> table<Ping>\n    return {{}}\nend\nfn go()\n    for p in all() do\n        p.@\n    end\nend\n"
    );
    offers_ping_members(&src);

    let src = format!(
        "{PING}class World\n    local pings: table<Ping> = {{}}\n    fn each() -> table<Ping>\n        return self.pings\n    end\nend\nfn go(w: World)\n    for p in w.each() do\n        p.@\n    end\nend\n"
    );
    offers_ping_members(&src);

    // A method called on `self`, inside the class.
    let src = format!(
        "{PING}class World\n    local pings: table<Ping> = {{}}\n    fn each() -> table<Ping>\n        return self.pings\n    end\n    fn go()\n        for p in self.each() do\n            p.@\n        end\n    end\nend\n"
    );
    offers_ping_members(&src);
}

#[test]
fn an_indexed_element_offers_its_members() {
    with_native_feed();
    // Straight off the index.
    offers_ping_members(&format!(
        "{PING}fn go(evs: table<Ping>)\n    evs[1].@\nend\n"
    ));
    // Through an un-annotated binding.
    offers_ping_members(&format!(
        "{PING}fn go(evs: table<Ping>)\n    local e = evs[1]\n    e.@\nend\n"
    ));
    // The container itself un-annotated, from a native call.
    offers_ping_members(&format!(
        "{PING}fn go()\n    local evs = Feed.poll()\n    local e = evs[1]\n    e.@\nend\n"
    ));
    // Indexing the call directly.
    offers_ping_members(&format!("{PING}fn go()\n    Feed.poll()[1].@\nend\n"));
    // A safe index and a force-unwrap keep the element type.
    offers_ping_members(&format!(
        "{PING}fn go(evs: table<Ping>?)\n    evs?[1]!.@\nend\n"
    ));
}

/// The loop variable is also *named* with its element type in the value
/// list, the same as a loop over an annotated table.
#[test]
fn a_loop_over_a_call_names_its_variable_with_the_element_type() {
    with_native_feed();
    let src = format!("{PING}fn go()\n    for e in Feed.poll() do\n        @\n    end\nend\n");
    assert_eq!(
        detail_of(&src, "e"),
        Some(Some("loop variable: Ping".into()))
    );
}

// ── `local` members, seen from inside and outside their class ───────────────
//
// `Object.` inside `Object`'s own `init` offered nothing for a
// `static local nextId`: a class name always completed public members only,
// although the checker accepts `Object.nextId` anywhere inside `Object`.

const COUNTER: &str = "\
class Thing
  static local nextId: integer = 1
  static count: integer = 0
  static local fn make() -> integer
    return 1
  end
  local secret: integer = 0
  shown: integer = 0
";

#[test]
fn a_class_name_inside_its_class_offers_its_private_statics() {
    let got = complete(&format!(
        "{COUNTER}  fn init()\n    local a = Thing.@\n  end\nend\n"
    ));
    for want in ["nextId", "make", "count"] {
        assert!(
            got.contains(&want.to_string()),
            "missing `{want}` in {got:?}"
        );
    }
    // Statics only: instance fields are not reached through the class name.
    assert!(!got.contains(&"secret".to_string()), "{got:?}");
}

#[test]
fn another_instance_of_the_same_class_offers_its_private_fields() {
    let got = complete(&format!(
        "{COUNTER}  fn same(o: Thing) -> integer\n    return o.@\n  end\nend\n"
    ));
    assert!(got.contains(&"secret".to_string()), "{got:?}");
    assert!(got.contains(&"shown".to_string()), "{got:?}");
}

#[test]
fn outside_the_class_private_members_stay_hidden() {
    let got = complete(&format!(
        "{COUNTER}end\nfn go(o: Thing)\n  local a = Thing.@\nend\n"
    ));
    assert_eq!(got, vec!["count"]);
    let got = complete(&format!(
        "{COUNTER}end\nfn go(o: Thing)\n  local a = o.@\nend\n"
    ));
    assert_eq!(got, vec!["shown"]);
}

/// A parent's `local` members are not the child's — the checker rejects
/// `self.secret` in a subclass, so `self.` must not offer it either.
#[test]
fn a_subclass_does_not_see_its_parents_private_members() {
    let got = complete(&format!(
        "{COUNTER}end\nclass Child extends Thing\n  local mine: integer = 0\n  fn go()\n    local a = self.@\n  end\nend\n"
    ));
    assert!(got.contains(&"mine".to_string()), "{got:?}");
    assert!(got.contains(&"shown".to_string()), "{got:?}");
    assert!(!got.contains(&"secret".to_string()), "{got:?}");
    assert!(!got.contains(&"nextId".to_string()), "{got:?}");
}

// ── literals, and knowing what a position wants ─────────────────────────────
//
// `true` and `false` were never offered at all: value completion listed
// names, never the literal keywords. And outside an argument slot nothing
// knew what type a position wanted, so nothing could put them first.

const DOOR: &str = "\
class Door
  local open: boolean = false
  local tile: Tile = Tile.Grass
  local count: integer = 0
  fn init()
  end
";

const TILE: &str = "enum Tile\n  Grass,\n  Water\nend\n";

fn first_two(src: &str) -> Vec<String> {
    complete_ranked(src).into_iter().take(2).collect()
}

#[test]
fn true_and_false_are_offered_as_values() {
    let got = complete(&format!(
        "{TILE}{DOOR}  fn go()\n    print(@)\n  end\nend\n"
    ));
    for want in ["true", "false", "nil"] {
        assert!(
            got.contains(&want.to_string()),
            "missing `{want}` in {got:?}"
        );
    }
    // …and filtered by what has been typed, like any other item.
    assert_eq!(
        complete(&format!(
            "{TILE}{DOOR}  fn go()\n    local a = tr@\n  end\nend\n"
        )),
        vec!["true"]
    );
}

#[test]
fn a_statement_start_does_not_offer_literals() {
    let got = complete(&format!("{TILE}{DOOR}  fn go()\n    @\n  end\nend\n"));
    assert!(!got.contains(&"true".to_string()), "{got:?}");
}

/// Every place a `boolean` is wanted puts `true` and `false` first.
#[test]
fn a_boolean_position_ranks_true_and_false_first() {
    for body in [
        "self.open = @",                // assignment to a boolean field
        "local done: boolean = @",      // annotated local
        "if @ then end",                // condition
        "local both = self.open and @", // logical operand
    ] {
        let src = format!("{TILE}{DOOR}  fn go()\n    {body}\n  end\nend\n");
        let mut top = first_two(&src);
        top.sort();
        assert_eq!(top, vec!["false", "true"], "{body}");
    }
    // A method's declared return type.
    let src = format!("{TILE}{DOOR}  fn isOpen() -> boolean\n    return @\n  end\nend\n");
    let mut top = first_two(&src);
    top.sort();
    assert_eq!(top, vec!["false", "true"]);
    // A field's default.
    let src = format!("{TILE}class Lamp\n  lit: boolean = @\nend\n");
    let mut top = first_two(&src);
    top.sort();
    assert_eq!(top, vec!["false", "true"]);
}

/// Where something else is wanted, the literals stay out of the way.
#[test]
fn a_non_boolean_position_keeps_literals_behind_names() {
    let src = format!("{TILE}{DOOR}  fn go()\n    self.count = @\n  end\nend\n");
    let ranked = complete_ranked(&src);
    let pos = |n: &str| ranked.iter().position(|r| r == n).unwrap();
    assert!(pos("count") < pos("true"), "{ranked:?}");
}

/// A comparison wants another of what its left side is — here a `Tile`,
/// not the `boolean` the comparison itself yields.
#[test]
fn a_comparison_wants_the_type_of_its_left_side() {
    let src = format!("{TILE}{DOOR}  fn go()\n    if self.tile == @ then end\n  end\nend\n");
    let ranked = complete_ranked(&src);
    let pos = |n: &str| ranked.iter().position(|r| r == n).unwrap();
    assert!(pos("Tile") < pos("true"), "{ranked:?}");
    assert!(pos("tile") < pos("open"), "{ranked:?}");
}

/// A lambda's `return` answers the lambda, not the function around it.
#[test]
fn a_lambda_does_not_inherit_the_outer_return_type() {
    let src = format!(
        "{TILE}{DOOR}  fn count() -> boolean\n    local f = fn() -> integer\n      return @\n    end\n    return true\n  end\nend\n"
    );
    let top = first_two(&src);
    assert!(!top.contains(&"true".to_string()), "{top:?}");
}

// ─── `type` aliases and `is` ─────────────────────────────────────────────

#[test]
fn a_type_position_offers_the_modules_aliases() {
    let src = "type Handler = fn(string) -> nil\ntype Height = float\nlocal h: H@\n";
    let got = complete(src);
    assert!(got.contains(&"Handler".to_string()), "{got:?}");
    assert!(got.contains(&"Height".to_string()), "{got:?}");
}

#[test]
fn an_alias_completion_says_what_it_stands_for() {
    let tokens = saule_lexer::Lexer::new("type Handler = fn(string) -> nil\n")
        .tokenize()
        .expect("lex");
    let module = saule_parser::parse(tokens).expect("parse");
    let _ = saule_semantic::analyze(&module);
    let item = type_items()
        .into_iter()
        .find(|i| i.label == "Handler")
        .expect("offered");
    assert_eq!(item.detail.as_deref(), Some("type = fn(string) -> nil"));
}

/// What follows `is` is a type, so types are what is offered — not the
/// locals and functions a value position would list.
#[test]
fn the_right_of_is_offers_types() {
    let src =
        "class Dog\nend\nfn f(v: any) -> boolean\n  local dozen = 12\n  return v is D@\nend\n";
    let got = complete(src);
    assert!(got.contains(&"Dog".to_string()), "{got:?}");
    assert!(!got.contains(&"dozen".to_string()), "{got:?}");

    let src = "fn f(v: any) -> boolean\n  return v is not int@\nend\n";
    assert_eq!(complete(src), vec!["integer"]);
}

#[test]
fn the_right_of_an_alias_declaration_offers_types() {
    let src = "class Event\nend\ntype Handler = fn(Ev@\n";
    let got = complete(src);
    assert!(got.contains(&"Event".to_string()), "{got:?}");
}

#[test]
fn a_statement_position_offers_the_type_keyword() {
    let got = complete("ty@\n");
    assert!(got.contains(&"type".to_string()), "{got:?}");
}

// ── the caret inside a word ─────────────────────────────────────────────────

const POINT: &str = "class Point
  x: integer
  y: integer
end
";

#[test]
fn a_caret_before_a_member_name_offers_every_member() {
    // The name already there is what the answer replaces, not part of what
    // was typed.
    let got = complete(&format!("{POINT}fn f(p: Point)\n  println(p.@x)\nend\n"));
    assert!(got.contains(&"x".to_string()), "{got:?}");
    assert!(got.contains(&"y".to_string()), "{got:?}");
}

#[test]
fn a_caret_in_the_middle_of_a_member_name_filters_by_what_is_before_it() {
    let src = "class Pair
  first: integer
  fifth: integer
  second: integer
end
fn f(p: Pair)
  println(p.fi@rst)
end
";
    let got = complete(src);
    assert!(got.contains(&"first".to_string()), "{got:?}");
    assert!(got.contains(&"fifth".to_string()), "{got:?}");
    assert!(!got.contains(&"second".to_string()), "{got:?}");
}

#[test]
fn a_caret_in_the_middle_of_a_name_completes_the_name() {
    let got = complete("fn f()\n  local total = 1\n  println(to@tal)\nend\n");
    assert!(got.contains(&"total".to_string()), "{got:?}");
}

#[test]
fn a_caret_before_a_keyword_leaves_the_keyword_where_it_is() {
    // `end` still closes the function, so `total` is still in scope.
    let got = complete("fn f()\n  local total = 1\n  @end\n");
    assert!(got.contains(&"total".to_string()), "{got:?}");
    let (patched, prefix) = splice_sentinel("fn f()\n  end\n", 9).expect("splice");
    assert_eq!(prefix, "");
    assert_eq!(patched, format!("fn f()\n  {SENTINEL} end\n"));
}

/// A `${…}` is code: a member after a `.` and a name by its prefix complete
/// there as anywhere else.
#[test]
fn a_value_in_a_string_completes_like_code() {
    let class = "class Pair\n  first: integer\n  second: integer\nend\n";
    let got = complete(&format!(
        "{class}fn f(p: Pair)\n  println(\"got ${{p.fi@}} here\")\nend\n"
    ));
    assert!(got.contains(&"first".to_string()), "{got:?}");
    assert!(!got.contains(&"second".to_string()), "{got:?}");

    let got = complete("fn f()\n  local total = 1\n  println(\"n = ${to@}\")\nend\n");
    assert!(got.contains(&"total".to_string()), "{got:?}");
}

/// Plain text in a string, before or after a `${…}`, completes nothing.
#[test]
fn text_around_a_value_in_a_string_completes_nothing() {
    let got = complete("fn f()\n  local total = 1\n  println(\"to@ ${total}\")\nend\n");
    assert!(!got.contains(&"total".to_string()), "{got:?}");
}

// ─── the checker's types (#87) ──────────────────────────────────────────────

const MATCHED: &str = "class Ship\n  fn sail()\n  end\nend\nlocal s = match 1\n  case 1 then Ship()\n  case _ then Ship()\nend\ns.@\n";

/// A value that comes out of a `match` is whatever its arms make, which
/// only the checker works out; completion offers its members from that.
#[test]
fn a_matched_values_members_come_from_the_checker() {
    assert_eq!(complete(MATCHED), ["sail"]);
}

/// Where the checker did not check this text, completion infers the
/// receiver itself, as it always did — and has no rule for a `match`.
#[test]
fn without_the_checkers_types_completion_infers_the_receiver_itself() {
    saule_runtime::init();
    let offset = MATCHED.find('@').unwrap();
    let src = MATCHED.replace('@', "");
    let (patched, _) = splice_sentinel(&src, offset).unwrap();
    let module = parse_tolerant(&patched, None).unwrap();
    let _ = saule_semantic::analyze(&module);
    let found = Walk::run_checked(&module, None).expect("a member position");
    let Ctx::Member(recv, checked) = &found.ctx else {
        panic!("not a member position");
    };
    assert!(checked.is_none());
    assert!(member_items(recv, None, &found).is_empty());
}
