//! `Os` static class + `OsPlatform` enum.
//!
//! Design choices:
//!
//! * Failure modes use the Saule idiom: filesystem mutations
//!   (`remove`/`rename`/`chdir`/`mkdir`) return `boolean`, lookups that may
//!   miss (`getenv`) return `string?`. Nothing throws — calling code is
//!   expected to read the result.
//!
//! * `Os.date` always returns a `string` (no Lua-style polymorphic
//!   string-or-table return). The format follows `strftime`-ish placeholders
//!   handled inline: `%Y %m %d %H %M %S %y %j %w %c %x %X %%`.
//!
//! * `Os.platform()` returns an `OsPlatform` enum, mirroring `IoMode` —
//!   no magic strings at call sites.
//!
//! * `Os.execute` collapses Lua's `(ok, signal, code)` triple into a single
//!   integer exit code (0 on success). A richer captured-output variant can
//!   be added later as `Os.run`.

use crate::fxhash::fxmap;
use std::cell::RefCell;
use std::rc::Rc;

use crate::native_packages::NativePackage;
use crate::prelude::Prelude;
use crate::value::{
    ClassObject, EnumObject, EnumVariantObject, FieldDef, InstanceObject, NativeClosure, SauleStr,
    TableObject, Value,
};

/// `from "os" import Os, OsPlatform, FsKind, FsInfo`. Auto-prelude'd so
/// the existing bare-name call sites keep working.
pub static OS_PACKAGE: NativePackage = NativePackage {
    name: "os",
    version: saule_version::VERSION,
    install,
    exports: &["Os", "OsPlatform", "FsKind", "FsInfo"],
    register_sigs,
    builtins: os_builtins,
    auto_prelude: true,
};

fn os_builtins() -> saule_semantic::builtins::Builtins {
    let (classes, interfaces, enums) = builtin_registries();
    saule_semantic::builtins::Builtins {
        classes,
        interfaces,
        enums,
    }
}

thread_local! {
    /// The `FsInfo` class, the type tag of every instance `Os.fsInfo`
    /// makes, and the `FsKind` and `OsPlatform` enums. Enum variants
    /// compare by identity (`Rc::ptr_eq`), so what `Os.fsInfo` and
    /// `Os.platform` hand out has to *be* what the prelude names: a freshly
    /// built `Dir` matched `FsKind.Dir` in a `match` (which goes by tag) but
    /// was never `==` to it. The class is kept the same way, so there is
    /// one `FsInfo`, as there is one of each enum.
    ///
    /// Each is made the first time the prelude is installed on a thread and
    /// that one installed every time after. The prelude is installed more
    /// than once in a run — the compiler builds one for each module it
    /// compiles, and the runtime its own — and each install used to make
    /// new ones and replace these with them. Only the module whose prelude
    /// happened to be installed last then saw `Os.platform() ==
    /// OsPlatform.Macos` hold; in every other module it was false.
    static FSINFO_CLASS: RefCell<Option<Rc<ClassObject>>> = const { RefCell::new(None) };
    static FS_KIND_ENUM: RefCell<Option<Rc<EnumObject>>> = const { RefCell::new(None) };
    static OS_PLATFORM_ENUM: RefCell<Option<Rc<EnumObject>>> = const { RefCell::new(None) };
}

/// The value in `slot`, made by `make` the first time it is asked for.
fn installed_once<T>(
    slot: &'static std::thread::LocalKey<RefCell<Option<Rc<T>>>>,
    make: impl FnOnce() -> Rc<T>,
) -> Rc<T> {
    slot.with(|s| s.borrow_mut().get_or_insert_with(make).clone())
}

/// The prelude's own variant `name` of an installed enum, so it is `==` to
/// what `FsKind.Dir` / `OsPlatform.Linux` evaluate to. `None` only when the
/// stdlib was never installed.
fn installed_variant(
    slot: &'static std::thread::LocalKey<RefCell<Option<Rc<EnumObject>>>>,
    name: &str,
) -> Option<Value> {
    slot.with(|e| {
        e.borrow()
            .as_ref()
            .and_then(|en| en.variants.get(name).cloned())
            .map(Value::EnumVariant)
    })
}

// ─── installation ──────────────────────────────────────────────────────────

pub fn install(env: &Rc<RefCell<Prelude>>) {
    install_platform_enum(env);
    install_fskind_enum(env);
    install_fsinfo_class(env);

    let mut static_fields = fxmap();

    // time
    static_fields.insert("time".to_string(), native_multi("Os.time", os_time));
    static_fields.insert(
        "timeMillis".to_string(),
        native_multi("Os.timeMillis", os_time_millis),
    );
    static_fields.insert("clock".to_string(), native_multi("Os.clock", os_clock));
    static_fields.insert(
        "difftime".to_string(),
        native_multi("Os.difftime", os_difftime),
    );
    static_fields.insert("date".to_string(), native_multi("Os.date", os_date));
    static_fields.insert(
        "parsedate".to_string(),
        native_multi("Os.parsedate", os_parsedate),
    );
    static_fields.insert("sleep".to_string(), native_multi("Os.sleep", os_sleep));

    // environment
    static_fields.insert("getenv".to_string(), native_multi("Os.getenv", os_getenv));
    static_fields.insert("setenv".to_string(), native_multi("Os.setenv", os_setenv));
    static_fields.insert("unsetenv".to_string(), native_multi("Os.unsetenv", os_unsetenv));
    static_fields.insert("cwd".to_string(), native_multi("Os.cwd", os_cwd));
    static_fields.insert("chdir".to_string(), native_multi("Os.chdir", os_chdir));

    // filesystem
    static_fields.insert("remove".to_string(), native_multi("Os.remove", os_remove));
    static_fields.insert("rename".to_string(), native_multi("Os.rename", os_rename));
    static_fields.insert("list".to_string(), native_multi("Os.list", os_list));
    static_fields.insert("exists".to_string(), native_multi("Os.exists", os_exists));
    static_fields.insert("fsInfo".to_string(), native_multi("Os.fsInfo", os_fs_info));
    static_fields.insert("mkdir".to_string(), native_multi("Os.mkdir", os_mkdir));
    static_fields.insert(
        "getAttribute".to_string(),
        native_multi("Os.getAttribute", os_get_attribute),
    );
    static_fields.insert(
        "setAttribute".to_string(),
        native_multi("Os.setAttribute", os_set_attribute),
    );
    static_fields.insert(
        "tmpname".to_string(),
        native_multi("Os.tmpname", os_tmpname),
    );

    // process
    static_fields.insert("exit".to_string(), native_multi("Os.exit", os_exit));
    static_fields.insert(
        "execute".to_string(),
        native_multi("Os.execute", os_execute),
    );
    static_fields.insert(
        "capture".to_string(),
        native_multi("Os.capture", os_capture),
    );
    static_fields.insert("spawn".to_string(), native_multi("Os.spawn", os_spawn));
    // `Os.spawn`'s sibling for a program that needs a terminal — see
    // `stdlib::pty`.
    #[cfg(any(unix, windows))]
    static_fields.insert(
        "spawnPty".to_string(),
        native_multi("Os.spawnPty", super::pty::spawn),
    );
    static_fields.insert("pid".to_string(), native_multi("Os.pid", os_pid));
    static_fields.insert(
        "platform".to_string(),
        native_multi("Os.platform", os_platform),
    );
    static_fields.insert("args".to_string(), native_multi("Os.args", os_args));

    // constants
    static_fields.insert(
        "sep".to_string(),
        Value::Str(SauleStr::new(path_sep().to_string())),
    );
    static_fields.insert(
        "lineSep".to_string(),
        Value::Str(SauleStr::new(line_sep().to_string())),
    );

    let class = ClassObject {
        interfaces: Vec::new(),
        name: "Os".to_string(),
        parent: None,
        // Statics only — a stdlib namespace class is never instantiated.
        layout: Default::default(),
        methods: Default::default(),
        static_fields: RefCell::new(static_fields),
        slot_statics: None,
        static_methods: Default::default(),
    };
    env.borrow_mut()
        .define("Os".to_string(), Value::Class(Rc::new(class)));
}

