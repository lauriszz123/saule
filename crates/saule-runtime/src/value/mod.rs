//! Runtime values.
//!
//! The [`Value`] enum lives here; each variant's payload is defined in its
//! own submodule:
//!
//! | Module       | Contents                                       |
//! |--------------|------------------------------------------------|
//! | [`function`] | `NativeFn`, `NativeClosure`, `VmFunctionRef`   |
//! | [`class`]    | `ClassObject`, `InstanceObject`, `FieldDef`    |
//! | [`enum_`]    | `EnumObject`, `EnumVariantObject`              |
//! | [`interface`]| `InterfaceObject`                              |
//! | [`table`]    | `TableObject`, `TableKey`                      |
//! | [`bytes`]    | `SauleBytes`                                   |
//! | [`file`]     | `FileHandle`                                   |
//! | [`process`]  | `ProcessHandle`, `Stream`                      |
//! | [`foreign`]  | `ForeignObject`, `ForeignClass`                |
//! | [`coroutine`]| `VmCoroutine`, `CoroutineRef`                  |
//!
//! When adding a new variant, remember to extend [`Value::type_name`],
//! [`Value::is_truthy`], [`Value::to_display_string`], and the `PartialEq`
//! impl below.

pub mod bytes;
pub mod class;
pub mod coroutine;
pub mod enum_;
pub mod file;
pub mod foreign;
pub mod function;
pub mod interface;
pub mod process;
pub mod str;
pub mod table;

use std::cell::RefCell;
use std::rc::Rc;

pub use bytes::{SauleBytes, hash_bytes};
pub use class::{ClassObject, FieldDef, FieldLayout, InstanceObject, MethodRef, SlotStatics};
pub use coroutine::{CoroutineRef, VmCoroutine};
pub use enum_::{EnumObject, EnumVariantObject};
pub use file::FileHandle;
pub use foreign::{ForeignClass, ForeignObject};
pub use function::{
    CallSession, Comparison, NativeClosure, NativeFn, QuickFn, Upvalue, VmFunction, VmFunctionRef,
};
pub use interface::InterfaceObject;
pub use process::ProcessHandle;
pub use str::{SauleStr, hash_str};
pub use table::{TableKey, TableObject};

/// A Saule runtime value.
#[derive(Debug)]
pub enum Value {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    /// Shared by reference so cloning a value is cheap, and carrying its own
    /// hash so a table never walks the same bytes twice. See [`SauleStr`].
    Str(SauleStr),
    /// A byte string: arbitrary bytes, with no encoding promised. Shared by
    /// reference like [`Value::Str`], and kept a separate type from it so
    /// that nothing converts between text and bytes implicitly. See
    /// [`SauleBytes`].
    Bytes(SauleBytes),
    /// Hybrid table storage: a dense array part plus a hashmap part. `table<T>`
    /// uses only the array; `table<K, V>` uses the map (and may also use the
    /// array when keys happen to be positive integers). Shared by reference so
    /// aliasing behaves like Lua tables.
    Table(Rc<RefCell<TableObject>>),
    /// Built-in function written in Rust (e.g. `print`).
    Native(Rc<NativeFn>),
    /// Built-in function with captured Rust state (e.g. iterators). Same call
    /// shape as `Native` but stateful and may return multiple values.
    NativeClosure(Rc<NativeClosure>),
    /// A user-defined function or lambda, compiled to bytecode. Opaque
    /// here — only `saule-vm` can run one; see [`VmFunction`].
    VmFunction(Rc<VmFunctionRef>),
    /// A class declaration — carries its statics, instance template, and
    /// optional parent. Compared by identity.
    Class(Rc<ClassObject>),
    /// An instance produced by calling a class: `ClassName(args)`. Fields are
    /// mutable
    /// behind a `RefCell`; identity is the `Rc` pointer.
    Instance(Rc<RefCell<InstanceObject>>),
    /// An enum variant: carries the enum name, variant name, and optional
    /// value. Compared by identity so each access to `Status.Alive` returns
    /// the same `Rc` pointer.
    EnumVariant(Rc<EnumVariantObject>),
    /// An enum declaration — carries its variants and methods.
    Enum(Rc<EnumObject>),
    /// An interface declaration — carries method signatures.
    Interface(Rc<InterfaceObject>),
    /// An open (or closed) file handle returned by `Io.open` and the
    /// `Io.stdin`/`stdout`/`stderr` statics. Methods are dispatched via a
    /// static table inside `stdlib::io`.
    File(Rc<RefCell<FileHandle>>),
    /// A child process spawned by `Os.spawn`, still running or finished.
    /// Methods are dispatched via `stdlib::process`, the way `File`'s are.
    Process(Rc<RefCell<ProcessHandle>>),
    /// An object of a class a native package defines. Its memory is the
    /// package's; this holds one reference to it. To a program it is an
    /// instance like any other.
    Foreign(Rc<ForeignObject>),
    /// A coroutine, or the yielder its body is handed. Implemented by the
    /// VM and held opaquely, like [`Value::VmFunction`]; see
    /// [`coroutine`]. Compared by identity.
    Coroutine(Rc<CoroutineRef>),
}

