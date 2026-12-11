//! Incremental REPL session over a persistent bytecode [`Vm`].
//!
//! Each turn runs the real Saule pipeline — lex → parse → semantic → typeck →
//! bytecode compile → VM execute — against a single persistent [`Vm`] without
//! replaying earlier turns. Side effects run once, closures capture live
//! session bindings, mutable tables/instances/coroutines stay alive across
//! turns, and errors roll back atomically without corrupting prior state.
//!
//! - `turn.rs`     one turn, end to end: read, check, run, show its value
//! - `stage.rs`    compiling a turn and the modules it imports first
//! - `commit.rs`   keeping a turn's names, or none of a failed turn's
//! - `inspect.rs`  `:type`, `:env` and Tab completion
//! - `format.rs`   values and signatures as the REPL prints them

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use miette::{NamedSource, Report};
use saule_ast::{Module, Param};
use saule_lexer::LexerError;
use saule_parser::ParseError;
use saule_runtime::{RuntimeError, Value};
use saule_semantic::ModuleSeed;

use crate::Vm;
use crate::compile::layout::Layouts;
use crate::compile::{CompileError, Tables, compile_into};
use crate::program::{Export, ProgramError};
use crate::vm::trace::StackTrace;

mod commit;
mod format;
mod inspect;
mod stage;
mod turn;

#[cfg(test)]
mod tests;

pub use format::format_value;

/// What a single REPL turn produced.
#[derive(Debug)]
pub struct EvalOutcome {
    /// Result value to print, or `None` when the turn ended with a statement
    /// or with a void (`nil`-returning) function call.
    pub value: Option<Value>,
    /// Static type of the final expression, if known.
    pub ty: Option<String>,
}

/// Error returned by [`ReplSession::eval`], [`ReplSession::load_file`], or
/// [`ReplSession::type_of`].
#[derive(Debug)]
pub struct ReplError {
    pub reports: Vec<Report>,
    pub trace: StackTrace,
}

impl ReplError {
    fn from_report(report: Report) -> Self {
        ReplError {
            reports: vec![report],
            trace: StackTrace::default(),
        }
    }

    fn message(msg: impl Into<String>) -> Self {
        ReplError {
            reports: vec![miette::miette!("{}", msg.into())],
            trace: StackTrace::default(),
        }
    }
}

impl std::fmt::Display for ReplError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (i, r) in self.reports.iter().enumerate() {
            if i > 0 {
                writeln!(f)?;
            }
            write!(f, "{r}")?;
        }
        Ok(())
    }
}

/// Kind of binding shown by `:env`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvKind {
    Var,
    /// A variable declared `const`.
    Const,
    Function,
    Class,
    Enum,
    Interface,
    Alias,
    Import,
}

impl EnvKind {
    pub fn label(self) -> &'static str {
        match self {
            EnvKind::Var => "local",
            EnvKind::Const => "const",
            EnvKind::Function => "fn",
            EnvKind::Class => "class",
            EnvKind::Enum => "enum",
            EnvKind::Interface => "interface",
            EnvKind::Alias => "type",
            EnvKind::Import => "import",
        }
    }
}

/// One session binding reported by [`ReplSession::env_entries`].
#[derive(Debug, Clone)]
pub struct EnvEntry {
    pub name: String,
    pub kind: EnvKind,
    pub detail: String,
}