/// Register native signatures for the typechecker (lazy, via `sigs::lookup`).
pub fn register_sigs() {
    // `Process` is produced by `Os.spawn` and by nothing else, so its
    // method signatures go in alongside rather than in a registration of
    // their own that could be forgotten.
    crate::stdlib::process::register_sigs();

    use crate::stdlib::sigs::{register, t_named, t_nullable, t_table, t_table_map};
    use saule_ast::Type;
    let s = || t_named("string");
    let i = || t_named("integer");
    let f = || t_named("float");
    let b = || t_named("boolean");
    let nil = || t_named("nil");
    let str_opt = || t_nullable(s());
    let table_str = || Type::Table {
        key: None,
        value: Box::new(s()),
    };

    // time
    register("Os.time", vec![], vec![i()]);
    // Milliseconds since the epoch. `Os.time` is whole seconds, which is
    // coarser than anything that measures a request, a frame or a test.
    register("Os.timeMillis", vec![], vec![i()]);
    register("Os.clock", vec![], vec![f()]);
    register("Os.difftime", vec![i(), i()], vec![i()]);
    register("Os.date", vec![t_nullable(s()), t_nullable(i())], vec![s()]);
    // Parse a date string into a unix epoch. Returns nil when the input
    // doesn't match the format, so the result type is `integer?`.
    register(
        "Os.parsedate",
        vec![s(), t_nullable(s())],
        vec![t_nullable(i())],
    );
    register("Os.sleep", vec![t_named("float")], vec![nil()]);

    // environment
    register("Os.getenv", vec![s()], vec![str_opt()]);
    register("Os.setenv", vec![s(), s()], vec![nil()]);
    register("Os.unsetenv", vec![s()], vec![nil()]);
    register("Os.cwd", vec![], vec![s()]);
    register("Os.chdir", vec![s()], vec![b()]);

    // filesystem
    register("Os.remove", vec![s()], vec![b()]);
    register("Os.rename", vec![s(), s()], vec![b()]);
    register("Os.list", vec![s()], vec![table_str()]);
    register("Os.exists", vec![s()], vec![b()]);
    register(
        "Os.fsInfo",
        vec![t_nullable(s())],
        vec![t_nullable(t_named("FsInfo"))],
    );
    register("Os.mkdir", vec![s(), t_nullable(b())], vec![b()]);
    register("Os.getAttribute", vec![s(), s()], vec![t_nullable(s())]);
    register(
        "Os.setAttribute",
        vec![s(), s(), t_nullable(s())],
        vec![b()],
    );
    register("Os.tmpname", vec![], vec![s()]);

    // process
    register("Os.exit", vec![t_nullable(i())], vec![nil()]);
    register("Os.execute", vec![s()], vec![i()]);
    // `Os.capture(cmd) -> (integer, string, string)` — exit code, stdout,
    // stderr. A multi-return rather than a new `Process` class: the language
    // already destructures tuples (`local code, out, err = …`), and three
    // strongly-typed slots say as much as three fields would without adding
    // a type to the stdlib's surface.
    register("Os.capture", vec![s()], vec![i(), s(), s()]);
    // `Os.spawn(program, args?) -> Process?` — the non-blocking counterpart
    // to the two above, and the one that needs a type rather than a tuple:
    // a running child is a thing with state, not three values read once.
    // Nullable because spawning is the step that can fail (no such program,
    // no permission) and a handle to nothing is not worth inventing.
    register(
        "Os.spawn",
        vec![
            s(),
            t_nullable(t_table(s())),
            t_nullable(s()),
            t_nullable(t_table_map(s(), s())),
        ],
        vec![t_nullable(t_named("Process"))],
    );
    register("Os.pid", vec![], vec![i()]);
    register("Os.platform", vec![], vec![t_named("OsPlatform")]);
    // `Os.args() -> table<string>` — process argv. Not generic: the
    // runtime always produces a string-valued table, so a generic `T`
    // would just be a hole that defeats element-type checking at the
    // call site (e.g. `local a: table<Foo> = Os.args()` would pass).
    register("Os.args", vec![], vec![table_str()]);

    // String-valued constants. Typed rather than merely name-recorded, so
    // `local s: string = Os.sep` checks instead of failing as an
    // undetermined type.
    use crate::stdlib::sigs::register_const;
    register_const("Os.sep", s());
    register_const("Os.lineSep", s());
}

// ─── enum ──────────────────────────────────────────────────────────────────

/// `OsPlatform`'s variants in declaration order. **The index is the tag**, so
/// this list is the single source of truth for both the enum installed into
/// the prelude and the variants `Os.platform()` builds on the fly.
const OS_PLATFORM_VARIANTS: [(&str, &str); 4] = [
    ("Linux", "linux"),
    ("Macos", "macos"),
    ("Windows", "windows"),
    ("Other", "other"),
];

/// `FsKind`'s variants in declaration order. See [`OS_PLATFORM_VARIANTS`].
const FS_KIND_VARIANTS: [(&str, &str); 4] = [
    ("File", "file"),
    ("Dir", "dir"),
    ("Symlink", "symlink"),
    ("Other", "other"),
];

/// Tag of `name` within a declaration-ordered variant list.
fn tag_in(variants: &[(&str, &str)], name: &str) -> u32 {
    variants.iter().position(|(v, _)| *v == name).unwrap_or(0) as u32
}

fn install_platform_enum(env: &Rc<RefCell<Prelude>>) {
    let platform = installed_once(&OS_PLATFORM_ENUM, || {
        build_enum("OsPlatform", &OS_PLATFORM_VARIANTS)
    });
    env.borrow_mut()
        .define("OsPlatform".to_string(), Value::Enum(platform));
}

// ─── argv passthrough ──────────────────────────────────────────────────────

