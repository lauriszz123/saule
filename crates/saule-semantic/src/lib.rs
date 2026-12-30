//! Semantic analysis for Saule — the pass that runs after parsing and
//! before type-checking. It catches everything that can be decided from
//! the structure of the program alone, without inferring types:
//!
//! * **Class/interface/enum registry build** — exposed publicly so later
//!   passes (the typechecker, future name-resolution work) consult one
//!   source of truth for what's declared. See [`registry`].
//! * **Definite-assignment** — every non-nullable instance field must be
//!   assigned `self.field = ...` inside the class's constructor, and every
//!   non-nullable `static local` field must carry a value in its
//!   declaration. See [`field_init`].
//! * **Control-flow validity** — `break` and `continue` are only valid
//!   inside loops; `return` is only valid inside functions.
//!
//! All diagnostics emitted live in [`SemanticError`]. The pipeline:
//!
//! ```text
//! lex → parse → semantic::analyze → typeck::check → interpret
//! ```
//!
//! makes [`analyze`] the gate that runs *first* once a `Module` is in hand;
//! a non-empty error list there means typechecking should be skipped (the
//! type pass assumes a structurally valid module).

use std::ops::Range;

use saule_ast::{Decl, Module, Stmt};

pub mod aliases;
pub mod binding;
pub mod builtins;
mod control_flow;
mod error;
mod field_init;
pub mod ops;
pub mod prelude;
pub mod registry;
pub mod rename;
mod resolve;
mod return_check;
mod return_infer;

pub use aliases::{
    AliasInfo, AliasRegistry, alias_scope, expand_aliases, exported_aliases, lookup_alias,
    with_aliases,
};
pub use binding::{Binding, Bindings, FunctionInfo, FunctionTable, ResolveTable, UpvalRef};
pub use error::SemanticError;
pub use registry::{
    ClassInfo, ClassRegistry, EnumInfo, EnumRegistry, FunctionRegistry, FunctionSig,
    InterfaceMethodRegistry, InterfaceRegistry, InterfaceTypeParamRegistry, MethodSig, Remote,
    VariableRegistry, VariantInfo, build_function_registry, build_registry,
    build_variable_registry, class_implements, class_implements_iterable, clear_registries,
    install_functions, install_registries, install_variables, interface_extends,
    interface_required_methods, interface_type_params, is_extern_interface, is_interface,
    is_subtype_named, lookup_const_field, lookup_field_type, lookup_function,
    lookup_interface_method, lookup_member, lookup_method, substitute_type_params,
    super_init_target, super_method_target, with_classes, with_enums, with_functions,
    with_interfaces, with_variables,
};
pub use rename::{foreign_name, is_foreign_name};
pub use resolve::module_constants;
pub use return_infer::infer_missing_returns;

/// Shared span helper. Submodules emit `miette::SourceSpan`s through this
/// so the conversion only lives in one place.
pub(crate) fn to_source_span(r: Range<usize>) -> miette::SourceSpan {
    (r.start, r.end.saturating_sub(r.start)).into()
}

/// Comparing two seeds for the thing that actually matters: whether an
/// importer would analyse any differently against one than the other.
///
/// Not `PartialEq`, because that is not the question. A seed carries
/// [`saule_ast::Param`]s, and a `Param` carries the span it occupied in the
/// file it was declared in — so editing a function body shifts the spans of
/// every declaration below it and makes two otherwise identical seeds
/// compare unequal. Nothing reads those spans through a registry (they point
/// into a *different* file's text than the one being analysed), and the
/// difference between "the same" and "the same but three characters further
/// down" is the difference between an editor that re-checks one file per
/// keystroke and one that re-checks twenty.
///
/// Deliberately conservative wherever it cannot be exact: a variant's
/// discriminant expression is compared with its span included, so an edit
/// above a valued enum reports a change that isn't one. That costs work;
/// the other kind of mistake would show stale diagnostics.
impl ModuleSeed {
    pub fn same_surface(&self, other: &ModuleSeed) -> bool {
        same_map(&self.classes, &other.classes, same_class)
            && self.interfaces == other.interfaces
            && same_map(&self.interface_methods, &other.interface_methods, |a, b| {
                same_map(a, b, same_method)
            })
            && same_map(&self.enums, &other.enums, same_enum)
            && same_map(&self.functions, &other.functions, same_function)
            && self.variables == other.variables
            // Whether an imported name may be assigned is part of what it
            // is: dropping `const` from an export clears its importers'
            // errors, and adding it raises them.
            && self.constants == other.constants
            && self.aliases == other.aliases
            && self.foreign_names == other.foreign_names
            && self.wildcard_names == other.wildcard_names
            // Spans and all: they lie in the importing file, which an edit
            // to an imported one does not move.
            && self.unexported == other.unexported
    }
}

