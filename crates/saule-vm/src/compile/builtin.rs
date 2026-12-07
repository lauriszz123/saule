//! The classes every program starts with: `Error` and `RuntimeError`.
//!
//! They are written in Saule (`saule_runtime::stdlib::errors::SOURCE`) and
//! are ordinary classes to everything that comes after. What is particular
//! about them is where they go: at the front of the program's class table,
//! before the first module's own classes, so that
//!
//! - `class Refused extends Error` finds its parent in the table, as it
//!   would find a class of the program's own, and its fields and vtable
//!   extend the parent's real ones;
//! - `Error` and `RuntimeError` mean the same class in every module, with
//!   nothing imported;
//! - the VM knows where `RuntimeError` is when it has a failure to hand to
//!   a `catch`.
//!
//! The first module of a program to be compiled carries their one method,
//! `Error.init`, in its chunk. Which module that is does not matter: a
//! class records the module its protos are in.
//!
//! **Nothing here runs the front end.** This is called in the middle of
//! compiling a module, and code generation reads what the checker left for
//! *that* module (which interfaces are `extern`, for one). Checking the
//! built-in source at this point would replace it. So the layouts come from
//! the layout pass, which reads only the tree, and `Error.init`, two
//! instructions long, is written out below; a test compiles the source the
//! ordinary way and holds the two to be the same.

use crate::chunk::{Chunk, ClassIdx, Proto};
use crate::op::{Instruction, Op};

use super::layout::{self, Layouts};
use super::{CompileError, Tables};

/// `Error`'s place in every program's class table.
pub const ERROR: ClassIdx = 0;

/// `RuntimeError`'s.
pub const RUNTIME_ERROR: ClassIdx = 1;

/// `Error.init(message)`: `self.message = message`.
///
/// `self` is register 0 and `message` register 1; `message` is the class's
/// first field, slot 0.
fn init_proto() -> Proto {
    Proto::new(
        Some("Error.init"),
        2,
        2,
        vec![
            Instruction::abc(Op::SETF, 0, 0, 1),
            Instruction::abc(Op::RET0, 0, 0, 0),
        ],
    )
}

/// Put the built-in classes at the front of `tables`, with their one proto
/// in `chunk`. Does nothing when a module compiled earlier already has.
pub(super) fn seed(
    chunk: &mut Chunk,
    tables: &mut Tables,
    module_index: usize,
) -> Result<(), CompileError> {
    if tables.builtins_seeded {
        return Ok(());
    }
    tables.builtins_seeded = true;
    debug_assert!(
        tables.classes.is_empty(),
        "the built-in classes are the first in the table"
    );

    use saule_runtime::stdlib::errors;

    // Fields and vtable slots, by the pass that lays out every class.
    let module = errors::module();
    layout::build(
        &module,
        &mut tables.classes,
        &mut tables.interfaces,
        &Layouts::default(),
    )?;
    debug_assert_eq!(&*tables.classes[ERROR as usize].name, errors::ERROR);
    debug_assert_eq!(
        &*tables.classes[RUNTIME_ERROR as usize].name,
        errors::RUNTIME_ERROR
    );

    // The one method, in the slot the layout pass gave it. `RuntimeError`
    // inherits it: the same proto, owned by `Error`.
    let init = chunk.add_proto(init_proto());
    for class in &mut tables.classes[..=RUNTIME_ERROR as usize] {
        let slot = class.vindex["init"] as usize;
        class.vtable[slot] = init;
        class.vowner[slot] = ERROR;
        class.module = module_index;
    }

    // What a call needs to bind `Error(message: "…")` by name.
    for stmt in &module.stmts {
        let saule_ast::Stmt::Decl(decl) = &stmt.value else {
            continue;
        };
        let saule_ast::Decl::Class { name, members, .. } = &decl.value else {
            continue;
        };
        let Some(class) = tables.classes.iter().position(|c| &*c.name == name.as_str()) else {
            continue;
        };
        for member in members {
            if let saule_ast::ClassMember::Method(method) = &member.value {
                tables.method_params.insert(
                    (class as ClassIdx, method.name.clone()),
                    method.params.clone(),
                );
            }
        }
    }
    Ok(())
}

/// What a module can name without importing it, under what its imports
/// already brought in: an imported class called `Error` is the one the
/// module means.
pub(super) fn in_scope(imported: &Layouts) -> Layouts {
    use saule_runtime::stdlib::errors;

    let mut seen = imported.clone();
    seen.index.entry(errors::ERROR.to_string()).or_insert(ERROR);
    seen.index
        .entry(errors::RUNTIME_ERROR.to_string())
        .or_insert(RUNTIME_ERROR);
    seen
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `init_proto` is `Error.init` as the compiler compiles it. Written out
    /// by hand so that seeding runs no front end; held to the real thing
    /// here, where running one disturbs nothing.
    #[test]
    fn the_written_out_init_is_what_the_compiler_makes() {
        use saule_runtime::stdlib::errors;

        // Under other names: `Error` itself cannot be declared.
        let source = errors::SOURCE
            .replace("RuntimeError", "Lower")
            .replace("Error", "Upper");
        let tokens = saule_lexer::Lexer::new(&source).tokenize().expect("lex");
        let module = saule_parser::parse(tokens).expect("parse");
        let chunk = crate::compile::compile(&module, "<built-in>", &source).expect("compile");

        let upper = chunk
            .classes
            .iter()
            .position(|c| &*c.name == "Upper")
            .expect("the class is in the table");
        let slot = chunk.classes[upper].vindex["init"] as usize;
        let compiled = chunk.proto(chunk.classes[upper].vtable[slot]);
        let written = init_proto();

        assert_eq!(compiled.code, written.code);
        assert_eq!(compiled.n_params, written.n_params);
        assert_eq!(compiled.max_regs, written.max_regs);
        assert_eq!(compiled.is_variadic, written.is_variadic);
        assert_eq!(compiled.name.as_deref(), Some("Upper.init"));
        assert_eq!(compiled.owner_class, written.owner_class);
        assert!(compiled.upvals.is_empty() && compiled.protos.is_empty());
        assert!(compiled.handlers.is_empty() && compiled.paths.is_empty());

        // And the classes are where the VM looks for them.
        assert_eq!(&*chunk.classes[ERROR as usize].name, errors::ERROR);
        assert_eq!(
            &*chunk.classes[RUNTIME_ERROR as usize].name,
            errors::RUNTIME_ERROR
        );
        assert_eq!(chunk.classes[RUNTIME_ERROR as usize].parent, Some(ERROR));
        assert_eq!(chunk.classes[upper].layout.names(), chunk.classes[0].layout.names());
    }
}
