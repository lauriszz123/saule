//! What a class, interface, enum, static field or type test *is*, as compiled.
//!
//! These are the layout decisions Pass 1 made, frozen into the chunk: which
//! slot a field occupies, which vtable index a method answers to, which tag
//! an enum variant carries. The VM materialises runtime objects from them
//! without ever re-deriving any of it.

use std::collections::HashMap;
use std::rc::Rc;

use saule_runtime::value::FieldLayout;

use super::{ClassIdx, ConstIdx, EnumIdx, InterfaceIdx, ProtoIdx};

/// A compiled class (§8.1). Field slots and vtable slots are both
/// *prefix-extensions* of the parent's, which is what makes an instruction
/// compiled against a static type correct for any subclass receiver.
#[derive(Debug, Clone)]
pub struct ClassProto {
    pub name: Rc<str>,
    /// Which module declared this class.
    ///
    /// The class table is program-global, but `vtable` and `static_methods`
    /// hold **proto** indices and those are per chunk. Without this a
    /// `CALLM` on a class from another module would load proto 7 of the
    /// *calling* module — a different function, silently.
    pub module: usize,
    pub parent: Option<ClassIdx>,
    pub layout: Rc<FieldLayout>,
    /// Constant indices for each field slot, present when every default is a
    /// constant. `NEW` then clones a template instead of running code.
    pub field_template: Option<Vec<ConstIdx>>,
    /// Synthetic proto initializing fields whose defaults are not constant.
    /// Runs the parent's first, mirroring `init_fields`'s recursion.
    pub field_init: Option<ProtoIdx>,
    /// Instance methods by slot; parent slots inherited, overrides written
    /// in place, new methods appended.
    pub vtable: Vec<ProtoIdx>,
    /// Which class **declared** the body in each [`vtable`](Self::vtable)
    /// slot. Same length as `vtable`, and the reason it has to exist:
    ///
    /// a `ProtoIdx` means nothing outside its own chunk, and an *inherited*
    /// slot holds an index into the **ancestor's** chunk, not this class's.
    /// `module` answers for the class, so reading a vtable slot through it
    /// loads proto 52 of the subclass's module where the parent's module was
    /// meant — a different function, or a panic when the subclass's chunk is
    /// shorter. `smindex` has always carried the declaring class for the
    /// same reason (see [`StaticSlot`]); the vtable did not, and nothing
    /// caught it until a program with deep cross-module hierarchies compiled
    /// end to end.
    ///
    /// Inherited entries keep naming the ancestor. A slot this class
    /// declares — new or an override — names this class.
    pub vowner: Vec<ClassIdx>,
    /// name -> vtable slot. Compile-time use; the VM indexes directly.
    pub vindex: HashMap<Rc<str>, u16>,
    /// Whether this class declares `implements Assignable<T>`, so a bare `T`
    /// in a slot declared as this class is built with its `of` static.
    ///
    /// On the **program-global** class table rather than in a per-module set,
    /// because the coercion fires at the *binding site*, which is very often
    /// in a module that only imported the class.
    pub assignable: bool,
    pub n_statics: u16,
    /// name -> the class that *declares* the static, and its slot there.
    ///
    /// The declaring class, not this one. Static storage is one vector per
    /// class index, so an inherited name resolved against the *subclass*
    /// would address a second, never-initialized cell — `Derived.total`
    /// would read `nil` where the tree-walker reads the parent's value.
    /// `ClassObject::declaring_static_field` states the same rule for the
    /// tree-walker; carrying the owner in the index is how the compiler
    /// cannot forget it.
    pub sindex: HashMap<Rc<str>, StaticSlot>,
    /// Synthetic proto evaluating static-field initializers, run once when
    /// the class is created.
    pub statics_init: Option<ProtoIdx>,
    pub static_methods: Vec<ProtoIdx>,
    /// name -> the class that *declares* the static method, and its slot
    /// there.
    ///
    /// Flattened like `vindex`, and for the same reason: a subclass must
    /// find an inherited `static fn` in one probe. The declaring class is
    /// carried because `static_methods` is one vector per class index — an
    /// inherited name resolved against the *subclass* would index its own
    /// (empty) vector. The same rule `sindex` follows for static fields.
    pub smindex: HashMap<Rc<str>, StaticSlot>,
    /// interface -> (interface method slot -> this class's vtable slot).
    pub itables: HashMap<InterfaceIdx, Vec<u16>>,
    /// The interfaces this class says it `implements`, and every one those
    /// extend, by the name each was declared with. Not the parent class's:
    /// a question about an instance walks the chain. This is what `v is
    /// Drawable` is answered from — by name, as a class test is, because
    /// the test's type reaches the VM as written.
    pub interfaces: Vec<Rc<str>>,
    /// Vtable slot of `init`, resolved through the inheritance chain.
    pub init: Option<u16>,

