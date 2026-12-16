//! The dispatch loop (`VM_DESIGN.md` §5.3, §6).
//!
//! ## What is implemented
//!
//! Phase 1 + the Phase 2 core: moves and constants, typed integer and float
//! arithmetic, bitwise ops, fused comparison/branch, numeric `for`, tables,
//! closures and upvalues, calls (bytecode, native, statically-resolved), and
//! returns.
//!
//! Everything else — classes, enums and `match`, `try`/`catch`, `for … in`,
//! the dynamic `ARITHX` fallback — decodes and disassembles today but returns
//! `RuntimeError::Unsupported` if executed. That is deliberate: the opcode
//! table is the chunk ABI (see `op.rs`) and freezing it now means Phase 3
//! adds bodies to a `match`, not operands to an encoding.
//!
//! ## Two departures from the design sketch, both on purpose
//!
//! **No `get_unchecked`.** §5.3 licenses it on the strength of the Pass 4
//! verifier, which does not exist yet. Until it does, this loop indexes
//! safely. Turning that back on is a Phase 5 line item with a benchmark
//! attached, not something to inherit by default.
//!
//! **Typed opcodes still tag-check their operands.** `ADDI` matches
//! `Value::Int` rather than assuming it. The typechecker proving the types
//! is what makes the check *predictable* (always taken, perfectly
//! predicted), not what makes it removable — removing it would make a
//! miscompiled chunk read a pointer as an integer.

//!
//! ## What lives where
//!
//! | file | holds |
//! |---|---|
//! | `mod.rs` | [`Vm`], [`VmShared`], and the ways in: `run`, `call`, `invoke` |
//! | [`dispatch`] | the interpreter loop — one function, deliberately whole |
//! | [`call`] | frames: pushing, popping, tail calls, natives, vtable lookup |
//! | [`unwind`] | throwing: finding a handler, and the type tests it applies |
//! | [`build`] | turning a chunk's class and enum protos into runtime objects |
//! | [`upval`] | capturing and closing upvalues |
//! | [`frame`] | the [`Frame`] record itself |
//! | [`ops`] | reading operands out of registers, and the small numeric helpers |
//!
//! **The dispatch loop is not to be broken up.** Its arms borrow loop-local
//! state — `pc`, `base`, the decoded `code` slice, the profiling pair
//! tracker — and it is monomorphised twice over `PROFILE`. The second copy
//! alone measured 2-3% on the call-heavy benchmarks through code layout
//! (see this crate's `Cargo.toml`), which is how sensitive this function is
//! to its own shape. Lifting an arm into a method changes inlining and
//! register pressure; if one has to move, measure it.

pub mod build;
pub mod call;
pub mod coroutine;
pub mod dispatch;
pub mod frame;
pub mod ops;
pub(crate) mod plain;
pub mod trace;
pub mod unwind;
pub mod upval;

