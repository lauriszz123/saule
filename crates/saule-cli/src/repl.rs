//! `saule repl` — interactive read-eval-print loop over a persistent bytecode
//! VM ([`saule_vm::repl::ReplSession`]).
//!
//! When standard input is a terminal, the session runs with line editing,
//! persistent history (`~/.saule/repl_history`, or `$SAULE_HOME/repl_history`),
//! multiline prompts (`> ` / `.. `) and Tab completion over session bindings,
//! prelude globals, Saule keywords and `:commands`. When standard input is a
//! pipe or file, it reads plain lines without a banner or prompts so scripted
//! sessions and tests get clean output.

use std::cell::RefCell;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process;
use std::rc::Rc;

use rustyline::completion::{Completer, Pair};
use rustyline::error::ReadlineError;
use rustyline::highlight::Highlighter;
use rustyline::hint::Hinter;
use rustyline::history::DefaultHistory;
use rustyline::validate::Validator;
use rustyline::{Context, Editor, Helper};
use saule_vm::repl::{EnvKind, ReplError, ReplSession, format_value, is_incomplete};

use crate::cli::ReplArgs;
use crate::run::print_stack_trace;

mod ctrl_c;

/// Saule keywords (from `saule-lexer`) plus primitive type names, offered by
/// Tab completion alongside live session bindings and prelude globals.
const KEYWORDS: &[&str] = &[
    "and",
    "any",
    "as",
    "boolean",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "do",
    "else",
    "elseif",
    "end",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "float",
    "fn",
    "for",
    "from",
    "if",
    "implements",
    "import",
    "in",
    "integer",
    "interface",
    "is",
    "local",
    "match",
    "nil",
    "not",
    "or",
    "repeat",
    "return",
    "self",
    "static",
    "string",
    "super",
    "table",
    "then",
    "throw",
    "true",
    "try",
    "type",
    "until",
    "when",
    "while",
];

const META_COMMANDS: &[&str] = &[
    ":help", ":type", ":env", ":load", ":reset", ":clear", ":quit",
];

const PROMPT_PRIMARY: &str = "> ";
const PROMPT_CONTINUE: &str = ".. ";

/// Entry point for `saule repl [TARGET]`.
pub(crate) fn cmd_repl(args: ReplArgs) {
    let (session_dir, preload) = resolve_target(args.target);

    let mut session = match ReplSession::new(session_dir) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("error: failed to initialise REPL session: {err}");
            process::exit(1);
        }
    };
    ctrl_c::install(session.interrupt_flag());

    if let Some(file) = preload {
        load(&mut session, &file);
    }

    if io::stdin().is_terminal() {
        run_interactive(&mut session);
    } else {
        run_piped(&mut session);
    }
}

/// Resolve the optional `TARGET` argument into `(working_dir, preload_file)`
/// and configure the enclosing `saule.config` project if one exists.
fn resolve_target(target: Option<PathBuf>) -> (PathBuf, Option<PathBuf>) {
    match target {
        None => {
            let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            let dir = cwd.canonicalize().unwrap_or(cwd);
            configure_enclosing_project(&dir);
            (dir, None)
        }
        Some(path) => {
            if !path.exists() {
                eprintln!("error: '{}' does not exist", path.display());
                process::exit(1);
            }
            if path.is_dir() {
                let dir = path.canonicalize().unwrap_or(path);
                configure_enclosing_project(&dir);
                (dir, None)
            } else {
                let canonical = path.canonicalize().unwrap_or_else(|_| path.clone());
                configure_enclosing_project(&canonical);
                let dir = canonical
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| {
                        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
                    });
                (dir, Some(path))
            }
        }
    }
}

/// Install `saule_project`'s active project context when `path` sits inside a
/// directory tree with a readable `saule.config`, so `from "..." import ...`
/// resolves `src_dirs` and `dependencies` automatically.
fn configure_enclosing_project(path: &Path) {
    if let Some(root) = saule_project::find_root(path)
        && let Some(info) = saule_project::load(&root)
    {
        saule_project::set(info);
    }
}