/// Copying a value is the single most common thing the engines do — every
/// register move, every field read, every table lookup — and the derived
/// `clone` was one out-of-line call for all of it.
///
/// Fifteen variants of refcount bumping is more than LLVM will inline into a
/// dispatch loop, so it emitted a `bl` even for `Value::Int(3)`: a call, a
/// jump table and a spill to copy sixteen bytes. Splitting the scalars out
/// gives the caller a 16-byte move inline, and leaves the heap variants —
/// where an `Rc` increment is the real work anyway — behind the call they
/// were always going to need.
///
/// **One test for "scalar", not four arms.** The split used to match `Nil`,
/// `Bool`, `Int` and `Float` separately, rebuilding each, and LLVM lowered
/// that to a jump table on the tag: every inlined copy — every `MOVE`,
/// `GETF` and `LOADK`, a third of all instructions executed — carried a
/// second indirect branch after the dispatch's own, predicted on the type
/// of the value being copied. But copying any of the four is the same
/// sixteen bytes, so one compare picks the path. That was 14% across the
/// suite (geomean against Lua 1.72x → 1.52x; `oop` −25%, `closure` −23%):
/// more than any change to the call path, for a branch that should never
/// have been indirect.
///
/// **The call takes a share and returns nothing.** It used to return the
/// clone, and a `Value` is returned through memory: written there as a tag
/// and a payload, two stores, and read back by the caller as sixteen bytes
/// in one load — which neither store can answer, so the load waited for
/// both to reach memory, a dozen cycles and more. That was every copy of a
/// string or a table: 22% of the samples of a loop over
/// `String.sub(s, i, i)` sat on the one instruction after that load. A
/// clone of a heap value is its bits and one more share of what they point
/// to, so the call now only takes the share ([`Value::retain`]) and the
/// bits are copied here from the value itself, which has been where it is
/// for longer.
impl Clone for Value {
    #[inline]
    fn clone(&self) -> Value {
        if !self.is_scalar() {
            self.retain();
        }
        // SAFETY: a scalar owns nothing, so its bits are the whole value
        // and copying them is a complete clone. Anything else is a pointer
        // to a shared allocation, and `retain` has just taken the share
        // these bits will give back when they are dropped.
        unsafe { std::ptr::read(self) }
    }
}

impl Value {
    /// Does this value own nothing — no `Rc`, so no destructor to run?
    ///
    /// [`clone_heap`](Self::clone_heap)'s split, for the drop side. Writing
    /// a register is `*slot = v`, which drops what was there, and the
    /// compiler cannot see that on the arithmetic path what was there is an
    /// `Int` every time — so it emits a call to `Value`'s drop glue per
    /// instruction, to run nothing. This lets the caller settle it inline.
    #[inline(always)]
    pub fn is_scalar(&self) -> bool {
        matches!(
            self,
            Value::Nil | Value::Bool(_) | Value::Int(_) | Value::Float(_)
        )
    }

    /// [`Clone::clone`] for a value that was written a moment ago by code
    /// that writes a tag and a payload: a register an instruction has just
    /// filled, the result of a function that has just returned.
    ///
    /// `clone` copies a scalar as its sixteen bytes in one load. That is
    /// the right copy everywhere but here: a load that straddles two
    /// stores still on their way to memory waits for both to land, a dozen
    /// cycles, where a load of the same part that was stored does not wait
    /// at all. This reads the tag and then the payload, as they were
    /// written. Not for general use: it is the jump on the tag that
    /// `clone` was rewritten to be rid of.
    #[inline(always)]
    pub fn clone_parts(&self) -> Value {
        match self {
            Value::Int(n) => Value::Int(*n),
            Value::Float(f) => Value::Float(*f),
            Value::Bool(b) => Value::Bool(*b),
            Value::Nil => Value::Nil,
            _ => self.clone_heap(),
        }
    }

    /// `*self = v`, without the call to drop glue that the assignment
    /// makes to drop a number: [`is_scalar`](Self::is_scalar)'s reason.
    #[inline(always)]
    pub fn store(&mut self, v: Value) {
        if self.is_scalar() {
            // SAFETY: what is overwritten owns nothing, so there is no
            // destructor to skip; `self` is a valid `&mut Value`.
            unsafe { std::ptr::write(self, v) };
        } else {
            *self = v;
        }
    }