use std::cell::{RefCell, UnsafeCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use saule_runtime::value::VmFunctionRef;
use saule_runtime::{RuntimeError, Value};

use crate::chunk::{Chunk, ClassProto, EnumProto};

pub(crate) use call::Site;
pub use frame::{ALL_RESULTS, Closure, Frame};
pub use upval::Upvalue;

use build::{build_classes, build_enums, build_variant_names};
use ops::max_frames_from_env;

/// Frame-depth limit, equal to the runtime's re-entrant call limit
/// ([`saule_runtime::call::MAX_CALL_DEPTH`]), which is the depth at which
/// Saule programs have always reported a stack overflow.
///
/// §6.4 argues this can be two orders of magnitude higher, and the argument
/// is sound: a call within one `Vm` is a `Vec` push, not a native stack
/// frame, so the limit is pure policy. It was held at the old value while a
/// second engine with a native-stack limit had to agree with this one. That
/// constraint is gone, so raising it is now a plain language change — and an
/// observable one, since a program recursing past 10 000 frames stops
/// failing — to be made deliberately rather than as a side effect.
pub const DEFAULT_MAX_FRAMES: usize = saule_runtime::call::MAX_CALL_DEPTH as usize;

/// Registers kept allocated **above** the active frame at all times.
///
/// This is what licenses the dispatch loop to read and write registers
/// without a bounds check (§5.3). Operands are 8-bit, and the widest thing
/// any opcode addresses is `base + A + B` with both bytes at their maximum,
/// so a frame whose registers end at `base + max_regs` with 512 live slots
/// above it cannot be indexed out of the register file by *any* instruction,
/// well-formed or not. The verifier proves `A < max_regs` on top of that;
/// this proves the arithmetic cannot leave the `Vec` even when it doesn't.
///
/// The cost is 512 `Value`s — 8KB — once, at the deepest frame the program
/// reaches, because `ensure_stack` only ever grows. What it buys is two or
/// three bounds checks per instruction executed, for the life of the run.
pub(crate) const REG_HEADROOM: usize = 512;

/// A statically-resolved callee: its cached closure, and the proto and
/// chunk a frame over it needs.
pub(crate) struct StaticTarget {
    pub closure: Rc<VmFunctionRef>,
    pub proto: Rc<crate::chunk::Proto>,
    pub chunk: Rc<crate::chunk::Chunk>,
}

/// The append-only program tables shared across frames and re-entrant VMs.
///
/// Held inside an [`UnsafeCell`] on [`VmShared`] so hot dispatch reads pay
/// zero borrow-checking overhead, while incremental REPL turns can safely
/// append newly compiled chunks, classes, and enums at top-level turn
/// boundaries when no frames are active and `Rc::strong_count(&shared) == 1`.
pub(crate) struct VmTables {
    /// Every module of the program, in post-order. Index 0 exists for a
    /// single-module compile too, so nothing has to special-case it.
    pub chunks: Vec<Rc<Chunk>>,
    /// The latest program-wide class descriptor table (replaces indexing
    /// `chunks[0].classes` so newly appended REPL classes are visible too).
    pub class_protos: Rc<Vec<ClassProto>>,
    /// Lazily-built closures for protos that capture nothing, so `CALLK`
    /// does not allocate one per call. Indexed `[module][proto]`, because a
    /// proto index only means something within its own chunk.
    /// `OnceCell` rather than `RefCell<Option<..>>`: the slot is written at
    /// most once, so the borrow flag a `RefCell` maintains was pure cost on
    /// a path every statically-resolved call takes.
    ///
    /// Each cell carries the proto and chunk too, so a static call reaches
    /// all three from one cell rather than chasing `chunks[m]`, then its
    /// proto table, then this cache.
    pub closure_cache: Vec<Vec<std::cell::OnceCell<StaticTarget>>>,
    /// One runtime class per `ClassProto`, built once at start-up (and
    /// extended incrementally in the REPL).
    pub classes: Vec<Rc<saule_runtime::value::ClassObject>>,
    /// Class identity -> index, so `CALLM` can find a receiver's vtable.
    ///
    /// A hash probe per dynamic dispatch, which is what §8.5's inline cache
    /// exists to remove. Correct first; the cache is a Phase 5 line item
    /// with a benchmark attached. Until then the probe at least uses the
    /// same `FxHashMap` the interpreter's other hot maps do — the key is an
    /// `Rc::as_ptr`, so SipHash's resistance bought nothing and cost ~4% of
    /// the `oop` benchmark.
    pub class_of: saule_runtime::fxhash::FxHashMap<usize, u32>,
    /// Static fields, flat per class — the `GETSTAT`/`SETSTAT` form. Kept
    /// beside the class rather than inside it because a static is a slot,
    /// not a named entry, once the compiler has resolved it. Each vector is
    /// shared with its class object's `slot_statics`, which is how a read by
    /// name reaches the same cell.
    pub statics: Vec<Rc<RefCell<Vec<Value>>>>,
    /// One runtime enum per `EnumProto`, built once at start-up (and
    /// extended incrementally in the REPL).
    pub enums: Vec<Rc<saule_runtime::value::EnumObject>>,
    /// `enums`' names, prebuilt for `NEWVARIANT` — see
    /// [`build::build_variant_names`].
    pub variant_names: Vec<build::VariantNames>,
}

/// Everything about a running program that is **not** per-invocation: the
/// code, the module slots, the statics, the classes and the enums (§5.1).
///
/// Split out from [`Vm`] so a callback can re-enter. A native that invokes
/// its argument — `Table.sort`'s comparator, an `OpAdd` overload, a
/// `toString` — is reached from inside the dispatch loop, which holds
/// `&mut self` across the `CALLNAT`. That borrow is what made a bytecode
/// closure uncallable from the tree-walker. Behind an `Rc`, a second `Vm`
/// can run over the same state with a register file of its own, and the
/// borrow never has to be handed out.
pub struct VmShared {
    tables: UnsafeCell<VmTables>,
    /// Flat module slots — top-level bindings, no hashing. Behind a
    /// `RefCell` because a re-entrant call can both read and write them.
    modules: RefCell<Vec<Value>>,
    max_frames: usize,
    /// Set from outside — a signal handler, another thread — to stop the
    /// program at its next jump back or call ([`RuntimeError::Interrupted`]).
    /// Shared by every `Vm` over this program, a callback's and a resumed
    /// coroutine's included. Nothing clears it but its owner, so a native
    /// that turns a callback's failure into one of its own cannot swallow
    /// the stop: the next check raises it again.
    pub(crate) interrupt: Arc<AtomicBool>,
    /// Register files parked for reuse by the next re-entrant call.
    ///
    /// A callback needs a `Vm` of its own, and building one means two heap
    /// allocations — a 256-register stack and a frame list. On a sort
    /// comparator that is per *comparison*, which measured as `sort.sau`
    /// running slower under this engine than under the tree-walker even
    /// though the comparator body itself is faster.
    ///
    /// Nesting is a stack discipline, so a free list is all this needs: a
    /// `Vm` in use is simply not in the pool. Only a cleanly-returned `Vm`
    /// goes back — one unwound by an error still has frames and possibly
    /// open upvalues, and sorting that out is not worth an allocation.
    /// Boxed, so parking and unparking one moves a pointer. A `Vm` is five
    /// vectors and an `Rc` — north of a hundred bytes — and `Table.sort`
    /// takes and gives one *per comparison*, so an unboxed pool memcpy'd the
    /// whole struct twice for every element comparison in the sort.
    // `clippy::vec_box` reads `Vec<Box<Vm>>` as a redundant indirection. It is
    // the opposite: the box is what makes park/unpark a pointer move instead
    // of a struct memcpy, twice per comparison in `Table.sort` — see above.
    #[allow(clippy::vec_box)]
    reentry_pool: RefCell<Vec<Box<Vm>>>,
}

impl std::fmt::Debug for VmShared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The chunk alone is enormous and a `Closure`'s `Debug` prints this
        // field; name it rather than dump it.
        let t = self.tables();
        f.debug_struct("VmShared")
            .field("modules", &t.chunks.len())
            .field("classes", &t.classes.len())
            .finish_non_exhaustive()
    }
}