fn same_map<V>(
    a: &std::collections::HashMap<String, V>,
    b: &std::collections::HashMap<String, V>,
    eq: impl Fn(&V, &V) -> bool,
) -> bool {
    a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|w| eq(v, w)))
}

/// A parameter as an importer sees it: its name, its type, whether it is
/// variadic, and whether it may be omitted. The default's *value* is the
/// declaring file's business — every cross-file reader asks only whether
/// there is one.
fn same_params(a: &[saule_ast::Param], b: &[saule_ast::Param]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.name == y.name
                && x.ty == y.ty
                && x.variadic == y.variadic
                && x.default.is_some() == y.default.is_some()
        })
}

fn same_method(a: &MethodSig, b: &MethodSig) -> bool {
    a.is_static == b.is_static
        && a.is_private == b.is_private
        && a.type_params == b.type_params
        && a.return_ty == b.return_ty
        && same_params(&a.params, &b.params)
}

fn same_function(a: &FunctionSig, b: &FunctionSig) -> bool {
    a.type_params == b.type_params
        && a.return_ty == b.return_ty
        && same_params(&a.params, &b.params)
}

fn same_class(a: &ClassInfo, b: &ClassInfo) -> bool {
    a.type_params == b.type_params
        && a.parent == b.parent
        && a.parent_args == b.parent_args
        && a.implements == b.implements
        && a.implements_args == b.implements_args
        && a.members == b.members
        && a.field_types == b.field_types
        && a.static_fields == b.static_fields
        && a.const_fields == b.const_fields
        && same_map(&a.methods, &b.methods, same_method)
}

fn same_enum(a: &EnumInfo, b: &EnumInfo) -> bool {
    a.type_params == b.type_params
        && same_map(&a.variants, &b.variants, |x, y| {
            same_params(&x.fields, &y.fields) && x.discriminant == y.discriminant
        })
}

/// Pre-built class / interface / enum metadata to splice into the
/// registry before analysing the current module. Used by embedders that
/// can resolve `import` statements (the interpreter's module loader)
/// to make imported classes' method signatures visible to the
/// typechecker.
///
/// Locally-declared symbols always win on a name collision: if a module
/// declares `class Json` *and* imports a `Json` from elsewhere, the
/// imported entry is ignored.
/// `Clone` so embedders can memoise a seed across requests: building one
/// means reading and parsing every reachable module, which the language
/// server was doing on every keystroke.
/// `PartialEq` so the database can tell a rebuilt seed that came out the
/// same from one that actually changed. Editing a function body in a
/// widely-imported module rebuilds every importer's seed to an identical
/// value; without the comparison every one of those importers would be
/// re-analysed on every keystroke.
#[derive(Default, Debug, Clone, PartialEq)]
pub struct ModuleSeed {
    pub classes: ClassRegistry,
    pub interfaces: InterfaceRegistry,
    /// Method signatures of the interfaces the imports bring in, keyed by
    /// the local name. Carried separately from `interfaces` for the same
    /// reason the registry is: that map's value type is the `extends` list
    /// and six LSP call sites destructure it.
    pub interface_methods: InterfaceMethodRegistry,
    /// Type parameters of the generic interfaces the imports bring in, keyed
    /// by the local name. Without them an imported `interface Box<T>` is
    /// taken for one that declares none, and `implements Box<integer>` is
    /// refused.
    pub interface_type_params: InterfaceTypeParamRegistry,
    pub enums: EnumRegistry,
    /// Signatures of the top-level `fn`s the imports bring in, keyed by the
    /// name they are bound to locally.
    pub functions: FunctionRegistry,
    /// Declared types of the `export name: T = value` module variables the
    /// imports bring in, keyed by their local name.
    pub variables: VariableRegistry,
    /// The local names of the `export const` values the imports bring in —
    /// and, in the REPL, of the `const`s earlier turns declared. None of
    /// them may be assigned here. A name this module declares itself is
    /// its own, constant or not, whatever the seed says.
    pub constants: std::collections::HashSet<String>,
    /// The `type` aliases the imports bring in, keyed by their local name,
    /// each already written out: what it stands for names no alias.
    pub aliases: AliasRegistry,
    /// Each class, enum and interface here, by its local name → what it is
    /// called where the module declares a type of that name itself. The
    /// seed is built from the imports alone, so that is only known when the
    /// two meet; see [`rename::foreign_name`].
    pub foreign_names: std::collections::HashMap<String, String>,
    /// Local names this module's `from "..." import *` statements bind,
    /// as enumerated by the embedder.
    ///
    /// `None` — the default — means "not enumerated", and the resolver
    /// falls back to suppressing undefined-name diagnostics in any module
    /// that globs. Embedders that can resolve every wildcard target (the
    /// interpreter's module loader, and through it the CLI and the LSP)
    /// pass `Some`, which keeps those diagnostics live.
    pub wildcard_names: Option<std::collections::HashSet<String>>,
    /// Names this module's `from "..." import a, b` statements ask for that
    /// the module they name does not export, in source order.
    ///
    /// Found by the same walk as everything else here, so it is read
    /// through the same sources: an unsaved buffer counts, and a change to
    /// the imported file makes the list out of date along with the seed.
    /// Nothing in this crate reads it. `saule check` and the editor report
    /// each one at its `import`, as `saule run` does when it gets there.
    pub unexported: Vec<UnexportedImport>,
}