thread_local! {
    static SCRIPT_ARGS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Tie-breaker for `Os.tmpname` so it stays unique even on a host that
    /// offers neither a clock nor a pid.
    static TMP_SEQ: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Called from the CLI before running user code to publish argv to `Os.args()`.
pub fn set_script_args(args: Vec<String>) {
    SCRIPT_ARGS.with(|cell| *cell.borrow_mut() = args);
}

// ─── native helpers ────────────────────────────────────────────────────────

fn native_multi(name: &'static str, func: fn(&[Value]) -> Result<Vec<Value>, String>) -> Value {
    Value::NativeClosure(Rc::new(NativeClosure {
        name,
        func: Box::new(func),
        param_names: Vec::new(),
    }))
}

fn expect_string(name: &str, args: &[Value], idx: usize) -> Result<String, String> {
    match args.get(idx) {
        Some(Value::Str(s)) => Ok((**s).clone()),
        Some(other) => Err(super::wrong_arg(name, idx, "a `string`", other)),
        None => Err(super::missing_arg(name, idx)),
    }
}

fn expect_integer(name: &str, args: &[Value], idx: usize) -> Result<i64, String> {
    match args.get(idx) {
        Some(Value::Int(n)) => Ok(*n),
        Some(other) => Err(super::wrong_arg(name, idx, "an `integer`", other)),
        None => Err(super::missing_arg(name, idx)),
    }
}

fn str_value(s: String) -> Value {
    Value::Str(SauleStr::new(s))
}

fn bool_vec(b: bool) -> Vec<Value> {
    vec![Value::Bool(b)]
}

fn nil_vec() -> Vec<Value> {
    vec![Value::Nil]
}

#[cfg(target_os = "linux")]
fn platform_str() -> &'static str {
    "linux"
}
#[cfg(target_os = "macos")]
fn platform_str() -> &'static str {
    "macos"
}
#[cfg(target_os = "windows")]
fn platform_str() -> &'static str {
    "windows"
}
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn platform_str() -> &'static str {
    "other"
}

#[cfg(target_family = "windows")]
fn path_sep() -> &'static str {
    "\\"
}
#[cfg(not(target_family = "windows"))]
fn path_sep() -> &'static str {
    "/"
}

#[cfg(target_family = "windows")]
fn line_sep() -> &'static str {
    "\r\n"
}
#[cfg(not(target_family = "windows"))]
fn line_sep() -> &'static str {
    "\n"
}

// ─── time ──────────────────────────────────────────────────────────────────

fn os_time(_args: &[Value]) -> Result<Vec<Value>, String> {
    let secs =
        crate::platform::unix_time_secs().ok_or_else(|| crate::platform::unavailable("Os.time"))?;
    Ok(vec![Value::Int(secs as i64)])
}

/// Milliseconds since the epoch.
///
/// `Os.time` is whole seconds, which cannot time a request, a frame, or a
/// test — anything sub-second reads as zero. `Os.clock` measures elapsed time
/// but from an arbitrary origin, so it can't be recorded or compared across
/// runs; this is the wall clock at a resolution worth having.
fn os_time_millis(_args: &[Value]) -> Result<Vec<Value>, String> {
    let secs = crate::platform::unix_time_secs()
        .ok_or_else(|| crate::platform::unavailable("Os.timeMillis"))?;
    Ok(vec![Value::Int((secs * 1000.0) as i64)])
}

fn os_clock(_args: &[Value]) -> Result<Vec<Value>, String> {
    let elapsed = crate::platform::monotonic_secs()
        .ok_or_else(|| crate::platform::unavailable("Os.clock"))?;
    Ok(vec![Value::Float(elapsed)])
}

fn os_difftime(args: &[Value]) -> Result<Vec<Value>, String> {
    let t2 = expect_integer("Os.difftime", args, 0)?;
    let t1 = expect_integer("Os.difftime", args, 1)?;
    Ok(vec![Value::Int(t2 - t1)])
}

fn os_date(args: &[Value]) -> Result<Vec<Value>, String> {
    let format = match args.first() {
        Some(Value::Str(s)) => (**s).clone(),
        Some(Value::Nil) | None => "%c".to_string(),
        Some(other) => {
            return Err(format!(
                "Os.date: format must be a string, got `{}`",
                other.type_name()
            ));
        }
    };
    let epoch = match args.get(1) {
        Some(Value::Int(n)) => *n,
        // Only the implicit "now" needs a clock — `Os.date("%Y", 0)` formats
        // a caller-supplied instant and works anywhere.
        Some(Value::Nil) | None => crate::platform::unix_time_secs()
            .ok_or_else(|| crate::platform::unavailable("Os.date with no explicit time"))?
            as i64,
        Some(other) => {
            return Err(format!(
                "Os.date: time must be an integer, got `{}`",
                other.type_name()
            ));
        }
    };
    Ok(vec![str_value(format_epoch(&format, epoch))])
}

fn os_sleep(args: &[Value]) -> Result<Vec<Value>, String> {
    let secs = match args.first() {
        Some(Value::Float(f)) => *f,
        Some(Value::Int(n)) => *n as f64,
        Some(other) => {
            return Err(format!(
                "Os.sleep expects a number, got `{}`",
                other.type_name()
            ));
        }
        None => return Err("Os.sleep missing argument 1".to_string()),
    };
    if secs > 0.0 && secs.is_finite() && !crate::platform::sleep(secs) {
        // Better to say so than to return immediately and leave a program
        // spinning through a loop it expected to be paced.
        return Err(crate::platform::unavailable("Os.sleep"));
    }
    Ok(nil_vec())
}

// ─── environment ───────────────────────────────────────────────────────────

fn os_getenv(args: &[Value]) -> Result<Vec<Value>, String> {
    let name = expect_string("Os.getenv", args, 0)?;
    match std::env::var(&name) {
        Ok(v) => Ok(vec![str_value(v)]),
        Err(_) => Ok(vec![Value::Nil]),
    }
}

fn os_setenv(args: &[Value]) -> Result<Vec<Value>, String> {
    let name = expect_string("Os.setenv", args, 0)?;
    let value = expect_string("Os.setenv", args, 1)?;
    // SAFETY: set_var is process-global and not thread-safe on some
    // platforms. Saule is single-threaded today, so this is sound; revisit
    // when adding `thread`.
    unsafe {
        std::env::set_var(name, value);
    }
    Ok(nil_vec())
}

fn os_unsetenv(args: &[Value]) -> Result<Vec<Value>, String> {
    let name = expect_string("Os.unsetenv", args, 0)?;
    // SAFETY: as `os_setenv`.
    unsafe {
        std::env::remove_var(name);
    }
    Ok(nil_vec())
}

fn os_cwd(_args: &[Value]) -> Result<Vec<Value>, String> {
    let path = std::env::current_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(vec![str_value(path)])
}

fn os_chdir(args: &[Value]) -> Result<Vec<Value>, String> {
    let path = expect_string("Os.chdir", args, 0)?;
    Ok(bool_vec(std::env::set_current_dir(&path).is_ok()))
}

// ─── filesystem ────────────────────────────────────────────────────────────

fn os_remove(args: &[Value]) -> Result<Vec<Value>, String> {
    let path = expect_string("Os.remove", args, 0)?;
    let p = std::path::Path::new(&path);
    let ok = if p.is_dir() {
        std::fs::remove_dir(p).is_ok()
    } else {
        std::fs::remove_file(p).is_ok()
    };
    Ok(bool_vec(ok))
}

fn os_rename(args: &[Value]) -> Result<Vec<Value>, String> {
    let old = expect_string("Os.rename", args, 0)?;
    let new = expect_string("Os.rename", args, 1)?;
    Ok(bool_vec(std::fs::rename(old, new).is_ok()))
}