    /// vtable slot -> index of the `ClassMember` that fills it.
    ///
    /// Compile-time only: Pass 1 assigns the slots, codegen compiles the
    /// bodies, and nothing at run time consults this. It is not part of the
    /// serializable shape.
    pub member_of_vslot: HashMap<u16, usize>,
    /// static-method slot -> index of the `ClassMember` that fills it.
    pub member_of_sslot: Vec<usize>,
}

/// A compiled interface (§8.4).
///
/// An interface has **no layout of its own** — no fields, no vtable. It is a
/// numbering: method name to a slot, so a call site that only knows
/// "something implementing `Drawable`" can name `draw` by index. Each
/// implementing class carries an `itable` translating those slots into its
/// own vtable slots.
#[derive(Debug, Clone)]
pub struct InterfaceProto {
    pub name: Rc<str>,
    /// Method names in slot order, including any inherited through
    /// `extends`.
    pub methods: Vec<Rc<str>>,
    pub index: HashMap<Rc<str>, u16>,
    /// Every interface this one extends, transitively, by the name each was
    /// declared with. A class implementing this one is all of these too.
    pub ancestors: Vec<Rc<str>>,
}

/// A compiled enum. Variants are dense by tag, in declaration order (§9.1).
#[derive(Debug, Clone)]
pub struct EnumProto {
    pub name: Rc<str>,
    /// Which module declared this enum — a variant's value is an index into
    /// that module's constant pool.
    pub module: usize,
    pub variants: Vec<VariantProto>,
    pub by_name: HashMap<Rc<str>, u32>,
    /// Methods declared on the enum: name -> proto index in the declaring
    /// module's chunk.
    ///
    /// Laid out in pass 1 with a `u32::MAX` placeholder and filled by
    /// `enum_decl` in pass 2, the same two-step every class method takes —
    /// a method may mention a class or enum declared further down the file.
    pub methods: HashMap<Rc<str>, u32>,
}

#[derive(Debug, Clone)]
pub struct VariantProto {
    pub name: Rc<str>,
    /// Number of payload fields; 0 for a bare variant.
    pub arity: u8,
    /// Constant holding the declared value of `Variant = <literal>`.
    ///
    /// Only literals are representable: the tree-walker evaluates the
    /// expression once at declaration time, and a chunk stores constants,
    /// not code. A non-literal is refused rather than mis-evaluated.
    pub value: Option<ConstIdx>,
}

/// Where a static field actually lives: the class that declares it, and its
/// slot in that class's storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StaticSlot {
    pub class: ClassIdx,
    pub slot: u16,
}

/// A `SWITCH` target table (§9.2). `default` catches out-of-range tags,
/// which is how a `match` with a wildcard arm compiles.
#[derive(Debug, Clone)]
pub struct JumpTable {
    pub targets: Vec<u32>,
    pub default: u32,
}

/// A runtime type test, used by `catch`, `as`, and `is`.
#[derive(Debug, Clone)]
pub enum TypeDesc {
    Any,
    Nil,
    Bool,
    Int,
    Float,
    Str,
    Table,
    Function,
    Class(ClassIdx),
    Enum(EnumIdx),
    /// Named rather than indexed: a `catch` may filter on a class that lives
    /// in another module and has no `ClassProto` in this chunk.
    Named(Rc<str>),
    /// `T?` — nil, or whatever the descriptor at this index says.
    ///
    /// An index into the same `type_descs` pool rather than a `Box`, so the
    /// pool stays flat and a chunk stays as serializable as it was.
    ///
    /// **This collapsed to `Any` and that was a live divergence.**
    /// `runtime_matches_type` reads `Type::Nullable(inner)` as
    /// `nil || inner`, so `catch e: string?` does *not* catch a thrown
    /// integer under the tree-walker — while `Any` caught everything under
    /// the VM. Silent: the program ran and printed, it just printed where
    /// the oracle raised. `Type::Tuple` really is `true` on both sides
    /// (`multi-return shapes aren't introspectable here`), so that one stays
    /// `Any`.
    Nullable(u32),
}