fn run_interactive(session: &mut ReplSession) {
    println!(
        "Saule {} — type :help for commands, Ctrl-D to exit",
        saule_version::FULL
    );

    let completions = Rc::new(RefCell::new(session.completion_names()));
    let helper = ReplHelper {
        names: Rc::clone(&completions),
    };

    let mut editor: Editor<ReplHelper, DefaultHistory> = match Editor::new() {
        Ok(ed) => ed,
        Err(err) => {
            eprintln!(
                "warning: interactive editor unavailable ({err}); falling back to plain input"
            );
            run_piped(session);
            return;
        }
    };
    editor.set_helper(Some(helper));

    let history_path = history_file();
    let _ = editor.load_history(&history_path);

    let mut buffer = String::new();

    loop {
        let prompt = if buffer.is_empty() {
            PROMPT_PRIMARY
        } else {
            PROMPT_CONTINUE
        };

        match editor.readline(prompt) {
            Ok(line) => {
                if buffer.is_empty() {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if trimmed.starts_with(':') {
                        let _ = editor.add_history_entry(&line);
                        save_history(&mut editor, &history_path);
                        match handle_meta_command(trimmed, session) {
                            MetaAction::Continue => {
                                *completions.borrow_mut() = session.completion_names();
                                continue;
                            }
                            MetaAction::Quit => break,
                        }
                    }
                }

                if !buffer.is_empty() {
                    buffer.push('\n');
                }
                buffer.push_str(&line);

                if is_incomplete(&buffer) {
                    continue;
                }

                let input = std::mem::take(&mut buffer);
                let _ = editor.add_history_entry(&input);
                // Before running it: a program stuck where Ctrl-C cannot stop
                // it is ended with a second Ctrl-C, which ends the REPL
                // (`ctrl_c`), and the session's history would go with it.
                save_history(&mut editor, &history_path);
                eval_and_print(session, &input);
                *completions.borrow_mut() = session.completion_names();
            }
            Err(ReadlineError::Interrupted) => {
                if !buffer.is_empty() {
                    buffer.clear();
                    println!("^C");
                } else {
                    println!("(use :quit or Ctrl-D to exit)");
                }
            }
            Err(ReadlineError::Eof) => {
                if !buffer.trim().is_empty() {
                    let input = std::mem::take(&mut buffer);
                    eval_and_print(session, &input);
                }
                break;
            }
            Err(err) => {
                eprintln!("error reading input: {err}");
                break;
            }
        }
    }

    save_history(&mut editor, &history_path);
}

fn run_piped(session: &mut ReplSession) {
    let stdin = io::stdin();
    let mut buffer = String::new();

    for line_res in stdin.lock().lines() {
        let line = match line_res {
            Ok(l) => l,
            Err(err) => {
                eprintln!("error reading input: {err}");
                break;
            }
        };

        if buffer.is_empty() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed.starts_with(':') {
                match handle_meta_command(trimmed, session) {
                    MetaAction::Continue => continue,
                    MetaAction::Quit => return,
                }
            }
        }

        if !buffer.is_empty() {
            buffer.push('\n');
        }
        buffer.push_str(&line);

        if is_incomplete(&buffer) {
            continue;
        }

        let input = std::mem::take(&mut buffer);
        eval_and_print(session, &input);
    }

    if !buffer.trim().is_empty() {
        eval_and_print(session, &buffer);
    }
}

/// Run a file into the session. Only what the program prints is shown: a
/// file is a program, so the value of its last line is not echoed the way
/// a line typed at the prompt is — `saule run` would not show it either.
fn load(session: &mut ReplSession, path: &Path) {
    let ran = {
        let _running = ctrl_c::running();
        session.load_file(path)
    };
    if let Err(err) = ran {
        print_repl_error(err);
    }
}

fn eval_and_print(session: &mut ReplSession, source: &str) {
    // Not around the printing: a value too big to print quickly is stopped
    // the old way, with the REPL.
    let ran = {
        let _running = ctrl_c::running();
        session.eval(source)
    };
    match ran {
        Ok(outcome) => {
            if let Some(val) = outcome.value {
                println!("{}", format_value(&val));
            }
        }
        Err(err) => print_repl_error(err),
    }
}

fn print_repl_error(err: ReplError) {
    for report in err.reports {
        eprintln!("{report:?}");
    }
    print_stack_trace(&err.trace);
}

enum MetaAction {
    Continue,
    Quit,
}