fn os_list(args: &[Value]) -> Result<Vec<Value>, String> {
    let path = expect_string("Os.list", args, 0)?;
    let entries = match std::fs::read_dir(&path) {
        Ok(d) => d,
        Err(e) => return Err(format!("Os.list: cannot read `{path}` — {e}")),
    };
    let mut names: Vec<Value> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        names.push(str_value(name));
    }
    Ok(vec![Value::Table(Rc::new(RefCell::new(
        TableObject::from_array(names),
    )))])
}

fn os_exists(args: &[Value]) -> Result<Vec<Value>, String> {
    let path = expect_string("Os.exists", args, 0)?;
    Ok(bool_vec(std::path::Path::new(&path).exists()))
}

fn os_mkdir(args: &[Value]) -> Result<Vec<Value>, String> {
    let path = expect_string("Os.mkdir", args, 0)?;
    let recursive = matches!(args.get(1), Some(Value::Bool(true)));
    let ok = if recursive {
        std::fs::create_dir_all(&path).is_ok()
    } else {
        std::fs::create_dir(&path).is_ok()
    };
    Ok(bool_vec(ok))
}

/// `Os.getAttribute(path, name) -> string?`: the file's extended attribute
/// `name` (`user.xdg.tags`), `nil` where it has none, its file system keeps
/// none, or the platform has none.
fn os_get_attribute(args: &[Value]) -> Result<Vec<Value>, String> {
    let path = expect_string("Os.getAttribute", args, 0)?;
    let name = expect_string("Os.getAttribute", args, 1)?;
    Ok(match attribute::get(&path, &name) {
        Some(value) => vec![str_value(value)],
        None => vec![Value::Nil],
    })
}

/// `Os.setAttribute(path, name, value?) -> boolean`: the file's extended
/// attribute `name` set to `value`, or taken away for `nil`; `false`
/// where it could not be (no such file, a file system that keeps none).
fn os_set_attribute(args: &[Value]) -> Result<Vec<Value>, String> {
    let path = expect_string("Os.setAttribute", args, 0)?;
    let name = expect_string("Os.setAttribute", args, 1)?;
    let value = match args.get(2) {
        Some(Value::Str(s)) => Some((**s).clone()),
        Some(Value::Nil) | None => None,
        Some(other) => {
            return Err(super::wrong_arg(
                "Os.setAttribute",
                2,
                "a `string` or `nil`",
                other,
            ))
        }
    };
    Ok(bool_vec(attribute::set(&path, &name, value.as_deref())))
}

/// Extended attributes, where the platform has them (Linux, through libc).
mod attribute {
    #[cfg(target_os = "linux")]
    pub fn get(path: &str, name: &str) -> Option<String> {
        use std::ffi::CString;
        let path = CString::new(path).ok()?;
        let name = CString::new(name).ok()?;
        // Asked once for how long it is, then read.
        // SAFETY: both strings are NUL-terminated and live for the call; a
        // null buffer of size 0 asks only for the length.
        let len = unsafe { libc::getxattr(path.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0) };
        if len < 0 {
            return None;
        }
        let mut buf = vec![0u8; len as usize];
        // SAFETY: `buf` is `len` bytes long, as the call is told.
        let got = unsafe {
            libc::getxattr(
                path.as_ptr(),
                name.as_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
            )
        };
        if got < 0 {
            return None;
        }
        buf.truncate(got as usize);
        String::from_utf8(buf).ok()
    }

    #[cfg(target_os = "linux")]
    pub fn set(path: &str, name: &str, value: Option<&str>) -> bool {
        use std::ffi::CString;
        let (Ok(path), Ok(name)) = (CString::new(path), CString::new(name)) else {
            return false;
        };
        match value {
            // SAFETY: the strings are NUL-terminated, the value's bytes as
            // long as said, all living for the call.
            Some(value) => unsafe {
                libc::setxattr(
                    path.as_ptr(),
                    name.as_ptr(),
                    value.as_ptr().cast(),
                    value.len(),
                    0,
                ) == 0
            },
            // Taken away: one that was not there is not there now.
            None => unsafe {
                libc::removexattr(path.as_ptr(), name.as_ptr()) == 0
                    || std::io::Error::last_os_error().raw_os_error() == Some(libc::ENODATA)
            },
        }
    }

    #[cfg(not(target_os = "linux"))]
    pub fn get(_path: &str, _name: &str) -> Option<String> {
        None
    }

    #[cfg(not(target_os = "linux"))]
    pub fn set(_path: &str, _name: &str, _value: Option<&str>) -> bool {
        false
    }
}

fn os_tmpname(_args: &[Value]) -> Result<Vec<Value>, String> {
    // Compose a unique-enough path under the platform temp dir. We don't
    // create the file (matching Lua's `os.tmpname` contract), so callers can
    // `Io.open` it with whatever mode they need.
    let dir = std::env::temp_dir();
    // Uniqueness, not accuracy — so this stays total on a host with no clock
    // and no pid, falling back to a per-thread counter. `Os.tmpname` must not
    // be the thing that throws.
    let stamp = crate::platform::unix_time_secs()
        .map(|s| (s * 1e9) as u128)
        .unwrap_or(0);
    let pid = crate::platform::pid().unwrap_or(0);
    let seq = TMP_SEQ.with(|c| {
        let next = c.get() + 1;
        c.set(next);
        next
    });
    let path = dir.join(format!("saule_{pid}_{stamp}_{seq}.tmp"));
    Ok(vec![str_value(path.to_string_lossy().into_owned())])
}

// ─── process ───────────────────────────────────────────────────────────────

fn os_exit(args: &[Value]) -> Result<Vec<Value>, String> {
    let code = match args.first() {
        Some(Value::Int(n)) => *n as i32,
        Some(Value::Nil) | None => 0,
        Some(other) => {
            return Err(format!(
                "Os.exit expects an integer, got `{}`",
                other.type_name()
            ));
        }
    };
    // Natively this diverges. Where the host cannot terminate — a wasm
    // module, which would otherwise be torn down mid-run — it records the
    // code and returns, and we unwind with an error instead. The embedder
    // pairs that error with `platform::take_exit()` to tell a deliberate
    // `Os.exit(0)` from a crash.
    crate::platform::exit(code);
    Err(format!("program exited with code {code}"))
}

/// The shell this platform runs a command line through.
fn shell() -> (&'static str, &'static str) {
    if cfg!(target_family = "windows") {
        ("cmd", "/C")
    } else {
        ("sh", "-c")
    }
}

fn os_execute(args: &[Value]) -> Result<Vec<Value>, String> {
    let cmd = expect_string("Os.execute", args, 0)?;
    let (faked, words) = crate::stdlib::testing::fake::split_command(&cmd);
    if let Some(ran) = crate::stdlib::testing::fake::run(&faked, &words) {
        let ran = ran?;
        print!("{}", ran.out);
        eprint!("{}", ran.err);
        return Ok(vec![Value::Int(ran.code)]);
    }
    let (program, shell_flag) = shell();
    let status = std::process::Command::new(program)
        .arg(shell_flag)
        .arg(&cmd)
        .status();
    let code = match status {
        Ok(s) => s.code().unwrap_or(-1) as i64,
        Err(_) => -1,
    };
    Ok(vec![Value::Int(code)])
}