/// The register machine: one invocation's stack and frames over an
/// [`Rc<VmShared>`](VmShared).
pub struct Vm {
    shared: Rc<VmShared>,
    /// One contiguous register file. Grown, never shrunk.
    stack: Vec<Value>,
    frames: Vec<Frame>,
    /// Open upvalues, sorted ascending by the stack index they point at, so
    /// `CLOSEUP` can pop from the back.
    open_upvals: Vec<Rc<RefCell<Upvalue>>>,
    /// The highest register any frame has claimed since this VM was last
    /// reset.
    ///
    /// Only the re-entry pool reads it, and only to answer "how much of the
    /// register file did that callback actually touch?" — everything above
    /// is [`REG_HEADROOM`] padding that has never been written, and
    /// nil-ing 8KB of it per sort comparison would cost more than the
    /// bounds checks the padding removes.
    high_water: usize,
    /// While control is out of this register file, the register each open
    /// upvalue was parked from — parallel to `open_upvals`, empty otherwise.
    /// See [`Vm::foreign`].
    parked: Vec<u32>,
    /// The coroutine this register file belongs to, by address, or 0 for
    /// every other `Vm`. A `yield` is honoured only by the register file of
    /// the coroutine it names — see [`Vm::yields_here`].
    coroutine: usize,
    /// While suspended: the register the pending `yield` call's results go
    /// to, and how many it wants. The values the next `resume` passes in
    /// become those results.
    yield_slot: (usize, u8),
    /// Where the outermost frame's return values land.
    ///
    /// Owned by the `Vm` rather than allocated per return, because a
    /// re-entrant call — a sort comparator, an operator overload — *is* an
    /// outermost return, once per invocation. Handing back a fresh `Vec`
    /// each time was a malloc and a free per comparison on `sort`.
    results: Vec<Value>,
    /// Set for a call whose result is to stay in its register
    /// ([`Vm::invoke_kept`]), and where it then is: see
    /// [`Vm::pop_frame`](Self::pop_frame).
    keep_result: bool,
    kept_at: u32,
    /// The error of a method call that found no callee, between
    /// [`Vm::callee_packed`] leaving it and the `CALLM` arm taking it.
    fault: Option<Box<saule_runtime::RuntimeError>>,
    /// The depth from which this file's frames belong to a run that failed
    /// and was not caught: kept for the trace, and not running. Set as that
    /// run leaves, read once by whatever looks for a handler next
    /// ([`Vm::catch_fault`]), and cleared when a run starts.
    pub(crate) dead_from: Option<usize>,
}

impl Vm {
    pub fn new(chunk: Rc<Chunk>) -> Vm {
        Vm::for_chunks(vec![chunk])
    }

    /// A VM over a whole program's modules, in post-order.
    ///
    /// One `VmShared` for the program rather than one per module, because
    /// the classes, the statics and the module slots are all program-wide:
    /// building them per module would give each module its *own*
    /// `Rc<ClassObject>` for the same class, and `class_of` — which maps
    /// class identity to a vtable — would then answer differently depending
    /// on which module asked.
    ///
    /// Every chunk shares the same class/enum tables, so reading them
    /// through `chunks[0]` is not a choice of module; it is the one table.
    pub fn for_chunks(chunks: Vec<Rc<Chunk>>) -> Vm {
        Vm::stopped_by(chunks, Arc::new(AtomicBool::new(false)))
    }