fn handle_meta_command(line: &str, session: &mut ReplSession) -> MetaAction {
    let (cmd, rest) = match line.find(char::is_whitespace) {
        Some(idx) => (&line[..idx], line[idx..].trim()),
        None => (line, ""),
    };

    match cmd {
        ":help" | ":h" | ":?" => {
            print_help();
            MetaAction::Continue
        }
        ":quit" | ":q" | ":exit" => MetaAction::Quit,
        ":clear" => {
            print!("\x1b[2J\x1b[H");
            let _ = io::stdout().flush();
            MetaAction::Continue
        }
        ":reset" => {
            if let Err(err) = session.reset() {
                eprintln!("error: failed to reset session: {err}");
            } else {
                println!("Session reset.");
            }
            MetaAction::Continue
        }
        ":type" | ":t" => {
            match session.type_of(rest) {
                Ok(ty) => println!("{ty}"),
                Err(err) => print_repl_error(err),
            }
            MetaAction::Continue
        }
        ":env" => {
            let entries = session.env_entries();
            if entries.is_empty() {
                println!("(no bindings in session)");
            } else {
                for entry in entries {
                    match entry.kind {
                        // The detail is the declaration again: `class Point`.
                        EnvKind::Class | EnvKind::Enum | EnvKind::Interface => {
                            println!("{} {}", entry.kind.label(), entry.name)
                        }
                        _ => println!("{} {}: {}", entry.kind.label(), entry.name, entry.detail),
                    }
                }
            }
            MetaAction::Continue
        }
        ":load" | ":l" => {
            if rest.is_empty() {
                eprintln!("usage: :load <file.sau>");
                return MetaAction::Continue;
            }
            let raw = strip_matching_quotes(rest);
            let path = resolve_load_path(raw, session.working_dir());
            load(session, &path);
            MetaAction::Continue
        }
        other => {
            eprintln!("unknown command `{other}` — type `:help` for a list of commands");
            MetaAction::Continue
        }
    }
}

fn print_help() {
    println!(
        "\
Commands:
  :help, :h, :?     Show this help message
  :type <expr>, :t  Show the inferred static type of an expression
  :env              List bindings defined in the current session
  :load <file>, :l  Execute a .sau file into the current session
  :reset            Clear all session bindings and start fresh
  :clear            Clear the terminal screen
  :quit, :q         Exit the REPL

Keys:
  Ctrl-C            Stop the line that is running; the session keeps
                    what earlier lines defined. At the prompt, drop the
                    line being typed
  Ctrl-D            Exit the REPL"
    );
}

fn strip_matching_quotes(s: &str) -> &str {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

fn resolve_load_path(raw: &str, session_dir: &Path) -> PathBuf {
    let candidate = PathBuf::from(raw);
    if candidate.is_absolute() || candidate.exists() {
        candidate
    } else {
        let in_session = session_dir.join(&candidate);
        if in_session.exists() {
            in_session
        } else {
            candidate
        }
    }
}

fn history_file() -> PathBuf {
    saule_project::home::saule_home().join("repl_history")
}

fn save_history(editor: &mut Editor<ReplHelper, DefaultHistory>, path: &Path) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = editor.save_history(path);
}

struct ReplHelper {
    names: Rc<RefCell<Vec<String>>>,
}

impl Helper for ReplHelper {}
impl Highlighter for ReplHelper {}
impl Hinter for ReplHelper {
    type Hint = String;
}
impl Validator for ReplHelper {}

impl Completer for ReplHelper {
    type Candidate = Pair;

    fn complete(
        &self,
        line: &str,
        pos: usize,
        _ctx: &Context<'_>,
    ) -> rustyline::Result<(usize, Vec<Pair>)> {
        let prefix_slice = &line[..pos];

        // Meta-command completion when the line starts with `:`.
        let trimmed_start = prefix_slice.trim_start();
        if trimmed_start.starts_with(':') && !trimmed_start.contains(char::is_whitespace) {
            let start = pos - trimmed_start.len();
            let matches: Vec<Pair> = META_COMMANDS
                .iter()
                .filter(|cmd| cmd.starts_with(trimmed_start))
                .map(|cmd| Pair {
                    display: (*cmd).to_string(),
                    replacement: (*cmd).to_string(),
                })
                .collect();
            return Ok((start, matches));
        }

        // Identifier / keyword completion for the word immediately before the cursor.
        let start = prefix_slice
            .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .map(|idx| idx + 1)
            .unwrap_or(0);
        let word = &prefix_slice[start..];
        if word.is_empty() {
            return Ok((pos, Vec::new()));
        }

        let mut candidates: Vec<String> = Vec::new();
        for name in self.names.borrow().iter() {
            if name.starts_with(word) {
                candidates.push(name.clone());
            }
        }
        for &kw in KEYWORDS {
            if kw.starts_with(word) {
                candidates.push(kw.to_string());
            }
        }
        candidates.sort();
        candidates.dedup();

        let pairs = candidates
            .into_iter()
            .map(|c| Pair {
                display: c.clone(),
                replacement: c,
            })
            .collect();
        Ok((start, pairs))
    }
}