/// `Os.spawn(program, args?) -> Process?`
///
/// Starts `program` and hands back a handle while it runs, which is the one
/// thing `Os.execute` and `Os.capture` cannot do: both block until the child
/// is finished, so neither can be used to *talk to* one. This is for a child
/// with a conversation in it — a language server, a formatter fed on stdin,
/// an editor embedded in a window — where the program needs to write, read
/// what came back, and carry on in between.
///
/// All three standard streams are captured. Reads never block: each stream
/// is drained by a thread of its own, and `p.read()` takes whatever has
/// arrived so far (see `value::process` for why a thread rather than a
/// non-blocking fd). That is what lets a frame loop call it once a frame.
///
/// **No shell.** `args` is passed as a vector, so nothing re-parses quoting
/// and a path with a space in it stays one argument. `Os.execute("ls $HOME")`
/// expands that variable; `Os.spawn("ls", {"$HOME"})` passes it literally.
/// Programs that want a shell can still ask for one by name.
///
/// `cwd` runs the child in that directory, and `env` adds to or overrides
/// what it inherits — an overlay, not a replacement, since a child with no
/// `PATH` usually cannot start.
///
/// `nil` when the child cannot be started at all — no such program, no
/// permission, or a `cwd` that does not exist — which is the same condition
/// `Os.execute` reports as `-1`.
fn os_spawn(args: &[Value]) -> Result<Vec<Value>, String> {
    let program = expect_string("Os.spawn", args, 0)?;
    let argv = spawn_argv(args)?;
    let cwd = match args.get(2) {
        None | Some(Value::Nil) => None,
        Some(Value::Str(s)) => Some((**s).clone()),
        Some(other) => {
            return Err(format!(
                "Os.spawn expects a string at argument 3 (`cwd`), got `{}`",
                other.type_name()
            ));
        }
    };
    let env = spawn_env(args)?;
    if let Some(ran) = crate::stdlib::testing::fake::run(&program, &argv) {
        let ran = ran?;
        let handle = crate::value::ProcessHandle::finished(&program, ran.code, ran.out.as_bytes(), ran.err.as_bytes());
        return Ok(vec![Value::Process(Rc::new(RefCell::new(handle)))]);
    }
    match crate::value::ProcessHandle::spawn(&program, &argv, cwd.as_deref(), &env) {
        Ok(handle) => Ok(vec![Value::Process(Rc::new(RefCell::new(handle)))]),
        Err(_) => Ok(vec![Value::Nil]),
    }
}

/// The `args` table of an `Os.spawn` call, as a vector of strings.
fn spawn_argv(args: &[Value]) -> Result<Vec<String>, String> {
    match args.get(1) {
        None | Some(Value::Nil) => Ok(Vec::new()),
        Some(Value::Table(t)) => {
            let t = t.borrow();
            let mut out = Vec::with_capacity(t.array.len());
            for (i, v) in t.array.iter().enumerate() {
                match v {
                    Value::Str(s) => out.push((**s).clone()),
                    other => {
                        return Err(format!(
                            "Os.spawn expects strings in `args`, but element {} is `{}`",
                            i + 1,
                            other.type_name()
                        ));
                    }
                }
            }
            Ok(out)
        }
        Some(other) => Err(format!(
            "Os.spawn expects a table of strings at argument 2 (`args`), got `{}`",
            other.type_name()
        )),
    }
}

/// The `env` table of an `Os.spawn` call, as name/value pairs.
///
/// Read out of the map part, since the keys are names rather than indices.
/// Order does not matter — each entry is applied on its own — so collecting
/// into a vector loses nothing.
fn spawn_env(args: &[Value]) -> Result<Vec<(String, String)>, String> {
    match args.get(3) {
        None | Some(Value::Nil) => Ok(Vec::new()),
        Some(Value::Table(t)) => {
            let t = t.borrow();
            let mut out = Vec::with_capacity(t.map.len());
            for (key, value) in t.map.iter() {
                let name = match key {
                    crate::value::TableKey::Str(s) => (**s).clone(),
                    other => {
                        return Err(format!(
                            "Os.spawn expects string keys in `env`, got `{other:?}`"
                        ));
                    }
                };
                match value {
                    Value::Str(s) => out.push((name, (**s).clone())),
                    other => {
                        return Err(format!(
                            "Os.spawn expects string values in `env`, but `{name}` is `{}`",
                            other.type_name()
                        ));
                    }
                }
            }
            Ok(out)
        }
        Some(other) => Err(format!(
            "Os.spawn expects a table of strings at argument 4 (`env`), got `{}`",
            other.type_name()
        )),
    }
}

/// `Os.capture(cmd) -> (code, stdout, stderr)`
///
/// The counterpart to `Os.execute`, which streams both output channels to
/// this process's own and hands back only the exit status — fine for running
/// something, useless for *reading* what it said. Every script that shells
/// out to ask a question (`git rev-parse`, `uname -m`, a formatter's opinion)
/// wants this one.
///
/// Output is captured, so nothing reaches the terminal. Non-UTF-8 bytes are
/// replaced rather than rejected: a command that emits a stray byte should
/// not turn a script into an error, and Saule strings are UTF-8.
///
/// A command that cannot be spawned at all reports `-1` with empty output,
/// matching what `Os.execute` already answers in that case.
fn os_capture(args: &[Value]) -> Result<Vec<Value>, String> {
    let cmd = expect_string("Os.capture", args, 0)?;
    let (faked, words) = crate::stdlib::testing::fake::split_command(&cmd);
    if let Some(ran) = crate::stdlib::testing::fake::run(&faked, &words) {
        let ran = ran?;
        return Ok(vec![Value::Int(ran.code), str_value(ran.out), str_value(ran.err)]);
    }
    let (program, shell_flag) = shell();
    let output = std::process::Command::new(program)
        .arg(shell_flag)
        .arg(&cmd)
        .output();
    match output {
        Ok(out) => Ok(vec![
            Value::Int(out.status.code().unwrap_or(-1) as i64),
            str_value(String::from_utf8_lossy(&out.stdout).into_owned()),
            str_value(String::from_utf8_lossy(&out.stderr).into_owned()),
        ]),
        Err(_) => Ok(vec![
            Value::Int(-1),
            str_value(String::new()),
            str_value(String::new()),
        ]),
    }
}

fn os_pid(_args: &[Value]) -> Result<Vec<Value>, String> {
    // 0 rather than an error: "no process" is a truthful answer for a
    // sandboxed host, and callers use this for uniqueness, not control.
    let pid = crate::platform::pid().unwrap_or(0);
    Ok(vec![Value::Int(pid as i64)])
}

fn os_platform(_args: &[Value]) -> Result<Vec<Value>, String> {
    let variant_name = match platform_str() {
        "linux" => "Linux",
        "macos" => "Macos",
        "windows" => "Windows",
        _ => "Other",
    };
    if let Some(v) = installed_variant(&OS_PLATFORM_ENUM, variant_name) {
        return Ok(vec![v]);
    }
    let variant = EnumVariantObject::valued(
        "OsPlatform".to_string().into(),
        variant_name.to_string().into(),
        tag_in(&OS_PLATFORM_VARIANTS, variant_name),
        Some(str_value(platform_str().to_string())),
        None,
    );
    Ok(vec![Value::EnumVariant(Rc::new(variant))])
}