    /// [`for_chunks`](Self::for_chunks), stopped by `interrupt` rather than
    /// a flag of its own (see [`interrupt_flag`](Self::interrupt_flag)): for
    /// an owner whose handler outlives the program, as the REPL's outlives
    /// `:reset`.
    pub fn stopped_by(chunks: Vec<Rc<Chunk>>, interrupt: Arc<AtomicBool>) -> Vm {
        // One flat slot vector for the program: each module's slots were
        // rebased onto it at compile time, which is what lets an import be a
        // plain `GETMOD` + `SETMOD` with no cross-module opcode.
        let module_slots = chunks
            .iter()
            .map(|c| c.module_slot_base + c.module_slots)
            .max()
            .unwrap_or(0);
        let cache: Vec<Vec<std::cell::OnceCell<StaticTarget>>> = chunks
            .iter()
            .map(|c| {
                (0..c.protos.len())
                    .map(|_| std::cell::OnceCell::new())
                    .collect()
            })
            .collect();
        let class_protos = Rc::clone(&chunks[0].classes);
        let enum_protos = Rc::clone(&chunks[0].enums);
        // `new_cyclic` because the classes built here carry method closures,
        // and a closure needs a `Weak<VmShared>` to be able to run itself —
        // which does not exist until the `Rc` does.
        let shared = Rc::new_cyclic(|weak: &std::rc::Weak<VmShared>| {
            let (classes, class_of, statics) = build_classes(&chunks, &class_protos, weak);
            // Data classes arriving from another process are rebuilt as these.
            #[cfg(any(unix, windows))]
            saule_runtime::ipc::lang::register_classes(&classes);
            let enums = build_enums(&chunks, &enum_protos, weak);
            let variant_names = build_variant_names(&enum_protos);
            // A class or enum named as a value reads its module slot, which
            // no instruction writes — see `Chunk::type_slots`.
            let mut modules = vec![Value::Nil; module_slots];
            for (slot, ty) in chunks.iter().flat_map(|c| c.type_slots.iter()) {
                let v = match *ty {
                    crate::chunk::TypeSlot::Class(i) => {
                        classes.get(i as usize).cloned().map(Value::Class)
                    }
                    crate::chunk::TypeSlot::Enum(i) => {
                        enums.get(i as usize).cloned().map(Value::Enum)
                    }
                };
                if let (Some(v), Some(dst)) = (v, modules.get_mut(*slot as usize)) {
                    *dst = v;
                }
            }
            VmShared {
                tables: UnsafeCell::new(VmTables {
                    chunks,
                    class_protos,
                    closure_cache: cache,
                    classes,
                    class_of,
                    statics,
                    enums,
                    variant_names,
                }),
                modules: RefCell::new(modules),
                max_frames: max_frames_from_env(),
                interrupt,
                reentry_pool: RefCell::new(Vec::new()),
            }
        });
        Vm::from_shared(shared)
    }

    /// A fresh register file over already-built engine state — the
    /// re-entrant entry point.
    pub fn from_shared(shared: Rc<VmShared>) -> Vm {
        Vm {
            shared,
            stack: Vec::with_capacity(256),
            frames: Vec::with_capacity(32),
            open_upvals: Vec::new(),
            high_water: 0,
            parked: Vec::new(),
            coroutine: 0,
            yield_slot: (0, 0),
            results: Vec::new(),
            keep_result: false,
            kept_at: 0,
            fault: None,
            dead_from: None,
        }
    }