    /// `*self = from.clone_parts()`, written from inside each arm.
    ///
    /// Written as the one assignment, the four arms meet in a temporary on
    /// the stack, filled as a tag and a payload and then read back whole to
    /// be stored: the very load [`clone_parts`](Self::clone_parts) is there
    /// to avoid, made a line later.
    #[inline(always)]
    pub fn store_parts(&mut self, from: &Value) {
        match from {
            Value::Int(n) => self.store(Value::Int(*n)),
            Value::Float(f) => self.store(Value::Float(*f)),
            Value::Bool(b) => self.store(Value::Bool(*b)),
            Value::Nil => self.store(Value::Nil),
            other => *self = other.clone_heap(),
        }
    }

    /// Push `from.clone_parts()` onto `out`: [`store_parts`](Self::store_parts)
    /// for the end of a list.
    #[inline(always)]
    pub fn push_parts(out: &mut Vec<Value>, from: &Value) {
        match from {
            Value::Int(n) => out.push(Value::Int(*n)),
            Value::Float(f) => out.push(Value::Float(*f)),
            Value::Bool(b) => out.push(Value::Bool(*b)),
            Value::Nil => out.push(Value::Nil),
            other => out.push(other.clone_heap()),
        }
    }

    /// The refcounting half of [`Clone`], deliberately out of line: one
    /// more share of what this value points to, for a copy of its bits to
    /// own. `Value`'s `Clone` says why it does not make the copy.
    ///
    /// Not `cold` — strings and tables are ordinary traffic. Just too big to
    /// be worth duplicating at the hundred-odd sites that copy a value.
    #[inline(never)]
    fn retain(&self) {
        use std::mem::forget;
        match self {
            Value::Str(s) => forget(s.clone()),
            Value::Bytes(b) => forget(b.clone()),
            Value::Table(t) => forget(Rc::clone(t)),
            Value::Native(f) => forget(Rc::clone(f)),
            Value::NativeClosure(f) => forget(Rc::clone(f)),
            Value::VmFunction(f) => forget(Rc::clone(f)),
            Value::Class(c) => forget(Rc::clone(c)),
            Value::Instance(i) => forget(Rc::clone(i)),
            Value::EnumVariant(v) => forget(Rc::clone(v)),
            Value::Enum(e) => forget(Rc::clone(e)),
            Value::Interface(i) => forget(Rc::clone(i)),
            Value::File(h) => forget(Rc::clone(h)),
            Value::Process(h) => forget(Rc::clone(h)),
            Value::Foreign(o) => forget(Rc::clone(o)),
            Value::Coroutine(c) => forget(Rc::clone(c)),
            // The scalars never reach here, and own nothing.
            Value::Nil | Value::Bool(_) | Value::Int(_) | Value::Float(_) => {}
        }
    }

    /// A clone of a value that is not a scalar, as a value: for the few
    /// places that have already found that out and want the clone itself.
    #[inline]
    fn clone_heap(&self) -> Value {
        self.retain();
        // SAFETY: as in `clone`.
        unsafe { std::ptr::read(self) }
    }
}