/// Persistent incremental Saule REPL session.
pub struct ReplSession {
    vm: Vm,
    tables: Tables,
    seed: ModuleSeed,
    layouts: Layouts,
    /// Session name -> live program-global module slot.
    slots: HashMap<String, u16>,
    /// Session variable names (bound via `local` / `export` variable), kept so
    /// subsequent turns mark them in `Compiler::shadowed_names`.
    var_names: HashSet<String>,
    /// Declared parameters of top-level functions defined or imported in prior
    /// turns, for named/default argument binding across turns.
    fn_params: HashMap<String, Vec<Param>>,
    /// Folded native package exports imported in prior turns.
    native_imports: HashMap<String, Value>,
    /// Canonical path -> unit index in `imported_paths` / `imported_exports`,
    /// so importing a module more than once reuses its compiled exports without
    /// re-running its top-level side effects.
    imported_index: HashMap<PathBuf, usize>,
    imported_paths: Vec<PathBuf>,
    imported_exports: Vec<HashMap<String, Export>>,
    /// Base directory for resolving relative `import` statements.
    dir: PathBuf,
    /// Monotonic counter for naming interactive turns (`<repl:1>`, ...).
    turn: usize,
}

impl ReplSession {
    /// Start a new REPL session whose relative imports resolve from `dir`.
    pub fn new(dir: PathBuf) -> Result<Self, CompileError> {
        Self::stopped_by(dir, Arc::new(AtomicBool::new(false)))
    }

    /// [`new`](Self::new), whose turns `flag` stops.
    fn stopped_by(dir: PathBuf, flag: Arc<AtomicBool>) -> Result<Self, CompileError> {
        saule_runtime::init();

        // Compile an empty bootstrap chunk so `Error` and `RuntimeError` are
        // seeded into `tables` and the VM is always ready to run turns.
        let empty = Module { stmts: Vec::new() };
        let (_, bindings) = saule_semantic::analyze_with_bindings(&empty, ModuleSeed::default());
        let (_, types) = saule_typeck::check_with_types(&empty);
        let mut tables = Tables::default();
        let (mut boot, _) = compile_into(
            &empty,
            "<repl>",
            "",
            &bindings,
            &types,
            &Layouts::default(),
            &mut tables,
            true,
            Vec::new(),
            0,
            HashMap::new(),
        )?;
        boot.classes = Rc::new(tables.classes.clone());
        boot.interfaces = Rc::new(tables.interfaces.clone());
        boot.enums = Rc::new(tables.enums.clone());
        let vm = Vm::stopped_by(vec![Rc::new(boot)], flag);

        let seed = ModuleSeed {
            wildcard_names: Some(HashSet::new()),
            ..ModuleSeed::default()
        };

        Ok(ReplSession {
            vm,
            tables,
            seed,
            layouts: Layouts::default(),
            slots: HashMap::new(),
            var_names: HashSet::new(),
            fn_params: HashMap::new(),
            native_imports: HashMap::new(),
            imported_index: HashMap::new(),
            imported_paths: Vec::new(),
            imported_exports: Vec::new(),
            dir,
            turn: 0,
        })
    }

    pub fn working_dir(&self) -> &Path {
        &self.dir
    }

    /// Clear all bindings, classes, enums, and imports and start fresh.
    /// The interrupt flag is the same one, so a handler holding it still
    /// stops the new session's turns.
    pub fn reset(&mut self) -> Result<(), CompileError> {
        *self = ReplSession::stopped_by(self.dir.clone(), self.interrupt_flag())?;
        Ok(())
    }

    /// The flag that stops the turn running now: set it — from a signal
    /// handler, another thread — and the turn fails with
    /// [`RuntimeError::Interrupted`] at its next jump back or call, however
    /// long it would have run. The session is then as after any failed
    /// turn. Each turn starts with it clear and clears it when it ends.
    pub fn interrupt_flag(&self) -> Arc<AtomicBool> {
        self.vm.interrupt_flag()
    }

    /// Evaluate a Saule snippet as the next interactive turn.
    pub fn eval(&mut self, source: &str) -> Result<EvalOutcome, ReplError> {
        self.turn += 1;
        let label = format!("<repl:{}>", self.turn);
        let dir = self.dir.clone();
        self.interruptible(|s| s.eval_in(&label, source, &dir))
    }