/// A `CASTCHK` / `CASTUNWRAP` type test, pre-resolved to something the
/// dispatch loop can answer with a tag compare.
///
/// **Why this exists.** Both opcodes called
/// `saule_runtime::eval::expr::cast::cast`, which walks a
/// [`saule_ast::Type`] and ends in `matches_named` — a `match` on a `&str`.
/// So proving that an `Int` is an `integer` meant string comparisons, every
/// time the instruction ran: measured at **10.3ns per `CASTUNWRAP`**, and
/// `sort` executes 6.67 million of them, about a quarter of its run.
///
/// The type is fixed when the chunk is compiled, so the walk is loop
/// invariant across the whole program and is done once, here.
///
/// **The fallback is the point, not an afterthought.** Only the shallow
/// primitive tests are resolved; `table<T>` is elementwise, a class name
/// walks the inheritance chain, and both stay [`CastTest::Deep`] and still
/// call the tree-walker's own `cast`. That is the "reuse rather than
/// reimplement" rule holding: this is a *cache* of `matches_named`'s
/// primitive arms, not a second implementation of casting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CastFast {
    pub test: CastTest,
    /// `T?` — a `nil` passes in addition to whatever `test` admits.
    pub nullable: bool,
}

/// The shallow half of [`CastFast`]. One variant per arm of
/// `matches_named`, plus [`Deep`](CastTest::Deep) for everything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CastTest {
    Any,
    Int,
    Float,
    Str,
    Bool,
    Nil,
    /// The bare name `table`, which is a shallow test. The parameterised
    /// `table<K, V>` form is elementwise and is `Deep`.
    Table,
    /// Not resolvable to a tag compare — ask `cast::cast`.
    Deep,
}

impl CastFast {
    /// Resolve a source type once, at chunk-build time.
    pub fn of(ty: &saule_ast::Type) -> CastFast {
        use saule_ast::Type;
        match ty {
            Type::Nullable(inner) => {
                let inner = CastFast::of(inner);
                // A nested `Deep` cannot be lifted: `cast` has to see the
                // whole `T?` to apply its own nil rule.
                if inner.test == CastTest::Deep {
                    CastFast {
                        test: CastTest::Deep,
                        nullable: false,
                    }
                } else {
                    CastFast {
                        test: inner.test,
                        nullable: true,
                    }
                }
            }
            Type::Named(name) => {
                let test = match name.as_str() {
                    "any" => CastTest::Any,
                    "integer" => CastTest::Int,
                    "float" => CastTest::Float,
                    "string" => CastTest::Str,
                    "boolean" => CastTest::Bool,
                    "nil" => CastTest::Nil,
                    "table" => CastTest::Table,
                    // A class or enum name: the chain walk stays in `cast`.
                    _ => CastTest::Deep,
                };
                CastFast {
                    test,
                    nullable: false,
                }
            }
            _ => CastFast {
                test: CastTest::Deep,
                nullable: false,
            },
        }
    }

    /// Answer the test, or `None` when only `cast::cast` can.
    #[inline(always)]
    pub fn eval(self, v: &saule_runtime::Value) -> Option<bool> {
        use saule_runtime::Value;
        if self.test == CastTest::Deep {
            return None;
        }
        if self.nullable && matches!(v, Value::Nil) {
            return Some(true);
        }
        Some(match self.test {
            CastTest::Any => true,
            CastTest::Int => matches!(v, Value::Int(_)),
            CastTest::Float => matches!(v, Value::Float(_)),
            CastTest::Str => matches!(v, Value::Str(_)),
            CastTest::Bool => matches!(v, Value::Bool(_)),
            CastTest::Nil => matches!(v, Value::Nil),
            CastTest::Table => matches!(v, Value::Table(_)),
            CastTest::Deep => unreachable!("returned above"),
        })
    }
}