fn os_args(_args: &[Value]) -> Result<Vec<Value>, String> {
    let argv: Vec<Value> =
        SCRIPT_ARGS.with(|cell| cell.borrow().iter().map(|s| str_value(s.clone())).collect());
    Ok(vec![Value::Table(Rc::new(RefCell::new(
        TableObject::from_array(argv),
    )))])
}

// ─── strftime-ish helper ──────────────────────────────────────────────────

const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September",
    "October", "November", "December",
];
const WEEKDAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// Implements `%Y %m %d %e %H %I %M %S %p %y %j %w %a %A %b %B %c %x %X
/// %%`, names in English. A `-` after the `%` drops a number's padding
/// (`%-d` is "5", not "05"), as GNU's does. Unknown specifiers are passed
/// through literally.
fn format_epoch(format: &str, epoch: i64) -> String {
    let (y, mo, d, hh, mm, ss, wday, yday) = civil_from_epoch(epoch);
    let month = MONTHS[(mo as usize).clamp(1, 12) - 1];
    let weekday = WEEKDAYS[(wday as usize) % 7];
    let hour12 = if hh % 12 == 0 { 12 } else { hh % 12 };
    let mut out = String::with_capacity(format.len() + 16);
    let mut chars = format.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let bare = chars.peek() == Some(&'-');
        if bare {
            chars.next();
        }
        // A number at `width` digits, or with none to spare when bare.
        let number = |n: i64, width: usize| {
            if bare {
                n.to_string()
            } else {
                format!("{n:0width$}")
            }
        };
        match chars.next() {
            Some('Y') => out.push_str(&format!("{y:04}")),
            Some('m') => out.push_str(&number(mo as i64, 2)),
            Some('d') => out.push_str(&number(d as i64, 2)),
            Some('e') if bare => out.push_str(&d.to_string()),
            Some('e') => out.push_str(&format!("{d:>2}")),
            Some('H') => out.push_str(&number(hh as i64, 2)),
            Some('I') => out.push_str(&number(hour12 as i64, 2)),
            Some('M') => out.push_str(&number(mm as i64, 2)),
            Some('S') => out.push_str(&number(ss as i64, 2)),
            Some('p') => out.push_str(if hh < 12 { "AM" } else { "PM" }),
            Some('y') => out.push_str(&number((y % 100) as i64, 2)),
            Some('j') => out.push_str(&number(yday as i64, 3)),
            Some('w') => out.push_str(&wday.to_string()),
            Some('a') => out.push_str(&weekday[..3]),
            Some('A') => out.push_str(weekday),
            Some('b') => out.push_str(&month[..3]),
            Some('B') => out.push_str(month),
            Some('c') => out.push_str(&format!("{y:04}-{mo:02}-{d:02} {hh:02}:{mm:02}:{ss:02}")),
            Some('x') => out.push_str(&format!("{y:04}-{mo:02}-{d:02}")),
            Some('X') => out.push_str(&format!("{hh:02}:{mm:02}:{ss:02}")),
            Some('%') => out.push('%'),
            Some(other) => {
                out.push('%');
                if bare {
                    out.push('-');
                }
                out.push(other);
            }
            None => {
                out.push('%');
                if bare {
                    out.push('-');
                }
            }
        }
    }
    out
}

/// Convert a unix epoch (seconds, UTC) to civil time.
/// Returns `(year, month [1-12], day [1-31], hour, minute, second,
/// weekday [0=Sun..6=Sat], yearday [1-366])`.
///
/// Algorithm: Howard Hinnant, "civil_from_days".
fn civil_from_epoch(epoch: i64) -> (i64, u32, u32, u32, u32, u32, u32, u32) {
    let days = epoch.div_euclid(86_400);
    let rem = epoch.rem_euclid(86_400) as u32;
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;

    // Shift epoch so that day 0 = 0000-03-01 (start of the Gregorian cycle).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y_shifted = yoe as i64 + era * 400;
    let doy = (doe - (365 * yoe + yoe / 4 - yoe / 100)) as u32;
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m_shifted = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m_shifted <= 2 {
        y_shifted + 1
    } else {
        y_shifted
    };

    // Day-of-year via leap-year flag.
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let cum: [u32; 13] = if leap {
        [0, 31, 60, 91, 121, 152, 182, 213, 244, 274, 305, 335, 366]
    } else {
        [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334, 365]
    };
    let yday = cum[(m_shifted - 1) as usize] + d;

    // Weekday: Unix epoch day 0 was a Thursday (4).
    let wday = (((days + 4) % 7 + 7) % 7) as u32;

    (year, m_shifted, d, hh, mm, ss, wday, yday)
}

/// Inverse of `civil_from_epoch`: convert a UTC civil date/time to a unix
/// epoch in seconds. Algorithm: Howard Hinnant, "days_from_civil".
fn epoch_from_civil(y: i64, m: u32, d: u32, hh: u32, mm: u32, ss: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = (y - era * 400) as u64; // [0, 399]
    let m_u = m as u64;
    let d_u = d as u64;
    let doy = (153 * if m_u > 2 { m_u - 3 } else { m_u + 9 } + 2) / 5 + d_u - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    let days = era * 146_097 + doe as i64 - 719_468;
    days * 86_400 + (hh as i64) * 3600 + (mm as i64) * 60 + ss as i64
}