    /// Run a turn with the interrupt flag clear when it starts and when it
    /// ends: a Ctrl-C that lands as the last turn finished — or while the
    /// prompt was waiting — must not stop this one.
    fn interruptible<T>(&mut self, turn: impl FnOnce(&mut Self) -> T) -> T {
        let flag = self.vm.interrupt_flag();
        flag.store(false, Ordering::Relaxed);
        let out = turn(self);
        flag.store(false, Ordering::Relaxed);
        out
    }

    /// Read and execute a `.sau` file into the current REPL session, resolving
    /// its relative imports from the file's parent directory.
    pub fn load_file(&mut self, path: &Path) -> Result<EvalOutcome, ReplError> {
        let source = std::fs::read_to_string(path)
            .map_err(|e| ReplError::message(format!("could not read `{}`: {e}", path.display())))?;
        let label = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let dir = path
            .canonicalize()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .or_else(|| path.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| self.dir.clone());
        self.interruptible(|s| s.eval_in(&label, &source, &dir))
    }
}

/// Returns `true` when `source` is syntactically incomplete (needs more lines
/// before execution) — e.g. an unclosed `fn`/`if`/`while`/`for`/`class`/`enum`/
/// `match`/`try` block, unclosed `(`/ `[` / `{`, unterminated block comment,
/// or multi-line string literal.
///
/// Uses the real Saule lexer and parser so single-line lambdas (`fn(x) => x`),
/// function types (`fn(integer) -> integer`), `repeat ... until`, and nested
/// constructs are all detected with 100% grammar fidelity.
pub fn is_incomplete(source: &str) -> bool {
    if source.trim().is_empty() {
        return false;
    }
    let tokens = match saule_lexer::Lexer::new(source).tokenize() {
        Ok(t) => t,
        Err(
            LexerError::UnterminatedBlockComment { .. }
            | LexerError::UnterminatedString(_)
            | LexerError::UnterminatedLongString { .. },
        ) => {
            return true;
        }
        Err(_) => return false,
    };
    match saule_parser::parse(tokens) {
        Ok(_) => false,
        Err(ParseError::Eof { .. }) => true,
        Err(ParseError::Expected { found, .. }) => found == "end of input",
        Err(_) => false,
    }
}

/// A runtime failure as a report, drawn against the turn that ran.
///
/// A failure inside a function an earlier turn declared arrives anchored in
/// that turn (`RuntimeError::InModule`), which is right, but its wrapper is
/// worded for a file a program imported: "runtime error in `<repl:3>`" around
/// the actual error. An earlier turn is not something the user imported, so
/// the error is shown on its own, still drawn against the turn it points at.
/// A `:load`ed or imported file keeps the wrapper, which names a real file.
fn runtime_report(e: RuntimeError, label: &str, source: &str) -> Report {
    match e {
        RuntimeError::InModule {
            module_label,
            inner,
        } if module_label.starts_with("<repl:") => Report::new_boxed(inner),
        e => Report::new(e).with_source_code(NamedSource::new(label, source.to_string())),
    }
}

/// Every diagnostic a pass found, each drawn against the turn.
fn reports<E>(errors: Vec<E>, label: &str, source: &str) -> ReplError
where
    E: miette::Diagnostic + Send + Sync + 'static,
{
    ReplError {
        reports: errors
            .into_iter()
            .map(|e| Report::new(e).with_source_code(NamedSource::new(label, source.to_string())))
            .collect(),
        trace: StackTrace::default(),
    }
}

fn with_source<E>(err: E, label: &str, source: &str) -> ReplError
where
    E: miette::Diagnostic + Send + Sync + 'static,
{
    ReplError::from_report(
        Report::new(err).with_source_code(NamedSource::new(label, source.to_string())),
    )
}

fn program_error_to_repl(err: ProgramError, label: &str, source: &str) -> ReplError {
    match err {
        ProgramError::Entry(diag) => ReplError::from_report(Report::new(*diag)),
        other => with_source(other, label, source),
    }
}