    /// The flag that stops this program: set it, from any thread or a
    /// signal handler, and the run in progress fails with
    /// [`RuntimeError::Interrupted`] at its next jump back or call. It stays
    /// set — and every run fails — until whoever set it clears it.
    pub fn interrupt_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.shared.interrupt)
    }

    /// Whether the program has been asked to stop.
    #[inline(always)]
    pub(crate) fn interrupted(&self) -> bool {
        self.shared.interrupt.load(Ordering::Relaxed)
    }

    /// The error a stopped program fails with, at `span`.
    #[cold]
    #[inline(never)]
    pub(crate) fn interruption(span: std::ops::Range<usize>) -> RuntimeError {
        RuntimeError::Interrupted { span }
    }

    /// Append newly compiled chunks and any newly defined classes/enums to a
    /// running VM, for incremental REPL execution.
    ///
    /// Returns the module index of the last appended chunk, or why the
    /// tables cannot be changed now. The checks are what makes the mutation
    /// below sound, so they are made every time and refused rather than
    /// asserted: a session that cannot run its next turn can still be used
    /// for what it already has.
    pub(crate) fn append_chunks(
        &mut self,
        new_chunks: Vec<Rc<Chunk>>,
        class_protos: Rc<Vec<ClassProto>>,
        enum_protos: Rc<Vec<EnumProto>>,
        total_module_slots: usize,
    ) -> Result<usize, String> {
        // Clear parked re-entrant VMs so no other strong `Rc<VmShared>` exists
        // while we obtain exclusive mutable access to `VmTables`.
        self.shared.reentry_pool.borrow_mut().clear();
        if !self.frames.is_empty() {
            return Err("cannot load new code while a call is in progress".into());
        }
        if Rc::strong_count(&self.shared) != 1 {
            return Err("cannot load new code while the program's state is shared".into());
        }

        let weak = Rc::downgrade(&self.shared);

        // SAFETY: `frames` is empty, `reentry_pool` is cleared, `VmShared` is
        // `!Send + !Sync`, and `Rc::strong_count(&self.shared) == 1`, so no
        // other reference to `VmTables` exists anywhere.
        let tables = unsafe { &mut *self.shared.tables.get() };

        let first_new_chunk = tables.chunks.len();
        for c in new_chunks {
            let cells = (0..c.protos.len())
                .map(|_| std::cell::OnceCell::new())
                .collect();
            tables.closure_cache.push(cells);
            tables.chunks.push(c);
        }

        tables.class_protos = class_protos;
        let old_classes = tables.classes.len();
        build::build_classes_from(
            &tables.chunks,
            &tables.class_protos,
            &weak,
            old_classes,
            &mut tables.classes,
            &mut tables.class_of,
            &mut tables.statics,
        );
        #[cfg(any(unix, windows))]
        if tables.classes.len() > old_classes {
            saule_runtime::ipc::lang::register_classes(&tables.classes[old_classes..]);
        }

        let old_enums = tables.enums.len();
        build::build_enums_from(
            &tables.chunks,
            &enum_protos,
            &weak,
            old_enums,
            &mut tables.enums,
        );
        build::build_variant_names_from(&enum_protos, old_enums, &mut tables.variant_names);

        let mut modules = self.shared.modules.borrow_mut();
        if modules.len() < total_module_slots {
            modules.resize(total_module_slots, Value::Nil);
        }
        for c in &tables.chunks[first_new_chunk..] {
            for (slot, ty) in &c.type_slots {
                let v = match *ty {
                    crate::chunk::TypeSlot::Class(i) => {
                        tables.classes.get(i as usize).cloned().map(Value::Class)
                    }
                    crate::chunk::TypeSlot::Enum(i) => {
                        tables.enums.get(i as usize).cloned().map(Value::Enum)
                    }
                };
                if let (Some(v), Some(dst)) = (v, modules.get_mut(*slot as usize)) {
                    *dst = v;
                }
            }
        }

        Ok(tables.chunks.len() - 1)
    }

    /// Pop the last appended chunk when it had no nested protos/closures and
    /// declared no classes or enums, so expression-only REPL turns do not grow
    /// the chunk table. Nothing can refer to such a chunk once it has run: it
    /// made no closure, class or enum that would.
    ///
    /// Keeping the chunk is always safe, so when the checks that make the
    /// pop sound do not hold, it is kept.
    pub(crate) fn pop_ephemeral_chunk(&mut self, expected_idx: usize) {
        self.shared.reentry_pool.borrow_mut().clear();
        if !self.frames.is_empty() || Rc::strong_count(&self.shared) != 1 {
            return;
        }
        // SAFETY: same exclusive-owner invariant as `append_chunks`.
        let tables = unsafe { &mut *self.shared.tables.get() };
        if tables.chunks.len() == expected_idx + 1 {
            tables.chunks.pop();
            tables.closure_cache.pop();
        }
    }

    /// Number of loaded chunks (used as the next `module_index` in the REPL).
    pub(crate) fn chunk_count(&self) -> usize {
        self.shared.tables().chunks.len()
    }

    /// Read a value from a global module slot (for REPL inspection).
    pub(crate) fn read_module_slot(&self, slot: u16) -> Option<Value> {
        self.shared.modules.borrow().get(slot as usize).cloned()
    }
}

impl VmShared {
    /// Read-only access to the program tables during execution.
    #[inline(always)]
    pub(crate) fn tables(&self) -> &VmTables {
        // SAFETY: `VmTables` is only mutated in `Vm::append_chunks` /
        // `Vm::pop_ephemeral_chunk` when no execution is active and
        // `Rc::strong_count == 1`. Every other access is shared read-only.
        unsafe { &*self.tables.get() }
    }