/// One name an `import` asks for and does not get. See
/// [`ModuleSeed::unexported`].
#[derive(Debug, Clone, PartialEq)]
pub struct UnexportedImport {
    /// The name as the imported module would have had to export it.
    pub name: String,
    /// The module asked, as the program driver names it: the file's path.
    pub from: String,
    /// The whole `import` statement.
    pub span: std::ops::Range<usize>,
}

/// Run every semantic check on a parsed module. See [`analyze_with_seed`]
/// to also include metadata from imported modules.
/// The classes every program starts with. Their names cannot be declared
/// again; see `saule_runtime::stdlib::errors`, where they are written.
pub const BUILTIN_ERROR_CLASSES: [&str; 2] = ["Error", "RuntimeError"];

/// The class a thrown value is an instance of, or of a class below.
pub const ERROR_CLASS: &str = BUILTIN_ERROR_CLASSES[0];

pub fn analyze(module: &Module) -> Vec<SemanticError> {
    analyze_with_seed(module, ModuleSeed::default())
}

/// Like [`analyze`] but seeds the class / interface / enum registry with
/// metadata pre-collected from this module's imports. The seed augments
/// (but does not override) the metadata extracted from the current
/// module's own declarations.
pub fn analyze_with_seed(module: &Module, seed: ModuleSeed) -> Vec<SemanticError> {
    analyze_inner(module, seed, false).0
}

/// [`analyze_with_seed`], but also hands back what the resolver learned:
/// where every identifier binds, the slot each local occupies, and the exact
/// upvalue list of every closure.
///
/// The resolver already decides all of this in order to report
/// `UndefinedName`; it simply discarded the answer. Recovering it is what
/// lets the bytecode compiler turn a name into a register index, and what
/// lets closure capture be *exact* rather than the over-approximation
/// `saule-interpreter`'s `capture.rs` performs
/// (`VM_DESIGN.md` §7.1, §21.1 item 0.6).
///
/// **Precondition**: `module` has been through `saule_ast::assign_ids`.
/// Every module the parser produces has.
pub fn analyze_with_bindings(module: &Module, seed: ModuleSeed) -> (Vec<SemanticError>, Bindings) {
    let (errors, bindings) = analyze_inner(module, seed, true);
    (errors, bindings.unwrap_or_default())
}