/// `Os.parsedate(input, format?) -> integer?`
///
/// Parses `input` against `format` (default `%Y-%m-%d`) and returns the
/// matching unix epoch in seconds (UTC). Supported specifiers mirror
/// `Os.date`: `%Y %m %d %H %M %S %y %%`. Literal characters in the
/// format must match exactly. Returns `nil` on any mismatch — callers
/// are expected to handle the failure case.
fn os_parsedate(args: &[Value]) -> Result<Vec<Value>, String> {
    let input = expect_string("Os.parsedate", args, 0)?;
    let format = match args.get(1) {
        Some(Value::Str(s)) => (**s).clone(),
        Some(Value::Nil) | None => "%Y-%m-%d".to_string(),
        Some(other) => {
            return Err(format!(
                "Os.parsedate: format must be a string, got `{}`",
                other.type_name()
            ));
        }
    };

    let in_bytes = input.as_bytes();
    let fmt_bytes = format.as_bytes();
    let mut i = 0usize;
    let mut j = 0usize;
    let mut year: i64 = 1970;
    let mut month: u32 = 1;
    let mut day: u32 = 1;
    let mut hour: u32 = 0;
    let mut minute: u32 = 0;
    let mut second: u32 = 0;

    fn take_digits(s: &[u8], i: &mut usize, n: usize) -> Option<u64> {
        if *i + n > s.len() {
            return None;
        }
        let slice = &s[*i..*i + n];
        if !slice.iter().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let mut v: u64 = 0;
        for &c in slice {
            v = v * 10 + (c - b'0') as u64;
        }
        *i += n;
        Some(v)
    }

    while j < fmt_bytes.len() {
        if fmt_bytes[j] != b'%' {
            if i >= in_bytes.len() || in_bytes[i] != fmt_bytes[j] {
                return Ok(vec![Value::Nil]);
            }
            i += 1;
            j += 1;
            continue;
        }
        j += 1;
        if j >= fmt_bytes.len() {
            return Ok(vec![Value::Nil]);
        }
        let spec = fmt_bytes[j];
        j += 1;
        match spec {
            b'Y' => match take_digits(in_bytes, &mut i, 4) {
                Some(v) => year = v as i64,
                None => return Ok(vec![Value::Nil]),
            },
            b'y' => match take_digits(in_bytes, &mut i, 2) {
                Some(v) => year = 2000 + v as i64,
                None => return Ok(vec![Value::Nil]),
            },
            b'm' => match take_digits(in_bytes, &mut i, 2) {
                Some(v) if (1..=12).contains(&v) => month = v as u32,
                _ => return Ok(vec![Value::Nil]),
            },
            b'd' => match take_digits(in_bytes, &mut i, 2) {
                Some(v) if (1..=31).contains(&v) => day = v as u32,
                _ => return Ok(vec![Value::Nil]),
            },
            b'H' => match take_digits(in_bytes, &mut i, 2) {
                Some(v) if v < 24 => hour = v as u32,
                _ => return Ok(vec![Value::Nil]),
            },
            b'M' => match take_digits(in_bytes, &mut i, 2) {
                Some(v) if v < 60 => minute = v as u32,
                _ => return Ok(vec![Value::Nil]),
            },
            b'S' => match take_digits(in_bytes, &mut i, 2) {
                Some(v) if v < 60 => second = v as u32,
                _ => return Ok(vec![Value::Nil]),
            },
            b'%' => {
                if i >= in_bytes.len() || in_bytes[i] != b'%' {
                    return Ok(vec![Value::Nil]);
                }
                i += 1;
            }
            _ => return Ok(vec![Value::Nil]),
        }
    }

    if i != in_bytes.len() {
        return Ok(vec![Value::Nil]);
    }

    let epoch = epoch_from_civil(year, month, day, hour, minute, second);
    Ok(vec![Value::Int(epoch)])
}

// ─── FsInfo / FsKind ───────────────────────────────────────────────────────

fn install_fskind_enum(env: &Rc<RefCell<Prelude>>) {
    let kind = installed_once(&FS_KIND_ENUM, || build_enum("FsKind", &FS_KIND_VARIANTS));
    env.borrow_mut()
        .define("FsKind".to_string(), Value::Enum(kind));
}

/// A prelude enum `name` of `variants`, given in declaration order: the
/// index is the tag, and each variant's value is its string.
fn build_enum(name: &str, variants: &[(&str, &str)]) -> Rc<EnumObject> {
    let mut variant_dict = fxmap();
    let mut by_tag = Vec::with_capacity(variants.len());
    let mut tags = fxmap();
    for (tag, (vname, vvalue)) in variants.iter().enumerate() {
        let variant = Rc::new(EnumVariantObject::valued(
            name.to_string().into(),
            (*vname).to_string().into(),
            tag as u32,
            Some(Value::Str(SauleStr::new((*vvalue).to_string()))),
            None,
        ));
        variant_dict.insert((*vname).to_string(), Rc::clone(&variant));
        by_tag.push(Some(variant));
        tags.insert((*vname).to_string(), tag as u32);
    }
    let built = Rc::new(EnumObject {
        name: name.to_string(),
        variants: variant_dict.clone(),
        by_tag,
        tags,
        tuple_variants: Default::default(),
        methods: Default::default(),
    });
    for v in variant_dict.values() {
        *v.enum_obj.borrow_mut() = Some(built.clone());
    }
    built
}

/// The fields `Os.fsInfo` fills, in slot order.
///
/// This list *is* the class's shape: instances are slot-based, so the
/// declaration and the code that populates it have to agree. Keeping them
/// next to each other is what makes that checkable at a glance.
const FSINFO_FIELDS: [&str; 5] = ["path", "kind", "size", "modifiedAt", "readOnly"];

/// Phantom `FsInfo` class — only used so `Value::Instance(...)` prints
/// "<instance of FsInfo>" and so the semantic registry's class name
/// lookup resolves. Has no user-callable methods of its own; field access
/// goes through the class's [`FieldLayout`] like any other instance.
fn install_fsinfo_class(env: &Rc<RefCell<Prelude>>) {
    let class = installed_once(&FSINFO_CLASS, || {
        let field_defs: Vec<FieldDef> = FSINFO_FIELDS
            .iter()
            .map(|n| FieldDef {
                name: (*n).to_string(),
            })
            .collect();
        let layout = Rc::new(crate::value::FieldLayout::build(None, &field_defs));
        Rc::new(ClassObject {
            interfaces: Vec::new(),
            name: "FsInfo".to_string(),
            parent: None,
            layout,
            methods: Default::default(),
            static_fields: RefCell::new(Default::default()),
            slot_statics: None,
            static_methods: Default::default(),
        })
    });
    env.borrow_mut()
        .define("FsInfo".to_string(), Value::Class(class));
}

fn fskind_variant(kind: &str) -> Value {
    // The installed prelude variant, so `info.kind == FsKind.Dir` holds in
    // every module (see `FS_KIND_ENUM`). Falls back to a freshly-constructed
    // variant if the enum isn't installed (which would only happen if the
    // stdlib wasn't loaded).
    if let Some(v) = installed_variant(&FS_KIND_ENUM, kind) {
        return v;
    }
    Value::EnumVariant(Rc::new(EnumVariantObject::valued(
        "FsKind".to_string().into(),
        kind.to_string().into(),
        tag_in(&FS_KIND_VARIANTS, kind),
        Some(Value::Str(SauleStr::new(kind.to_ascii_lowercase()))),
        None,
    )))
}

/// `Os.fsInfo(path?) -> FsInfo?`
///
/// `path = nil` (or omitted) reports on the current working directory.
/// When a path is given but doesn't exist, returns `nil` so callers can
/// distinguish "missing" from "present but failed to stat" — any other
/// metadata error also collapses to `nil`.
fn os_fs_info(args: &[Value]) -> Result<Vec<Value>, String> {
    let path: String = match args.first() {
        Some(Value::Str(s)) => (**s).clone(),
        Some(Value::Nil) | None => match std::env::current_dir() {
            Ok(p) => p.to_string_lossy().into_owned(),
            Err(_) => return Ok(nil_vec()),
        },
        Some(other) => {
            return Err(format!(
                "Os.fsInfo: path must be a string or nil, got `{}`",
                other.type_name()
            ));
        }
    };

    // `symlink_metadata` so we can report `Symlink` instead of silently
    // following the link.
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(_) => return Ok(nil_vec()),
    };

    let kind_str = if meta.file_type().is_symlink() {
        "Symlink"
    } else if meta.is_dir() {
        "Dir"
    } else if meta.is_file() {
        "File"
    } else {
        "Other"
    };

    // Not a clock read: this converts the timestamp the filesystem already
    // gave us, so it needs no `Platform` and cannot panic on wasm.
    let modified_at = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| Value::Int(d.as_secs() as i64))
        .unwrap_or(Value::Nil);

    let class = FSINFO_CLASS
        .with(|slot| slot.borrow().clone())
        .ok_or_else(|| "Os.fsInfo: FsInfo class not installed".to_string())?;

    let mut inst = InstanceObject::new(class);
    inst.set_field("path", Value::Str(SauleStr::new(path)));
    inst.set_field("kind", fskind_variant(kind_str));
    inst.set_field("size", Value::Int(meta.len() as i64));
    inst.set_field("modifiedAt", modified_at);
    inst.set_field("readOnly", Value::Bool(meta.permissions().readonly()));

    Ok(vec![Value::Instance(Rc::new(RefCell::new(inst)))])
}