    /// The shared state of no program: no modules, no classes, nothing to
    /// run. What a suspended coroutine's register file holds in place of
    /// its program's (see `coroutine`'s "Ownership").
    pub(crate) fn nobody() -> VmShared {
        VmShared {
            tables: UnsafeCell::new(VmTables {
                chunks: Vec::new(),
                class_protos: Rc::new(Vec::new()),
                closure_cache: Vec::new(),
                classes: Vec::new(),
                class_of: Default::default(),
                statics: Vec::new(),
                enums: Vec::new(),
                variant_names: Vec::new(),
            }),
            modules: RefCell::new(Vec::new()),
            max_frames: 0,
            interrupt: Arc::new(AtomicBool::new(false)),
            reentry_pool: RefCell::new(Vec::new()),
        }
    }

    /// A `Vm` for a re-entrant call — recycled if one is parked.
    fn take_vm(self: &Rc<Self>) -> Box<Vm> {
        match self.reentry_pool.borrow_mut().pop() {
            Some(vm) => vm,
            None => Box::new(Vm::from_shared(Rc::clone(self))),
        }
    }

    /// Park a `Vm` whose call returned cleanly.
    ///
    /// The registers are reset to `nil`: a stale one would keep every value
    /// the last callback touched alive for as long as the program runs.
    ///
    /// **Reset in place, and only up to the high-water mark.** `clear`ing
    /// would put the length back to zero, and the next call would then have
    /// to `resize` the whole frame *plus* [`REG_HEADROOM`] — 8KB of `nil`
    /// per sort comparison. The length stays where it is instead, which is
    /// sound because a `Vm` handed back has no frames and the next
    /// invocation starts from register zero.
    fn give_vm(&self, mut vm: Box<Vm>) {
        debug_assert!(vm.frames.is_empty(), "a clean return pops every frame");
        debug_assert!(
            vm.open_upvals.is_empty(),
            "popping the outermost frame closes every upvalue"
        );
        let touched = vm.high_water.min(vm.stack.len());
        for slot in &mut vm.stack[..touched] {
            *slot = Value::Nil;
        }
        vm.high_water = 0;
        vm.results.clear();
        // Bounded so a deeply nested program does not park a register file
        // per level for the rest of the run. One borrow, not two: this runs
        // per re-entrant call.
        let mut pool = self.reentry_pool.borrow_mut();
        if pool.len() < 8 {
            pool.push(vm);
        }
    }
}

impl Vm {
    /// The first register no live frame is described by.
    ///
    /// **Zero whenever there are no frames**, which is every entry point's
    /// situation: popping a frame closes its upvalues and its registers die
    /// with it, so an empty frame list means the whole file is free. Taking
    /// `stack.len()` instead — as this used to — climbed by a frame's worth
    /// on every re-entrant call, which with a recycled `Vm` meant a sort
    /// comparator started higher on every comparison.
    fn free_base(&self) -> u32 {
        if self.frames.is_empty() {
            0
        } else {
            self.stack.len() as u32
        }
    }

    /// Execute the entry module's `main` proto.
    pub fn run(&mut self) -> Result<Vec<Value>, RuntimeError> {
        let last = self.shared.tables().chunks.len() - 1;
        self.run_module(last)
    }

    /// Execute one module's top level.
    ///
    /// A program runs these in post-order — every module after the ones it
    /// imports — which is both what compilation requires and what the
    /// tree-walker does, since it runs an imported module's top level on
    /// first import. A module that prints at the top level makes that
    /// ordering observable, so the two engines have to agree about it.
    pub fn run_module(&mut self, module: usize) -> Result<Vec<Value>, RuntimeError> {
        let chunk = Rc::clone(&self.shared.tables().chunks[module]);
        let main_idx = chunk.main;
        let handle = Rc::clone(self.closure_for(&chunk, main_idx));
        let base = self.free_base();
        self.push_frame(handle, base, 0, base, ALL_RESULTS, &Site::Known(0..0))?;
        self.execute_collecting()
    }

    /// Call an already-built closure value with `args`. The entry point an
    /// embedder uses to invoke a Saule function it got hold of.
    pub fn call(&mut self, callee: Value, args: &[Value]) -> Result<Vec<Value>, RuntimeError> {
        let Value::VmFunction(handle) = callee else {
            return Err(RuntimeError::not_callable(callee.type_name(), 0..0));
        };
        self.invoke(&handle, args, 0..0)
    }

