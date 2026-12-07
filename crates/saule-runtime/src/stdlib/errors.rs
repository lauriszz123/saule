//! `Error` and `RuntimeError`: the two classes every program starts with.
//!
//! ```text
//! class Error
//!   message: string
//!   fn init(message: string)
//! end
//!
//! class RuntimeError extends Error
//! end
//! ```
//!
//! `Error` is what an error is: a program's own errors extend it, and
//! `catch e: Error` takes any of them.
//!
//! `RuntimeError` is the failure the program did not throw: an integer
//! divided by zero, a `!` on `nil`, a read of an element that is not there,
//! a built-in function refusing its argument, `error(msg)`, a failed
//! `assert`. It has no value of its own, so it arrives as an instance of
//! this class. `catch e: RuntimeError` takes it, and so do `catch e: Error`
//! and `catch e: any`. `catch e: string` does not: a handler written for a
//! thrown string should not swallow a mistake in the program by accident.
//!
//! The classes are written in Saule, in [`SOURCE`], and are ordinary
//! classes in every respect: the compiler puts them at the front of each
//! program's class table, where a `class Refused extends Error` finds its
//! parent as it would find one of the program's own. What is here is the
//! source, what the checker is told about it, and how one prints.

use std::cell::RefCell;
use std::rc::Rc;

use crate::native_packages::NativePackage;
use crate::prelude::Prelude;
use crate::value::InstanceObject;

/// The class every error extends.
pub const ERROR: &str = "Error";

/// The class of a failure the program did not throw.
pub const RUNTIME_ERROR: &str = "RuntimeError";

/// The field an error's text is in.
pub const MESSAGE: &str = "message";

/// The two classes, as a program would declare them.
///
/// `Error` first: the compiler gives them the first two places in the class
/// table in this order, and the VM finds `RuntimeError` at the second.
///
/// The `---` blocks are what an editor shows for the names: these classes
/// are declared in no file a reader could open.
pub const SOURCE: &str = "\
--- The class of everything that is thrown. It is in every program, with
--- nothing to import.
---
--- A program's own errors extend it, and `catch e: Error` takes any of
--- them. An error prints as its class and its message.
class Error
  --- What went wrong.
  message: string

  --- An error saying `message`.
  fn init(message: string)
    self.message = message
  end
end

--- A failure the program did not `throw`: `error`, a failed `assert`, an
--- integer divided by zero, a `!` on `nil`, a read of a table element that
--- is not there, a built-in function refusing its argument.
---
--- It extends `Error`, so `catch e: Error` takes it too.
class RuntimeError extends Error
end
";

/// Auto-prelude'd: an error is a language facility.
///
/// The exports are the two names, so that the resolver knows them without
/// an import. Nothing is defined under them here: a program reaches the
/// classes through its class table, where the compiler put them.
pub static ERRORS_PACKAGE: NativePackage = NativePackage {
    name: "runtimeerror",
    version: saule_version::VERSION,
    install,
    exports: &[ERROR, RUNTIME_ERROR],
    register_sigs,
    builtins: error_builtins,
    auto_prelude: true,
};

/// [`SOURCE`], parsed. It is the same text every time, so a failure here is
/// a mistake in this file, not in a program.
pub fn module() -> saule_ast::Module {
    let tokens = saule_lexer::Lexer::new(SOURCE)
        .tokenize()
        .expect("the built-in error classes lex");
    saule_parser::parse(tokens).expect("the built-in error classes parse")
}

/// What an error prints as: `Refused: the account is frozen`.
///
/// For an instance of `Error` or of a class below it, when its class has
/// not said otherwise by having a `toString`. `None` for anything else.
pub(crate) fn message_of(inst: &InstanceObject) -> Option<String> {
    // The top of the chain is `Error`, with `message` as its first field.
    let mut root = Rc::clone(&inst.class);
    while let Some(parent) = root.parent.clone() {
        root = parent;
    }
    if root.name != ERROR || root.layout.slot(MESSAGE) != Some(0) {
        return None;
    }
    match inst.fields.first() {
        Some(crate::value::Value::Str(s)) => Some(format!("{}: {}", inst.class.name, s)),
        _ => None,
    }
}

pub fn install(_env: &Rc<RefCell<Prelude>>) {}

/// Native signatures: none. The classes are described to the checker by
/// [`error_builtins`].
pub fn register_sigs() {}

/// The two classes as the checker sees them: read off [`SOURCE`], so the
/// fields and the constructor it knows are the ones that are compiled.
fn error_builtins() -> saule_semantic::builtins::Builtins {
    let (classes, ..) = saule_semantic::registry::build_registry(&module());
    saule_semantic::builtins::Builtins {
        classes,
        ..Default::default()
    }
}
