//! Standard library wiring.
//!
//! The stdlib is shipped as a set of [`crate::native_packages::NativePackage`]s.
//! Each module here exposes a `pub static *_PACKAGE: NativePackage` that
//! describes its bindings, type signatures, and auto-prelude policy.
//! Registering them with `native_packages::register` is the only thing
//! [`register_builtin_packages`] does.
//!
//! Embedders get four orthogonal hooks the rest of the runtime drives off
//! of:
//!
//! * [`crate::native_packages::install_auto_prelude`] — fired by
//!   [`crate::prelude::Prelude::with_std`] via [`install_std`].
//! * [`saule_typeck::sigs::set_initializer`] — [`register_all_sigs`]
//!   walks every registered package's `register_sigs`.
//! * [`saule_semantic::builtins::set_provider`] —
//!   [`builtin_registries`] returns the aggregated builtins.
//! * [`saule_semantic::prelude::set_provider`] — [`all_prelude_names`]
//!   returns the aggregated auto-prelude names.

use std::cell::RefCell;
use std::rc::Rc;

use crate::prelude::Prelude;
use crate::value::{NativeFn, Value};

pub mod bytes;
pub mod core;
pub mod coroutine;
pub mod errors;
pub mod io;
#[cfg(any(unix, windows))]
pub mod ipc;
pub mod iter;
pub mod math;
#[cfg(any(unix, windows))]
pub mod net;
pub mod ops;
pub mod os;
/// Lua-style patterns, backing `String.match`, `String.gmatch` and
/// `String.gsub`. Not a package of its own — it has no Saule-visible surface.
pub mod pattern;
pub mod process;
pub mod project;
#[cfg(any(unix, windows))]
pub mod pty;
pub mod sigs;
pub mod string;
pub mod table;
pub mod testing;
pub mod version;

/// Install every `auto_prelude` package's bindings into `env`. Called
/// by [`crate::prelude::Prelude::with_std`]. Third-party packages
/// registered via [`crate::native_packages::register`] also flow through
/// here.
pub fn install_std(env: &Rc<RefCell<Prelude>>) {
    crate::native_packages::install_auto_prelude(env);
}

/// Register every built-in native package. Called from [`crate::init`]
/// after the typeck/semantic providers are installed. Each package's
/// `register_sigs` and `builtins` thunks fire on registration so the
/// typechecker sees them right away; the `exports` list is folded into
/// the prelude-name aggregator if `auto_prelude` is on.
pub fn register_builtin_packages() {
    use crate::native_packages::register;
    register(&core::CORE_PACKAGE);
    register(&bytes::BYTES_PACKAGE);
    register(&iter::ITER_PACKAGE);
    register(&ops::OPS_PACKAGE);
    register(&math::MATH_PACKAGE);
    register(&string::STRING_PACKAGE);
    register(&table::TABLE_PACKAGE);
    register(&io::IO_PACKAGE);
    register(&os::OS_PACKAGE);
    register(&project::PROJECT_PACKAGE);
    register(&version::VERSION_PACKAGE);
    register(&coroutine::COROUTINE_PACKAGE);
    register(&errors::ERRORS_PACKAGE);
    register(&testing::TESTING_PACKAGE);
    #[cfg(any(unix, windows))]
    register(&ipc::IPC_PACKAGE);
    #[cfg(any(unix, windows))]
    register(&pty::PTY_PACKAGE);
    #[cfg(any(unix, windows))]
    register(&net::NET_PACKAGE);
}

/// Walk every registered package and let it register its native
/// signatures with `saule-typeck`. Wired into the lazy initializer in
/// [`crate::init`] so typecheck-only passes see them without needing
/// the runtime environment to have been built first.
pub fn register_all_sigs() {
    for pkg in crate::native_packages::all() {
        (pkg.register_sigs)();
    }
    // Dynamically-discovered native packages register their signatures from
    // the parsed manifests so `Pkg.method(...)` type-checks before the
    // shared library is ever loaded.
    crate::dynamic_packages::register_sigs();
}

/// Synthetic `ClassInfo` / `EnumInfo` entries for stdlib value types
/// (e.g. `FsInfo`, `FsKind`) contributed by registered packages.
/// Installed via [`saule_semantic::builtins::set_provider`] in
/// [`crate::init`].
pub fn builtin_registries() -> saule_semantic::builtins::Builtins {
    crate::native_packages::aggregated_builtins()
}

/// Every identifier registered `auto_prelude` packages inject into the
/// global prelude. Consumed by `saule-semantic`'s name resolver so
/// references like `print`, `Math`, `Iterable`, … aren't flagged as
/// undefined.
pub fn all_prelude_names() -> Vec<&'static str> {
    crate::native_packages::aggregated_prelude()
}

pub(crate) fn define_native(
    env: &Rc<RefCell<Prelude>>,
    name: &'static str,
    func: fn(&[Value]) -> Result<Value, String>,
) {
    env.borrow_mut().define(
        name.to_string(),
        Value::Native(Rc::new(NativeFn::new(name, func))),
    );
}

// ── Argument errors ─────────────────────────────────────────────────────────
//
// One wording for every built-in, so a reader learns it once: which argument,
// of which function, what it had to be, and what it was. The runtime turns
// the message into a diagnostic whose help line shows the function's
// documented signature (`RuntimeError::native`), so these don't repeat it.

/// "argument 2 of `String.rep` must be an `integer`, got a `string`". `want`
/// is written with its article: "a `string`", "a function".
pub(crate) fn wrong_arg(name: &str, idx: usize, want: &str, got: &Value) -> String {
    format!(
        "argument {} of `{name}` must be {want}, got {}",
        idx + 1,
        crate::error::a_type(got.type_name())
    )
}

/// "`String.rep` is missing argument 2".
pub(crate) fn missing_arg(name: &str, idx: usize) -> String {
    format!("`{name}` is missing argument {}", idx + 1)
}

fn arguments(n: usize) -> &'static str {
    if n == 1 { "argument" } else { "arguments" }
}

pub(crate) fn expect_arity(name: &str, args: &[Value], expected: usize) -> Result<(), String> {
    if args.len() != expected {
        return Err(format!(
            "`{name}` takes {expected} {}, got {}",
            arguments(expected),
            args.len()
        ));
    }
    Ok(())
}

pub(crate) fn expect_min_arity(name: &str, args: &[Value], min: usize) -> Result<(), String> {
    if args.len() < min {
        return Err(format!(
            "`{name}` takes at least {min} {}, got {}",
            arguments(min),
            args.len()
        ));
    }
    Ok(())
}