    /// Run `handle` over `args` on this VM's own register file.
    ///
    /// The body of both [`Vm::call`] and the re-entrant
    /// [`VmFunction::call`](saule_runtime::value::VmFunction::call).
    ///
    /// **Guarded by the tree-walker's depth counter, not `max_frames`.**
    /// Each re-entrant call is a fresh `Vm` with `frames` of its own, so
    /// `max_frames` — which counts frames within *one* `Vm` — cannot see the
    /// nesting. What nesting actually consumes is the native stack, one Rust
    /// frame per level, which is exactly what `DepthGuard` bounds and what
    /// the tree-walker already counts. Sharing the counter also means a
    /// program bouncing between engines is bounded once rather than twice.
    pub(crate) fn invoke(
        &mut self,
        handle: &Rc<VmFunctionRef>,
        args: &[Value],
        span: std::ops::Range<usize>,
    ) -> Result<Vec<Value>, RuntimeError> {
        let _depth = saule_runtime::enter_call_depth(&span)?;
        self.enter_invocation(handle, args, span)?;
        self.execute_collecting()
    }

    /// Lay `args` out above whatever is on the stack and push `handle`'s
    /// frame. Shared by [`invoke`](Self::invoke) and
    /// [`invoke_first`](Self::invoke_first).
    fn enter_invocation(
        &mut self,
        handle: &Rc<VmFunctionRef>,
        args: &[Value],
        span: std::ops::Range<usize>,
    ) -> Result<(), RuntimeError> {
        let base = self.free_base();
        self.ensure_stack(base as usize + args.len());
        for (i, a) in args.iter().enumerate() {
            self.stack[base as usize + i] = a.clone();
        }
        self.push_frame(
            Rc::clone(handle),
            base,
            args.len(),
            base,
            ALL_RESULTS,
            &Site::Known(span),
        )
    }

    /// [`invoke_first`](Self::invoke_first) for a caller that already holds
    /// the callee's proto and chunk and its own depth guard — which a
    /// [`CallSession`](saule_runtime::value::CallSession) does, because
    /// neither changes between the calls it makes.
    ///
    /// The downcast that recovers a proto from a handle, and the stack probe
    /// and thread-local write a depth guard costs, are per *session* here
    /// rather than per call.
    ///
    /// The frame holds `handle` without counting it, so the caller must keep
    /// it alive until this register file's frames are gone — returned, or
    /// cleared by `abandon` after an error. Not `unsafe`, because its one
    /// caller is `CallSession::call_first`, which owns the handle for the
    /// session's whole life and abandons the file on the first error. The calls in a session are sequential — one
    /// returns before the next starts — so one guard bounds the nesting
    /// exactly as a guard each would.
    pub(crate) fn invoke_first_resolved(
        &mut self,
        handle: &Rc<VmFunctionRef>,
        proto: &Rc<crate::chunk::Proto>,
        chunk: &Rc<crate::chunk::Chunk>,
        args: &[Value],
        span: std::ops::Range<usize>,
    ) -> Result<Value, RuntimeError> {
        let base = self.free_base();
        self.ensure_stack(base as usize + args.len());
        for (i, a) in args.iter().enumerate() {
            self.stack[base as usize + i] = a.clone();
        }
        // SAFETY: as everywhere a frame is built — the chunk owns the proto
        // and the engine owns the chunk, both for longer than the frame.
        // See `Frame::proto`.
        let (p, c) = unsafe { (frame::hold(proto), frame::hold(chunk)) };
        // SAFETY: the session this is called from owns `handle` for longer
        // than the call — see `Frame::owns_func`.
        let f = unsafe { frame::hold(handle) };
        self.push_frame_resolved(
            f,
            false,
            p,
            c,
            base,
            args.len(),
            base,
            ALL_RESULTS,
            &Site::Known(span),
        )?;
        self.execute().map_err(|e| self.attribute(e))?;
        let first = if self.results.is_empty() {
            Value::Nil
        } else {
            self.results.swap_remove(0)
        };
        self.results.clear();
        Ok(first)
    }

    /// [`invoke_first_resolved`](Self::invoke_first_resolved), leaving the
    /// first result in the register the function returned it from:
    /// [`kept`](Self::kept) lends it, until the next call on this file.
    ///
    /// The arguments are copied in by their parts and the result is not
    /// copied at all, so nothing on the way reads sixteen bytes that were
    /// written as two stores a moment before (`Value::clone_parts`).
    pub(crate) fn invoke_kept(
        &mut self,
        handle: &Rc<VmFunctionRef>,
        proto: &Rc<crate::chunk::Proto>,
        chunk: &Rc<crate::chunk::Chunk>,
        args: &[Value],
        span: std::ops::Range<usize>,
    ) -> Result<(), RuntimeError> {
        let base = self.free_base();
        self.ensure_stack(base as usize + args.len());
        for (i, a) in args.iter().enumerate() {
            self.reg_mut(base as usize + i).store_parts(a);
        }
        // SAFETY: as in `invoke_first_resolved`, for all three.
        let (p, c, f) = unsafe { (frame::hold(proto), frame::hold(chunk), frame::hold(handle)) };
        // `push_frame_raw`, as the call instructions take it: the `Result`
        // of `push_frame_resolved` is 64 bytes written and tested for each
        // call, to carry an error that is made here when there is one.
        if self.push_frame_raw(f, false, p, c, base, args.len(), base, ALL_RESULTS) {
            return Err(self.stack_overflow(&Site::Known(span)));
        }
        self.keep_result = true;
        let ran = self.execute();
        self.keep_result = false;
        ran.map_err(|e| self.attribute(e))
    }