fn analyze_inner(
    module: &Module,
    mut seed: ModuleSeed,
    collect_bindings: bool,
) -> (Vec<SemanticError>, Option<Bindings>) {
    // A type this module declares takes its name from an imported one that
    // has it. What the imports mention is still the imported one.
    let declared = module
        .stmts
        .iter()
        .filter_map(|stmt| match &stmt.value {
            Stmt::Decl(d) => match &d.value {
                Decl::Class { name, .. }
                | Decl::Interface { name, .. }
                | Decl::Enum { name, .. } => Some(name.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    seed.yield_to(&declared);

    let wildcard_names = seed.wildcard_names;
    let seed_constants = seed.constants;

    // Aliases first, since every pass below reads types. They are written
    // out on a copy: the caller's tree keeps the names as they were typed.
    // A module with no alias in scope — most of them — is analysed as it
    // stands, with no copy made.
    let (alias_scope, mut errors) = aliases::alias_scope(module, &seed.aliases);
    let rewritten;
    let module = if alias_scope.is_empty() {
        module
    } else {
        let mut copy = module.clone();
        errors.extend(aliases::expand_aliases(&mut copy, &alias_scope));
        rewritten = copy;
        &rewritten
    };

    let (mut reg, mut ifaces, mut enums, mut iface_methods, mut iface_params) =
        build_registry(module);
    // This module's own declaration of a name wins, as for the others.
    for (name, params) in seed.interface_type_params {
        iface_params.entry(name).or_insert(params);
    }
    // A type this module declares wins over an imported one of the same
    // name *whatever kind either is*. Each registry already keeps its own
    // entry over the seed's; this is the cross-kind half. Without it a
    // module's own `enum Event` lost to the class `Event` a package brings
    // in (`seed_package_types` adds a package's types even when they were
    // not imported by name), and `Event.Other` was looked up on the class.
    let own: std::collections::HashSet<String> = reg
        .keys()
        .chain(ifaces.keys())
        .chain(enums.keys())
        .cloned()
        .collect();
    for (name, info) in seed.classes {
        if !own.contains(&name) {
            reg.entry(name).or_insert(info);
        }
    }
    for (name, ext) in seed.interfaces {
        if !own.contains(&name) {
            ifaces.entry(name).or_insert(ext);
        }
    }
    for (name, sigs) in seed.interface_methods {
        if !own.contains(&name) {
            iface_methods.entry(name).or_insert(sigs);
        }
    }
    for (name, info) in seed.enums {
        if !own.contains(&name) {
            enums.entry(name).or_insert(info);
        }
    }
    // Embedder-provided builtins (e.g. stdlib value types). User
    // declarations and seed entries take precedence.
    let built = builtins::snapshot();
    for (name, info) in built.classes {
        // The two error classes are the exception: a module that declares
        // one of those names is told so below, and everything else in it is
        // still checked against the class every program has. Letting the
        // declaration win would report each `e.message` in the file as well.
        if BUILTIN_ERROR_CLASSES.contains(&name.as_str()) {
            ifaces.remove(&name);
            enums.remove(&name);
            reg.insert(name, info);
            continue;
        }
        reg.entry(name).or_insert(info);
    }
    for (name, ext) in built.interfaces {
        ifaces.entry(name).or_insert(ext);
    }
    for (name, info) in built.enums {
        enums.entry(name).or_insert(info);
    }
    let mut funcs = build_function_registry(module);
    for (name, sig) in seed.functions {
        funcs.entry(name).or_insert(sig);
    }
    let mut vars = build_variable_registry(module);
    for (name, ty) in seed.variables {
        vars.entry(name).or_insert(ty);
    }
    // Everything a body could read is in `reg` by now — this module's own
    // declarations, the seed's imports, the embedder's builtins — so this
    // is the first point at which an unannotated `return self.field` can be
    // typed, and the last before the registries are handed downstream.
    return_infer::infer_missing_returns(module, &mut reg, &ifaces, &enums, &mut funcs);

    install_registries(reg, ifaces, enums, iface_methods, iface_params);
    install_functions(funcs);
    install_variables(vars);
    aliases::install_aliases(alias_scope);

    // `Error` and `RuntimeError` are every program's, and one meaning each:
    // the `catch e: Error` of one module has to take what another threw.
    for stmt in &module.stmts {
        if let Stmt::Decl(d) = &stmt.value {
            let name = match &d.value {
                Decl::Class { name, .. }
                | Decl::Interface { name, .. }
                | Decl::Enum { name, .. }
                | Decl::TypeAlias { name, .. } => name,
                _ => continue,
            };
            if BUILTIN_ERROR_CLASSES.contains(&name.as_str()) {
                // The declaration's first words, not the whole of its body.
                let head = d.span.start + "class ".len() + name.len();
                errors.push(SemanticError::BuiltinTypeRedeclared {
                    name: name.clone(),
                    span: to_source_span(d.span.start..head.min(d.span.end)),
                });
            }
        }
    }

    // Definite assignment on every class declaration.
    for stmt in &module.stmts {
        if let Stmt::Decl(d) = &stmt.value
            && let Decl::Class { name, members, .. } = &d.value
        {
            field_init::check_class(name, members, &mut errors);
        }
    }

    // Control-flow validity over every executable region.
    control_flow::check_module(module, &mut errors);

    // Every function/method with a non-nullable return type must actually
    // return on every reachable path (catches the "fell off the end →
    // implicit nil" bug at compile time).
    return_check::check_module(module, &mut errors);

    // Name resolution + a bundle of structural checks
    // (self/super placement, variadic param shape, arg ordering, for-in
    // arity). Walks the AST once, sharing scope state across the checks.
    let bindings = resolve::check(
        module,
        wildcard_names.as_ref(),
        &seed_constants,
        &mut errors,
        collect_bindings,
    );

    (errors, bindings)
}