impl Value {
    /// Human-readable type name for error messages — matches the names used
    /// in the README's type system.
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Nil => "nil",
            Value::Bool(_) => "boolean",
            Value::Int(_) => "integer",
            Value::Float(_) => "float",
            Value::Str(_) => "string",
            Value::Bytes(_) => "bytes",
            Value::Table(_) => "table",
            Value::Native(_) | Value::NativeClosure(_) | Value::VmFunction(_) => "function",
            Value::Class(_) => "class",
            // A native class's object is an instance to the program; which
            // side of the boundary its memory is on is not its concern.
            Value::Instance(_) | Value::Foreign(_) => "instance",
            Value::EnumVariant(_) => "enum",
            Value::Enum(_) => "enum",
            Value::Interface(_) => "interface",
            Value::File(_) => "file",
            Value::Process(_) => "process",
            Value::Coroutine(c) => c.type_name(),
        }
    }

    /// Lua-style truthiness: only `nil` and `false` are falsy.
    pub fn is_truthy(&self) -> bool {
        !matches!(self, Value::Nil | Value::Bool(false))
    }

    /// Format used by `print` and the `..` operator.
    pub fn to_display_string(&self) -> String {
        match self {
            Value::Nil => "nil".into(),
            Value::Bool(b) => if *b { "true" } else { "false" }.into(),
            // Not `n.to_string()`: see `crate::itoa` for why the detour
            // through `Display` is worth avoiding on a path this hot.
            Value::Int(n) => crate::itoa::i64_to_string(*n),
            Value::Float(f) => {
                // Always show a decimal point so floats are visually distinct
                // from ints, matching the README's display style.
                if f.fract() == 0.0 && f.is_finite() {
                    format!("{f:.1}")
                } else {
                    f.to_string()
                }
            }
            Value::Str(s) => (**s).clone(),
            // Never the bytes themselves. `print` writes to a terminal and
            // `..` builds a string, and a buffer that is not text has no
            // business in either — `Bytes.toHex` is the way to look at one.
            Value::Bytes(b) => format!("<bytes len={}>", b.len()),
            Value::Table(items) => {
                let t = items.borrow();
                let array_parts = t.array.iter().map(Value::to_display_string);
                let map_parts = t
                    .map
                    .iter()
                    .map(|(k, v)| format!("{}={}", k.display(), v.to_display_string()));
                let parts: Vec<String> = array_parts.chain(map_parts).collect();
                format!("{{{}}}", parts.join(", "))
            }
            Value::EnumVariant(ev) => {
                format!("{}.{}", ev.enum_name, ev.variant_name)
            }
            Value::Enum(e) => format!("<enum {}>", e.name),
            Value::Interface(iface) => format!("<interface {}>", iface.name),
            Value::Native(nf) => format!("<native fn {}>", nf.name),
            Value::NativeClosure(nc) => format!("<native fn {}>", nc.name),
            Value::VmFunction(f) => match f.vm_name() {
                Some(n) => format!("<fn {n}>"),
                None => "<lambda>".into(),
            },
            Value::Class(c) => format!("<class {}>", c.name),
            Value::Instance(i) => {
                let i = i.borrow();
                // An error prints as what went wrong.
                match crate::stdlib::errors::message_of(&i) {
                    Some(text) => text,
                    None => format!("<instance of {}>", i.class.name),
                }
            }
            Value::Foreign(o) => format!("<instance of {}>", o.class.name),
            Value::File(h) => format!("{:?}", h.borrow()),
            Value::Process(h) => format!("{:?}", h.borrow()),
            Value::Coroutine(c) => format!("<{}>", c.type_name()),
        }
    }
}

// Equality is used by tests and by the `==` / `!=` operators. Functions
// (native or user-defined) compare by identity.
impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::Nil, Value::Nil) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => a == b,
            // Pointer first, then contents. Two strings that came from the
            // intern table *are* the same allocation, so the common
            // comparison in a scanner — a character against a literal —
            // answers in one instruction instead of a length check and a
            // memcmp. Falling through to the content compare is what keeps
            // this correct for strings that were never interned.
            (Value::Str(a), Value::Str(b)) => a == b,
            // By contents, like strings. A `bytes` is never equal to a
            // `string`, even one holding the same UTF-8: the fallthrough
            // below answers that, and the typechecker rejects the
            // comparison before it is ever asked.
            (Value::Bytes(a), Value::Bytes(b)) => a == b,
            (Value::Table(a), Value::Table(b)) => Rc::ptr_eq(a, b),
            (Value::Native(a), Value::Native(b)) => Rc::ptr_eq(a, b),
            (Value::NativeClosure(a), Value::NativeClosure(b)) => Rc::ptr_eq(a, b),
            // Compare the data pointers rather than the fat pointers: two
            // `Rc<dyn VmFunction>` to the same closure can carry vtable
            // pointers that a linker was free to duplicate.
            (Value::VmFunction(a), Value::VmFunction(b)) => {
                std::ptr::eq(Rc::as_ptr(a) as *const (), Rc::as_ptr(b) as *const ())
            }
            (Value::Class(a), Value::Class(b)) => Rc::ptr_eq(a, b),
            (Value::Instance(a), Value::Instance(b)) => Rc::ptr_eq(a, b),
            (Value::EnumVariant(a), Value::EnumVariant(b)) => Rc::ptr_eq(a, b),
            (Value::Enum(a), Value::Enum(b)) => Rc::ptr_eq(a, b),
            (Value::Interface(a), Value::Interface(b)) => Rc::ptr_eq(a, b),
            (Value::File(a), Value::File(b)) => Rc::ptr_eq(a, b),
            (Value::Process(a), Value::Process(b)) => Rc::ptr_eq(a, b),
            // By the package's object, not by our wrapper: the same object
            // returned twice is two wrappers, each owning a reference.
            (Value::Foreign(a), Value::Foreign(b)) => a.ptr() == b.ptr(),
            (Value::Coroutine(a), Value::Coroutine(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}