    /// The first result of the last [`invoke_kept`](Self::invoke_kept).
    #[inline(always)]
    pub(crate) fn kept(&self) -> &Value {
        self.reg(self.kept_at as usize)
    }

    /// [`invoke`](Self::invoke) for a caller that wants a single value, with
    /// no `Vec` in the middle.
    ///
    /// The callback shape: `Table.sort`'s comparator, an operator overload,
    /// a `toString`. The results stay in this VM's own buffer, which the
    /// re-entry pool then hands to the next call.
    pub(crate) fn invoke_first(
        &mut self,
        handle: &Rc<VmFunctionRef>,
        args: &[Value],
        span: std::ops::Range<usize>,
    ) -> Result<Value, RuntimeError> {
        let _depth = saule_runtime::enter_call_depth(&span)?;
        self.enter_invocation(handle, args, span)?;
        self.execute().map_err(|e| self.attribute(e))?;
        let first = if self.results.is_empty() {
            Value::Nil
        } else {
            self.results.swap_remove(0)
        };
        self.results.clear();
        Ok(first)
    }

    /// Call a top-level function of `module` by name, with no arguments.
    ///
    /// `None` when the module declares no such function. A top-level function
    /// captures nothing, since what it can see lives in module slots, so a
    /// closure with no upvalues is all it needs.
    pub fn call_top_level(
        &mut self,
        module: usize,
        name: &str,
    ) -> Option<Result<Vec<Value>, RuntimeError>> {
        let chunk = Rc::clone(&self.shared.tables().chunks[module]);
        let idx = chunk
            .proto(chunk.main)
            .protos
            .iter()
            .copied()
            .find(|i| chunk.proto(*i).name.as_deref() == Some(name))?;
        let handle = Rc::clone(self.closure_for(&chunk, idx));
        Some(self.invoke(&handle, &[], 0..0))
    }

    /// Call a function value with no arguments, after `run` has executed
    /// the module bodies: a test, or one of its `before` or `after` blocks.
    pub fn call_value(&mut self, callee: &Value) -> Result<(), RuntimeError> {
        match callee {
            Value::VmFunction(handle) => self.invoke(handle, &[], 0..0).map(|_| ()),
            other => saule_runtime::call::call_value(other, &[], 0..0).map(|_| ()),
        }
    }

    /// Invoke a static method by name, after `run` has executed the module
    /// body.
    ///
    /// This is the project entry point — `class Main` with a
    /// `static fn main()`. The tree-walker's equivalent is
    /// `saule_runtime::call_class_static_method`, and the CLI needs the
    /// same thing from this engine: running the module body only *declares*
    /// the class, it does not start the program.
    ///
    /// `None` when no such class or method exists, so a caller can tell
    /// "absent" from "failed".
    pub fn call_static(
        &mut self,
        class: &str,
        method: &str,
    ) -> Option<Result<Vec<Value>, RuntimeError>> {
        // The class table is program-wide, so the entry point is found by
        // name wherever it was declared — and loaded from *that* module's
        // chunk, since a proto index only means something within one.
        let table = Rc::clone(&self.shared.tables().class_protos);
        let (module, proto_idx) = table.iter().find_map(|c| {
            // `s.class`, not `c`: `smindex` is flattened, so an entry may
            // name a parent — and `static_methods` is one vector per class.
            (c.name.as_ref() == class)
                .then(|| c.smindex.get(method))
                .flatten()
                .and_then(|s| {
                    let owner = &table[s.class as usize];
                    Some((owner.module, *owner.static_methods.get(s.slot as usize)?))
                })
        })?;
        if proto_idx == u32::MAX {
            return None;
        }
        let chunk = Rc::clone(&self.shared.tables().chunks[module]);
        let handle = Rc::clone(self.closure_for(&chunk, proto_idx));
        let base = self.free_base();
        if let Err(e) = self.push_frame(handle, base, 0, base, ALL_RESULTS, &Site::Known(0..0)) {
            return Some(Err(e));
        }
        Some(self.execute_collecting())
    }
}