// ─── builtin registries (consumed by saule-semantic) ───────────────────────

/// Return synthetic [`ClassInfo`] / [`EnumInfo`] entries for `Os`-owned
/// builtin types whose declarations don't exist in user source.
pub fn builtin_registries() -> (
    saule_semantic::ClassRegistry,
    saule_semantic::InterfaceRegistry,
    saule_semantic::EnumRegistry,
) {
    use saule_ast::Type;
    use saule_semantic::{ClassInfo, EnumInfo};

    let mut classes = saule_semantic::ClassRegistry::new();
    let ifaces = saule_semantic::InterfaceRegistry::new();
    let mut enums = saule_semantic::EnumRegistry::new();

    // FsKind ────────────────────────────────────────────────────────────
    let mut fskind = EnumInfo::default();
    for (v, _) in FS_KIND_VARIANTS {
        fskind.add_variant(v, saule_semantic::VariantInfo::default());
    }
    enums.insert("FsKind".to_string(), fskind);

    // OsPlatform ────────────────────────────────────────────────────────
    // `Os.platform()` is declared to return one of these, so an annotation
    // naming it has to resolve — without the entry `local p: OsPlatform`
    // named a type the checker had never heard of.
    let mut platform = EnumInfo::default();
    for (v, _) in OS_PLATFORM_VARIANTS {
        platform.add_variant(v, saule_semantic::VariantInfo::default());
    }
    enums.insert("OsPlatform".to_string(), platform);

    // FsInfo ────────────────────────────────────────────────────────────
    let mut info = ClassInfo {
        // A native declaration has no generic parameters to bound.
        type_bounds: Vec::new(),
        type_params: Vec::new(),
        parent_args: Vec::new(),
        implements_args: Vec::new(),
        parent: None,
        implements: Vec::new(),
        members: Default::default(),
        field_types: Default::default(),
        static_fields: Default::default(),
        const_fields: Default::default(),
        methods: Default::default(),
        native_module: None,
    };
    let fields: [(&str, Type); 5] = [
        ("path", Type::Named("string".to_string())),
        ("kind", Type::Named("FsKind".to_string())),
        ("size", Type::Named("integer".to_string())),
        (
            "modifiedAt",
            Type::Nullable(Box::new(Type::Named("integer".to_string()))),
        ),
        ("readOnly", Type::Named("boolean".to_string())),
    ];
    for (name, ty) in fields {
        info.members.insert(name.to_string(), false);
        info.field_types.insert(name.to_string(), ty);
    }
    classes.insert("FsInfo".to_string(), info);

    (classes, ifaces, enums)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The standard prelude, as the compiler builds it for a module.
    // 2025-12-05 09:21:07 UTC, a Friday; and 2025-12-05 21:04:00.
    const MORNING: i64 = 1_764_926_467;
    const EVENING: i64 = 1_764_968_640;

    #[test]
    fn date_says_months_and_weekdays_by_name() {
        assert_eq!(format_epoch("%A %d %B %Y", MORNING), "Friday 05 December 2025");
        assert_eq!(format_epoch("%a %b", MORNING), "Fri Dec");
    }

    #[test]
    fn date_drops_a_number_s_padding_after_a_dash() {
        assert_eq!(format_epoch("%-d %B at %H:%M", MORNING), "5 December at 09:21");
        assert_eq!(format_epoch("%-m/%-d %-H:%M", MORNING), "12/5 9:21");
        assert_eq!(format_epoch("[%e] [%-e]", MORNING), "[ 5] [5]");
    }

    #[test]
    fn date_has_a_twelve_hour_clock() {
        assert_eq!(format_epoch("%I:%M %p", MORNING), "09:21 AM");
        assert_eq!(format_epoch("%-I:%M %p", EVENING), "9:04 PM");
    }

    #[test]
    fn date_leaves_what_it_does_not_know_as_written() {
        assert_eq!(format_epoch("%Q %-Q 100%%", MORNING), "%Q %-Q 100%");
        assert_eq!(format_epoch("%Y-%m-%d %H:%M:%S", MORNING), "2025-12-05 09:21:07");
    }

    fn prelude() -> Rc<RefCell<Prelude>> {
        crate::init();
        Prelude::with_std()
    }

    fn named(prelude: &Rc<RefCell<Prelude>>, name: &str) -> Value {
        prelude.borrow().get(name).expect("installed")
    }

    fn enum_of(value: Value) -> Rc<EnumObject> {
        match value {
            Value::Enum(e) => e,
            other => panic!("not an enum: {other:?}"),
        }
    }

    /// The prelude is installed once per module the compiler compiles, and
    /// again by the runtime. Every install has to name the same enums, or
    /// `==` holds only in whichever module's prelude came last; and the
    /// same class, so there is one `FsInfo`.
    #[test]
    fn every_prelude_names_the_same_enums_and_class() {
        let first = prelude();
        let second = prelude();
        for name in ["OsPlatform", "FsKind"] {
            assert!(
                Rc::ptr_eq(
                    &enum_of(named(&first, name)),
                    &enum_of(named(&second, name))
                ),
                "two {name}s"
            );
        }
        let class = |p: &Rc<RefCell<Prelude>>| match named(p, "FsInfo") {
            Value::Class(c) => c,
            other => panic!("not a class: {other:?}"),
        };
        assert!(Rc::ptr_eq(&class(&first), &class(&second)), "two FsInfos");
    }

    /// What `Os.platform` hands out is the variant an earlier prelude names,
    /// not only the latest's.
    #[test]
    fn os_platform_is_the_variant_every_prelude_names() {
        let earlier = prelude();
        let _later = prelude();
        let Value::EnumVariant(given) = os_platform(&[]).expect("a platform")[0].clone() else {
            panic!("Os.platform gave no variant");
        };
        let platform = enum_of(named(&earlier, "OsPlatform"));
        let named_variant = platform
            .variants
            .get(&*given.variant_name)
            .expect("a known variant");
        assert!(Rc::ptr_eq(&given, named_variant));
    }

    #[test]
    fn fs_kind_is_the_variant_every_prelude_names() {
        let earlier = prelude();
        let _later = prelude();
        let Value::EnumVariant(given) = fskind_variant("Dir") else {
            panic!("no variant");
        };
        let kind = enum_of(named(&earlier, "FsKind"));
        assert!(Rc::ptr_eq(&given, kind.variants.get("Dir").expect("Dir")));
    }
}
