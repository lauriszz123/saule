//! The interpreter loop.
//!
//! **Do not turn `proto` and `chunk` into borrows.** Reading them as
//! `&*Rc::as_ptr(..)` measured **44% slower on `loop_arith`**, which does not
//! make a single call. A `Proto` holds a `RefCell` of inline caches, so a
//! shared reference to one is not `readonly`, and the loop writes registers
//! through `&mut self` the whole time — as borrows they stop being
//! loop-invariant and every constant-pool and code access reloads. Owning
//! them is what tells LLVM the pointers cannot move. Tried twice, with and
//! without hoisting the code pointer separately.
//!
//! **They are no longer *cloned* either, and that is a different thing.**
//! This paragraph used to open "they are cloned out of the frame on every
//! activation — a call *and* a return — and removing those two refcount
//! pairs looks like free money", and it does not: four refcount pairs per
//! call round trip was real money. What the 44% measured was *borrowing*.
//! `ManuallyDrop<Rc<_>>` built by `ptr::read` is neither — the same pointer
//! in a register and the same type to codegen as the clone, so it keeps
//! whatever the owned form was buying and drops only the traffic. Worth
//! **`fib` −7.8%, `mandel` −5.5%, `closure` −4.8%**. See the `SAFETY` note at
//! the read for why the pointee cannot go away: it is `shared`, not the
//! frame, that keeps every `Proto` and `Chunk` alive for the whole call.
//!
//! The lesson generalises past this function: "owned beats borrowed here"
//! and "the refcount is load-bearing" are two claims, and the measurement
//! only ever supported the first.
//!
//! One function, and it stays one function. The arms borrow state held in
//! loop locals across the whole body — `pc`, `base`, the decoded `code`
//! slice, the constant and proto pools re-derived per frame activation
//! (§5.3) — and the loop is monomorphised twice over `PROFILE` so that a
//! build without profiling pays nothing for it. The Cargo.toml comment
//! records what that costs: the *second copy alone* was worth 2-3% on the
//! call-heavy benchmarks through code layout, without a single profiling
//! instruction executing. A function this sensitive to its own shape is not
//! one to refactor for tidiness — if an arm has to move, measure it.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use saule_runtime::value::{SauleStr, TableObject, VmFunctionRef};
use saule_runtime::{RuntimeError, Value};

use crate::chunk::{Chunk, Proto};
use crate::op::{Instruction, Op};

use super::call::Site;
use super::ops::{
    bad_iter_result, cast_holds, convert_to, field_slot_err, float_in_range, index_array,
    int_in_range, jump, lease_array, missing_element, not_iterable, operand_err, put, shift,
    snapshot_pairs,
};
use super::{ALL_RESULTS, Closure, Upvalue, Vm};

impl Vm {
    /// Build `CONCAT`'s result string into register `dst`.
    ///
    /// Kept out of line, and that is the point rather than a tidiness
    /// preference. `execute_loop` is one enormous function, and every local
    /// a single arm needs — here a `String`, its capacity arithmetic and
    /// the drop and unwind paths that come with it — widens the frame and
    /// the register pressure that *every other opcode* is compiled under.
    /// Measured: moving this body out is worth double-digit percentages on
    /// benchmarks that never concatenate anything at all (`fib`, `mandel`,
    /// `loop_arith`), which is the same layout sensitivity the `profile`
    /// feature's note in `Cargo.toml` records from the other direction.
    ///
    /// The call this adds is paid once per `..`, against building a string —
    /// far too small to see on the benchmarks that do concatenate.
    #[inline(never)]
    fn concat(
        &mut self,
        from: usize,
        to: usize,
        dst: usize,
        span: std::ops::Range<usize>,
    ) -> Result<(), RuntimeError> {
        // Two passes, but only the second one renders. The first asks each
        // operand how much room it wants — a question `display_hint`
        // answers without running any user code, so `CONCAT`'s "rendered
        // exactly once" rule survives having a sizing pass in front of it.
        let mut len = 0usize;
        for i in from..=to {
            len += saule_runtime::ops::display_hint(&self.stack[i]);
        }
        let mut s = String::with_capacity(len);
        // Rendering may run a `toString` overload — see `Vm::foreign`.
        self.foreign(|vm| {
            for i in from..=to {
                saule_runtime::ops::display_into(&vm.stack[i], span.clone(), &mut s)?;
            }
            Ok::<(), RuntimeError>(())
        })?;
        *self.reg_mut(dst) = Value::Str(SauleStr::new(s));
        Ok(())
    }

    /// `CLOSURE`: build a closure over the upvalues it captures.
    ///
    /// Out of line for the reason [`Vm::concat`] is, and for the reason the
    /// `DIVI | MODI | POWI` arm below shares one body: an arm's code costs
    /// the whole loop, not just itself. This one carries a `Vec`, a capture
    /// loop and an allocation, and it runs once per lambda *created* — which
    /// on `closure` is once, against ten million calls of the result.
    #[inline(never)]
    fn make_closure(&mut self, proto: &Proto, chunk: &Rc<Chunk>, bx: u16, base: usize, a: usize) {
        let child_idx = proto.protos[bx as usize];
        let child = Rc::clone(chunk.proto(child_idx));
        let mut upvals = Vec::with_capacity(child.upvals.len());
        for desc in &child.upvals {
            upvals.push(if desc.from_parent_stack {
                self.capture_upvalue((base + desc.index as usize) as u32)
            } else {
                self.upvalue(desc.index as usize)
            });
        }
        // Bound to the engine state, so a closure handed to a native — a
        // sort comparator, an iterator step — can run itself when the
        // native calls it back. The one place the loop needs the chunk as
        // an owner rather than a borrow: the closure outlives this frame.
        let cl = VmFunctionRef::new(Closure::bound(
            child,
            Rc::clone(chunk),
            upvals,
            &self.shared,
        ));
        *self.reg_mut(base + a) = Value::VmFunction(cl);
    }

    /// `VARARG`: gather the surplus arguments into an array-style table.
    ///
    /// Outlined with the rest — a `Vec`, a table and an `Rc` for an opcode
    /// only variadic functions ever reach.
    #[inline(never)]
    fn vararg(&mut self, base: usize, a: usize) {
        let n = self.frames.last().expect("frame").n_args as usize;
        let items: Vec<Value> = (a..n.max(a))
            .map(|i| (*self.reg(base + i)).clone())
            .collect();
        *self.reg_mut(base + a) =
            Value::Table(Rc::new(RefCell::new(TableObject::from_array(items))));
    }

    /// `UNPACK`: the table in `R[A]` laid out as `R[A]..`, with `top` past
    /// the last, for the `B = 0` call after it to take as its arguments.
    #[inline(never)]
    fn unpack(&mut self, base: usize, a: usize, site: &Site<'_>) -> Result<(), RuntimeError> {
        let items: Vec<Value> = match self.reg(base + a) {
            Value::Table(t) => {
                let t = t.borrow();
                (1..=t.array_len() as i64)
                    .map(|i| t.get(&Value::Int(i)))
                    .collect()
            }
            other => {
                return Err(RuntimeError::fault(
                    "`...` can only spread a table",
                    format!("this is {}", other.type_name()),
                    site.span(),
                ));
            }
        };
        self.store_results(base + a, &items, ALL_RESULTS);
        Ok(())
    }

    /// `NEWVAR`: an enum variant carrying a positional payload.
    #[inline(never)]
    fn new_variant(
        &mut self,
        packed: u32,
        n: usize,
        base: usize,
        a: usize,
        site: &Site<'_>,
    ) -> Result<(), RuntimeError> {
        let (e_idx, tag) = ((packed >> 16) as usize, packed & 0xffff);
        // The positional arguments, kept in the variant itself — pattern
        // destructuring reads them by position (`GETPAY`).
        let items: Vec<Value> = (0..n)
            .map(|i| (*self.reg(base + a + 1 + i)).clone())
            .collect();
        let Some(e) = self.shared.tables().enums.get(e_idx) else {
            return Err(RuntimeError::Internal {
                message: format!("internal: no enum {e_idx}"),
                span: site.span(),
            });
        };
        // Prebuilt once per engine — see `build_variant_names`.
        let names = &self.shared.tables().variant_names[e_idx];
        let v = saule_runtime::value::EnumVariantObject::carrying(
            names.enum_name.clone(),
            names.variants[tag as usize].clone(),
            tag,
            items,
            Some(Rc::clone(e)),
        );
        *self.reg_mut(base + a) = Value::EnumVariant(Rc::new(v));
        Ok(())
    }

    /// A native call failed: if the native asked for its failure to be a
    /// `throw` (see `saule_runtime::call::throw_from_native`), unwind to the
    /// `catch` that takes it, as `THROW` does; otherwise it is the error it
    /// was. `Ok` means a handler took it and the loop must re-enter.
    #[cold]
    #[inline(never)]
    fn native_throw(
        &mut self,
        e: RuntimeError,
        pc: usize,
        proto: &Proto,
        here: u32,
    ) -> Result<(), RuntimeError> {
        // A coroutine yielding leaves through here too, and has thrown
        // nothing: no need to go and look.
        if matches!(e, RuntimeError::Yield) {
            return Err(e);
        }
        // A method called by name runs on a register file of its own (a
        // local object behind an `extern interface`, a mock of one), so a
        // `throw` its body did not catch arrives here already reported as
        // uncaught. It is thrown again, here, for a `catch` in this frame
        // or one below to take; if none does, the report is the first one,
        // which points at the `throw` itself.
        if matches!(e, RuntimeError::Thrown { .. })
            && let Some(value) = saule_runtime::error::parked_thrown()
        {
            self.frames.last_mut().expect("frame").pc = pc as u32;
            return match self.unwind(value, proto, here) {
                Ok(()) => {
                    saule_runtime::error::clear_thrown();
                    Ok(())
                }
                Err(_) => Err(e),
            };
        }
        let Some(value) = saule_runtime::call::take_native_throw() else {
            return Err(e);
        };
        // What is thrown is an `Error`, and a native has only text to
        // offer: it arrives as a `RuntimeError` saying that text, the same
        // as any other failure the program did not throw itself.
        let value = if self.is_error(&value) {
            value
        } else {
            let text = match &value {
                Value::Str(s) => s.to_string(),
                other => other.to_display_string(),
            };
            match self.runtime_error(text) {
                Some(error) => error,
                None => return Err(e),
            }
        };
        self.frames.last_mut().expect("frame").pc = pc as u32;
        self.unwind(value, proto, here)
    }

    /// `CALLMX`: a method call on a receiver the compiler could not prove,
    /// handed to the runtime's dynamic method dispatch.
    ///
    /// A coroutine yields through the same opcode: `co.yield(v)` is a method
    /// call on the yielder, and when it is made by the coroutine's own code
    /// it is the one call that must *leave* the dispatch loop
    /// ([`Vm::yield_at`]). `pc` is the instruction after this one, which is
    /// where a resumed coroutine continues.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn call_member_by_name(
        &mut self,
        k: u32,
        ins: Instruction,
        base: usize,
        a: usize,
        chunk: &Chunk,
        site: &Site<'_>,
        pc: usize,
    ) -> Result<(), RuntimeError> {
        // A coroutine's own `yield` leaves the loop from here, keeping
        // every frame. Asked first, and only of a coroutine's register
        // file: a yield is the commonest thing a coroutine does. (Here and
        // not in the `CALLMX` arm, which is in the dispatch loop: a test
        // added there cost `oop` 8%, though it makes no such call.)
        if self.coroutine != 0 && self.yield_at(k, ins, base + a, chunk, pc) {
            return Err(RuntimeError::Yield);
        }
        // Read where it is: the chunk outlives the call, and a copy of the
        // name was a reference taken and given back for every call.
        let Value::Str(name) = &chunk.constants[k as usize] else {
            return Err(RuntimeError::Internal {
                message: "internal: CALLMX name is not a string".into(),
                span: site.span(),
            });
        };
        // `A` holds the receiver and `A+1..` the arguments, matching
        // `CALLM` — so a call site can switch between the two without
        // moving anything.
        // `B = 0` after an `UNPACK`: the arguments run to `top`.
        let n_args = self.arg_count(ins.b(), base + a + 1);
        let n_ret = if ins.c() == 0 {
            ALL_RESULTS
        } else {
            ins.c() - 1
        };
        // (A `yield` that is not this register file's coroutine's gets
        // here, and the runtime path below reports why it cannot yield.)
        let recv = (*self.reg(base + a)).clone();
        let args: Vec<Value> = (0..n_args)
            .map(|i| (*self.reg(base + a + 1 + i)).clone())
            .collect();
        let vs = match self
            .foreign(|_| saule_runtime::call::call_method(&recv, name, &args, site.span()))
        {
            Ok(vs) => vs,
            // A method of a native object that has nothing to answer yet,
            // asking to park: see `Vm::park_or_block`.
            Err(e) => match saule_runtime::park::take_request() {
                Some(wait) => {
                    self.park_or_block(wait, site)?;
                    return self.call_member_by_name(k, ins, base, a, chunk, site, pc);
                }
                None => return Err(e),
            },
        };
        self.store_owned(base + a, vs, n_ret);
        Ok(())
    }

    // ---- the loop ------------------------------------------------------

    /// Run until the frame this was entered on returns.
    ///
    /// The dispatch loop itself is [`Vm::execute_loop`], generic over
    /// whether it counts what it runs (§16). Picking the copy *here*, once
    /// per entry, keeps the profiling branch out of the loop entirely: the
    /// `PROFILE = false` copy monomorphises every counter and every
    /// thread-local read away.
    ///
    /// **Why the `cfg` as well as the const generic.** Compiling away the
    /// profiling code is not enough — the counting copy merely *existing*
    /// costs 2-3% on `loop_arith`, `fib`, `array`, `closure` and `sort`,
    /// measured against the same tree built without it, with the histogram
    /// switched off and not one counter running. That is code layout, not
    /// work, and it is exactly the size of the wins Phase 5 is chasing. So
    /// the second copy is not compiled at all unless the `profile` feature
    /// asks for it, and `--profile-bytecode` refuses on a binary built
    /// without it rather than reporting nothing and letting the user
    /// conclude their program executed no bytecode.
    ///
    /// The alternative measured worse: one loop with a runtime `bool` costs
    /// up to 8.7% (`loop_arith`), a branch per instruction being precisely
    /// the thing a dispatch loop cannot afford.
    /// Results land in [`Vm::results`] rather than in a fresh `Vec`. A
    /// re-entrant call is an outermost return once per invocation, so
    /// allocating one per return was a malloc and a free per sort
    /// comparison; [`execute_collecting`](Self::execute_collecting) is the
    /// owning form, for the callers that want a `Vec` anyway.
    pub(crate) fn execute(&mut self) -> Result<(), RuntimeError> {
        let entry_depth = self.frames.len();
        self.execute_from(entry_depth)
    }

    /// [`execute`](Self::execute), returning once the frame at depth
    /// `entry_depth` (1-based) returns rather than the frame on top now.
    ///
    /// The two are the same thing except for a resumed coroutine. It
    /// re-enters the loop with however many frames it had when it yielded,
    /// but what it is running is still its *body*, at depth 1 — and taking
    /// the current depth instead would end the run the moment the function
    /// it yielded from returned.
    ///
    /// **A failure the program did not throw is offered to its `catch`
    /// clauses here**, outside the loop: an integer divided by zero, a `!`
    /// on `nil`, `error(msg)`, a built-in function refusing an argument.
    /// The loop leaves with the error as it always did, and
    /// [`catch_fault`](Self::catch_fault) looks for a handler among the
    /// frames this run owns; with one, the loop is entered again at the
    /// `catch`. So a `try` still costs nothing to enter, and the loop has
    /// no arm for any of it.
    pub(crate) fn execute_from(&mut self, entry_depth: usize) -> Result<(), RuntimeError> {
        // A run starting is no failure on its way out of this file.
        self.dead_from = None;
        loop {
            #[cfg(feature = "profile")]
            let ran = if crate::profile::is_enabled() {
                self.execute_loop::<true>(entry_depth)
            } else {
                self.execute_loop::<false>(entry_depth)
            };
            #[cfg(not(feature = "profile"))]
            let ran = self.execute_loop::<false>(entry_depth);
            match ran {
                Ok(()) => return Ok(()),
                // A coroutine suspending, not a failure: its frames stay as
                // they are, and nothing is offered to anyone.
                Err(RuntimeError::Yield) => return Err(RuntimeError::Yield),
                Err(e) => match self.catch_fault(e, entry_depth) {
                    None => continue,
                    Some(e) => {
                        // The frames of this run stay, for the trace, and
                        // are no longer running: whoever looks for a
                        // handler next has to start below them.
                        self.dead_from = Some(entry_depth.saturating_sub(1));
                        return Err(e);
                    }
                },
            }
        }
    }

    /// Anchor an error in the module whose code raised it.
    ///
    /// An error's span is an offset into *some* file, and nothing but the
    /// frame it was raised in says which. Left alone, a failure inside an
    /// imported module's function was drawn against the entry file's
    /// source — a snippet from the wrong file, or none at all when the
    /// offset ran past its end. The entry file needs nothing: the caller
    /// renders against it already.
    ///
    /// Called by the entry points, not by [`execute`](Self::execute):
    /// wrapping the dispatch loop's own return, even in a `#[cold]` call on
    /// the error path, cost ~7% on `loop_arith` and `mandel` — the usual
    /// sensitivity of that function to anything around it. The frames are
    /// still there to ask by then: an error leaves the loop without popping
    /// them.
    #[cold]
    #[inline(never)]
    pub(crate) fn attribute(&self, e: RuntimeError) -> RuntimeError {
        // A `throw`'s own frames were recorded as it unwound them; what is
        // left on the stack was calling, not running, and has its own line.
        let at = match &e {
            RuntimeError::Thrown { .. } => None,
            // Its span may be a caller's line, by request; the frame that
            // was running is the one that called `error`.
            RuntimeError::Raised { origin, .. } => Some(*origin),
            _ => miette::Diagnostic::labels(&e)
                .and_then(|mut labels| labels.next())
                .map(|label| label.offset()),
        };
        self.record_trace(at);
        match e {
            // A `throw` has to stay itself for an enclosing `catch`; the
            // others are anchored already.
            RuntimeError::Thrown { .. }
            | RuntimeError::ImportFailed { .. }
            | RuntimeError::InModule { .. } => return e,
            _ => {}
        }
        let Some(frame) = self.frames.last() else {
            return e;
        };
        // Post-order: the entry is the program's last module.
        if frame.chunk.module_index + 1 >= self.shared.tables().chunks.len() {
            return e;
        }
        let src = &frame.chunk.source;
        let label = src.name().to_string();
        RuntimeError::InModule {
            module_label: label.clone(),
            inner: Box::new(saule_runtime::error::ImportedDiagnostic::from_inner(
                &e,
                label,
                src.inner().clone(),
            )),
        }
    }

    /// [`execute`](Self::execute), handing the results over as a `Vec` and
    /// anchoring an error in the module that raised it.
    pub(crate) fn execute_collecting(&mut self) -> Result<Vec<Value>, RuntimeError> {
        self.execute().map_err(|e| self.attribute(e))?;
        Ok(std::mem::take(&mut self.results))
    }

    fn execute_loop<const PROFILE: bool>(
        &mut self,
        entry_depth: usize,
    ) -> Result<(), RuntimeError> {
        // The flag that stops the program (`Vm::interrupt_flag`), read at
        // every jump back. Its address, taken once: reaching it through
        // `self.shared` each time is two more dependent loads per turn of
        // every loop.
        //
        // SAFETY: `shared` holds the `Arc` for as long as this `Vm` holds
        // `shared`, which is the whole call — the argument at `proto` below.
        let stop: *const AtomicBool = Arc::as_ptr(&self.shared.interrupt);
        /// Whether the program has been asked to stop.
        macro_rules! stopped {
            () => {
                // SAFETY: see `stop`.
                unsafe { (*stop).load(Ordering::Relaxed) }
            };
        }
        'reentry: loop {
            // Re-derived once per frame activation, then held in locals
            // across the whole inner loop (§5.3). The clones are what let
            // `code` borrow the proto while `self` is mutated underneath.
            //
            // Read straight off the frame: this runs on every call *and*
            // every return, so the downcast that used to stand here ran
            // about two million times in `fib(28)` to recover two pointers
            // the frame can simply carry. Constants, protos, jump tables and
            // cast types are per chunk, so the chunk follows the frame too —
            // a closure built in one module and called from another must
            // read its own module's pools.
            // Read, **not** cloned. See the note on refcounts in this
            // module's header for why these are owned values rather than
            // borrows; this keeps them owned values and stops paying for it.
            //
            // SAFETY: the pointee outlives this loop unconditionally, and not
            // because the frame keeps it alive. Every `Rc<Proto>` the VM ever
            // runs comes from `chunk.proto(idx)`, so the `Chunk` holds a
            // strong reference to it for the chunk's whole life; every
            // `Rc<Chunk>` comes from `self.shared.chunks`, which lives as long
            // as the `Rc<VmShared>` this `Vm` holds — which is the entire
            // call. So a `Proto` cannot be freed while `execute_loop` runs,
            // whatever happens to the frame that named it: `pop_frame`
            // dropping the frame, or `enter_tail_frame` overwriting it in
            // place, both leave `shared` holding the last word.
            //
            // `ManuallyDrop` rather than a reference on purpose. These are
            // re-derived on every call *and* every return, so the four
            // refcount pairs a round trip paid here were pure overhead — but
            // the header records that turning them into borrows measured 44%
            // slower on `loop_arith`. A `ManuallyDrop<Rc<T>>` is the same
            // pointer in a register and the same type to codegen, so it keeps
            // whatever made the owned form fast and drops only the traffic.
            //
            // The frame's fields are `Held` for exactly the same reason, so
            // this is now a copy of a pointer out of a pointer: `ptr::read`
            // because `ManuallyDrop<Rc<_>>` is not `Copy`, not because
            // anything here is being taken out of an owner.
            let (proto, chunk, mut base, mut pc) = {
                let f = self.frames.last().expect("frame");
                (
                    unsafe { std::ptr::read(&f.proto) },
                    unsafe { std::ptr::read(&f.chunk) },
                    f.base as usize,
                    f.pc as usize,
                )
            };
            let code: &[Instruction] = &proto.code;
            // `R[0]` of this activation, held as a pointer: see `regs` in
            // this module's header. Made again whenever the stack may have
            // moved or `base` changed, which is after every arm but the
            // ones that only read and write registers.
            let mut regs: *mut Value = self.stack.as_mut_ptr().wrapping_add(base);
            // The previous instruction of *this* activation, for the pair
            // histogram. Reset on every `continue 'reentry` — a call or a
            // return — because a pair only means something within one
            // proto, and only the emitter's own neighbours are fusable.
            let mut prev: Option<(u32, Op)> = None;

            loop {
                // No `pc >= code.len()` test, and that is the verifier's
                // doing (§17): every proto ends in a terminator, every jump
                // lands strictly inside the code, and `EXTRAARG` consumption
                // never steps past the instruction that owns it — so `pc` is
                // in range by construction, and re-establishing it cost a
                // compare and a `len` load on *every instruction executed*.
                debug_assert!(pc < code.len(), "verify_proto keeps pc inside the code");
                // SAFETY: `pc < code.len()` was just checked, and the
                // verifier proved every opcode byte in this proto names a
                // real `Op` (§17). Decoding it through `from_u8` cost an
                // `Option` and a bounds check on every instruction executed
                // to re-establish a fact the chunk cannot violate.
                let ins = unsafe { *code.get_unchecked(pc) };
                pc += 1;
                let here = (pc - 1) as u32;

                debug_assert!(ins.op().is_some(), "verify_proto rejects unknown opcodes");
                // SAFETY: `Op` is `repr(u8)` and dense from 0, and the
                // verifier proved this byte names one (§17). A transmute
                // rather than a load out of `Op::ALL`: that load sat between
                // fetching the word and indexing the jump table, one more
                // dependent memory access on every instruction executed.
                let op = unsafe { std::mem::transmute::<u8, Op>(ins.raw_op()) };

                if PROFILE {
                    // `Some` only when the last instruction executed was
                    // the word immediately before this one — which is the
                    // adjacency a superinstruction needs. An `EXTRAARG`
                    // consumed by its handler advances `pc` past this test
                    // and correctly breaks the pair.
                    let adjacent = prev.and_then(|(at, op)| (at + 1 == here).then_some(op));
                    crate::profile::record(adjacent, op);
                    prev = Some((here, op));
                }

                let a = ins.a() as usize;

                // ---- an arm per *hot* opcode, spelled once -------------------------
                //
                // Thirteen families used to share an arm and then re-`match op`
                // inside it — `ADDI | SUBI | MULI | …` and then
                // `match op { Op::ADDI => … }`. That is two indirect branches per
                // instruction where the point of a jump table is to have one, and
                // it collapsed every arithmetic opcode onto a single back-edge, so
                // the branch predictor saw one site with six targets instead of six
                // sites with one target each. These macros give each opcode its own
                // arm without spelling the operand plumbing out thirteen times.
                //
                // **Splitting is not free and not applied uniformly.** An arm of its
                // own buys a dispatch target and costs the code it holds, in a
                // function whose sheer size is worth 2-3% (see this module's
                // header). Splitting all thirty-four opcodes measured *−7% on
                // `loop_arith` and `mandel` but +7% on `interp` and +10% on
                // `entity`* — the branchy programs paying for arms they never
                // execute. So `--profile-bytecode` picked the list: an opcode the
                // suite actually retires gets an arm, and the rest keep the shared
                // one with its inner `match`, which costs nothing it does not run.
                // The regrouped arms carry that reasoning individually.
                //
                // The operand names are macro parameters rather than identifiers
                // bound in the body because `macro_rules!` hygiene would otherwise
                // hide them from the expression passed in. `$e` expands inline in
                // the function, so an arm that has to fail can still `return Err`
                // out of the loop exactly as it did when it was a nested `match`.

                /// `R[A] = R[B] op R[C]`, integers.
                /// `R[i]`, read through `regs`.
                ///
                /// SAFETY, for this and `w!`: `regs` is `R[0]` of the
                /// running frame (made again whenever the stack may have
                /// moved), and the verifier keeps every operand inside the
                /// frame's registers (§17).
                macro_rules! r {
                    ($i:expr) => {
                        unsafe { &*regs.add($i) }
                    };
                }
                /// `R[i] = v`, through `regs`: what `set_reg` does.
                macro_rules! w {
                    ($i:expr, $v:expr) => {
                        unsafe { put(regs.add($i), $v) }
                    };
                }
                /// The integers in `R[x]` and `R[y]`, or out with the error
                /// about the first that is not one.
                macro_rules! ints {
                    ($x:expr, $y:expr) => {{
                        let (x, y) = ($x, $y);
                        match (r!(x), r!(y)) {
                            (Value::Int(l), Value::Int(r)) => (*l, *r),
                            _ => {
                                return Err(self.wrong_among(
                                    base,
                                    &[x, y],
                                    "integer",
                                    &proto,
                                    here,
                                ));
                            }
                        }
                    }};
                }
                /// [`ints`], floats.
                macro_rules! floats {
                    ($x:expr, $y:expr) => {{
                        let (x, y) = ($x, $y);
                        match (r!(x), r!(y)) {
                            (Value::Float(l), Value::Float(r)) => (*l, *r),
                            _ => {
                                return Err(self.wrong_among(base, &[x, y], "float", &proto, here));
                            }
                        }
                    }};
                }

                macro_rules! int_arith {
                    (|$l:ident, $r:ident| $e:expr) => {{
                        let ($l, $r) = ints!(ins.b() as usize, ins.c() as usize);
                        w!(a, Value::Int($e));
                        continue;
                    }};
                }

                /// `R[A] = R[B] op sC`, integer against a signed 8-bit immediate.
                macro_rules! int_arith_imm {
                    (|$l:ident, $r:ident| $e:expr) => {{
                        let b = ins.b() as usize;
                        let Value::Int($l) = *r!(b) else {
                            return Err(self.wrong_among(base, &[b], "integer", &proto, here));
                        };
                        let $r = ins.sc();
                        w!(a, Value::Int($e));
                        continue;
                    }};
                }

                /// `R[A] = R[B] op R[C]`, floats.
                macro_rules! float_arith {
                    (|$l:ident, $r:ident| $e:expr) => {{
                        let ($l, $r) = floats!(ins.b() as usize, ins.c() as usize);
                        w!(a, Value::Float($e));
                        continue;
                    }};
                }

                /// Fused compare-and-branch: skip the following `JMP` when the
                /// comparison holds. `R[A]` against `R[B]`, integers.
                /// The other half of a conditional jump: the test did not
                /// skip, so the instruction after it is next, and that is
                /// most often the `JMP` to the false branch. Taken here, it
                /// is one instruction fetched and no second trip through
                /// the dispatch.
                ///
                /// A test is never a proto's last instruction and a `JMP`
                /// lands inside the code (`compile::verify`), so both reads
                /// are in bounds. `A` of a `JMP` asks for upvalues to be
                /// closed; that one is left to its own arm.
                macro_rules! or_jump {
                    () => {{
                        // SAFETY: see above.
                        let next = unsafe { *code.get_unchecked(pc) };
                        if next.raw_op() == Op::JMP as u8 && next.a() == 0 {
                            // A jump back taken here is a loop's — a
                            // `repeat … until` ends in one.
                            if next.sbx() < 0 && stopped!() {
                                return Err(Vm::interruption(proto.span_at(here)));
                            }
                            pc = jump(pc + 1, next.sbx());
                        }
                    }};
                }

                macro_rules! jump_int {
                    (|$l:ident, $r:ident| $e:expr) => {{
                        let $l = self.int_at(base + a, &proto, here)?;
                        let $r = self.int_at(base + ins.b() as usize, &proto, here)?;
                        if $e {
                            pc += 1;
                        } else {
                            or_jump!();
                        }
                    }};
                }

                /// [`jump_int`] against a signed 8-bit immediate — `fib`'s `n < 2`.
                macro_rules! jump_int_imm {
                    (|$l:ident, $r:ident| $e:expr) => {{
                        let $l = self.int_at(base + a, &proto, here)?;
                        let $r = ins.sc();
                        if $e {
                            pc += 1;
                        } else {
                            or_jump!();
                        }
                    }};
                }

                /// [`jump_int`], floats.
                macro_rules! jump_float {
                    (|$l:ident, $r:ident| $e:expr) => {{
                        let ($l, $r) = floats!(a, ins.b() as usize);
                        if $e {
                            pc += 1;
                        } else {
                            or_jump!();
                        }
                        continue;
                    }};
                }

                match op {
                    // ---- §15.1 moves and constants -----------------------
                    Op::MOVE => {
                        let v = r!(ins.b() as usize).clone();
                        w!(a, v);
                        continue;
                    }
                    Op::LOADK => {
                        let v = chunk.constants[ins.bx() as usize].clone();
                        w!(a, v);
                        continue;
                    }
                    Op::LOADI => {
                        w!(a, Value::Int(ins.sbx() as i64));
                        continue;
                    }
                    Op::LOADF => {
                        w!(a, Value::Float(ins.sbx() as f64));
                        continue;
                    }
                    Op::LOADBOOL => {
                        w!(a, Value::Bool(ins.b() != 0));
                        continue;
                    }
                    Op::LOADNIL => {
                        for i in 0..=ins.b() as usize {
                            *self.reg_mut(base + a + i) = Value::Nil;
                        }
                    }
                    Op::EXTRAARG => {
                        return Err(RuntimeError::Internal {
                            message: "internal: EXTRAARG executed as an instruction".into(),
                            span: proto.span_at(here),
                        });
                    }

                    // ---- §15.2 upvalues, module slots, closures ----------
                    Op::GETUPVAL => {
                        let cell = self.upvalue(ins.b() as usize);
                        let v = match &*cell.borrow() {
                            Upvalue::Open(i) => self.stack[*i as usize].clone(),
                            Upvalue::Closed(v) => v.clone(),
                        };
                        *self.reg_mut(base + a) = v;
                    }
                    Op::SETUPVAL => {
                        let v = (*self.reg(base + a)).clone();
                        let cell = self.upvalue(ins.b() as usize);
                        let target = cell.borrow().stack_index();
                        match target {
                            Some(i) => self.stack[i as usize] = v,
                            None => {
                                // As closing does; see `close_upvalues_slow`.
                                saule_runtime::gc::on_store(&v);
                                *cell.borrow_mut() = Upvalue::Closed(v)
                            }
                        }
                    }
                    Op::CLOSEUP => self.close_upvalues((base + a) as u32),
                    Op::GETMOD => {
                        let v = self.shared.modules.borrow()[ins.bx() as usize].clone();
                        *self.reg_mut(base + a) = v;
                    }
                    Op::SETMOD => {
                        self.shared.modules.borrow_mut()[ins.bx() as usize] =
                            (*self.reg(base + a)).clone();
                    }
                    Op::CLOSURE => self.make_closure(&proto, &chunk, ins.bx(), base, a),

                    // ---- §15.3 integer arithmetic ------------------------
                    Op::ADDI => int_arith!(|l, r| l.wrapping_add(r)),
                    Op::SUBI => int_arith!(|l, r| l.wrapping_sub(r)),
                    Op::MULI => int_arith!(|l, r| l.wrapping_mul(r)),
                    // Regrouped deliberately, and the profile is the reason.
                    // Splitting an opcode into its own arm buys a dispatch
                    // target; it costs the code that arm holds, in a function
                    // whose own size is worth 2-3% (see this module's header).
                    // These three are the bulkiest arithmetic arms — two
                    // error paths and a `format!` — and `--profile-bytecode`
                    // finds them at 1.3% of `sort` and *zero* everywhere else
                    // in the suite. So they share an arm, and the inner
                    // `match` they pay for is one that essentially never runs.
                    Op::DIVI | Op::MODI | Op::POWI => {
                        let (l, r) = self.int_pair(base, ins, &proto, here)?;
                        let out = match op {
                            Op::DIVI => {
                                if r == 0 {
                                    return Err(RuntimeError::DivisionByZero {
                                        span: proto.span_at(here),
                                    });
                                }
                                l.wrapping_div(r)
                            }
                            Op::MODI => {
                                if r == 0 {
                                    return Err(RuntimeError::DivisionByZero {
                                        span: proto.span_at(here),
                                    });
                                }
                                l.wrapping_rem(r)
                            }
                            // `integer ^ integer` stays an integer, so a
                            // negative exponent has no answer — an error
                            // rather than a silent 0, matching `int_op`.
                            _ => {
                                let Ok(exp) = u32::try_from(r) else {
                                    return Err(saule_runtime::ops::negative_int_exponent(
                                        r,
                                        proto.span_at(here),
                                    ));
                                };
                                l.wrapping_pow(exp)
                            }
                        };
                        self.set_reg(base + a, Value::Int(out));
                    }
                    Op::NEGI => {
                        let v = self.int_at(base + ins.b() as usize, &proto, here)?;
                        self.set_reg(base + a, Value::Int(v.wrapping_neg()));
                    }
                    Op::ADDII => int_arith_imm!(|l, imm| l.wrapping_add(imm)),
                    Op::SUBII => int_arith_imm!(|l, imm| l.wrapping_sub(imm)),
                    Op::MULII => int_arith_imm!(|l, imm| l.wrapping_mul(imm)),

                    // ---- §15.4 float arithmetic --------------------------
                    Op::ADDF => float_arith!(|l, r| l + r),
                    Op::SUBF => float_arith!(|l, r| l - r),
                    Op::MULF => float_arith!(|l, r| l * r),
                    // Cold, so grouped: `DIVF` is 0.3% of `mandel` and the
                    // other two never execute in the suite at all. Float
                    // division by zero yields infinity, matching `float_op` —
                    // only integer division errors.
                    Op::DIVF | Op::MODF | Op::POWF => {
                        let (l, r) = self.float_pair(base, ins, &proto, here)?;
                        let out = match op {
                            Op::DIVF => l / r,
                            Op::MODF => l % r,
                            _ => l.powf(r),
                        };
                        self.set_reg(base + a, Value::Float(out));
                    }
                    Op::NEGF => {
                        let v = self.float_at(base + ins.b() as usize, &proto, here)?;
                        self.set_reg(base + a, Value::Float(-v));
                    }

                    // ---- §15.5 bitwise -----------------------------------
                    // Zero executions across all sixteen benchmarks, so
                    // these keep the shared arm: five dispatch targets bought
                    // nothing and cost five arms' worth of code sitting
                    // between the ones that do run.
                    Op::BAND | Op::BOR | Op::BXOR | Op::SHL | Op::SHR => {
                        let (l, r) = self.int_pair(base, ins, &proto, here)?;
                        let out = match op {
                            Op::BAND => l & r,
                            Op::BOR => l | r,
                            Op::BXOR => l ^ r,
                            Op::SHL => shift(l, r),
                            // A right shift is a left shift by the negated
                            // count; `wrapping_neg` leaves `i64::MIN` alone,
                            // which `shift` already reads as "all bits out".
                            _ => shift(l, r.wrapping_neg()),
                        };
                        self.set_reg(base + a, Value::Int(out));
                    }
                    Op::BNOT => {
                        let v = self.int_at(base + ins.b() as usize, &proto, here)?;
                        self.set_reg(base + a, Value::Int(!v));
                    }

                    // ---- §15.6 dynamic arithmetic fallback ---------------
                    //
                    // The escape hatch that makes an incomplete type table
                    // safe. Where the front end proved nothing, this runs
                    // `ops::binary` — the tree-walker's own operator logic,
                    // reused rather than reimplemented, so `Op*` overloads,
                    // string coercion and every error message are identical
                    // by construction instead of by care.
                    Op::ARITHX => {
                        let code_v = self.extra_arg(code.as_ptr(), &mut pc);
                        let Some(op) = crate::op::dynop::decode_binary(code_v) else {
                            return Err(RuntimeError::Internal {
                                message: format!("internal: ARITHX with unknown operator {code_v}"),
                                span: proto.span_at(here),
                            });
                        };
                        let l = (*self.reg(base + ins.b() as usize)).clone();
                        let r = (*self.reg(base + ins.c() as usize)).clone();
                        let span = proto.span_at(here);
                        let v = self.foreign(|_| saule_runtime::ops::binary(op, l, r, span))?;
                        *self.reg_mut(base + a) = v;
                    }
                    Op::UNARYX => {
                        let code_v = self.extra_arg(code.as_ptr(), &mut pc);
                        let Some(op) = crate::op::dynop::decode_unary(code_v) else {
                            return Err(RuntimeError::Internal {
                                message: format!("internal: UNARYX with unknown operator {code_v}"),
                                span: proto.span_at(here),
                            });
                        };
                        let v = (*self.reg(base + ins.b() as usize)).clone();
                        let span = proto.span_at(here);
                        *self.reg_mut(base + a) =
                            self.foreign(|_| saule_runtime::ops::unary(op, v, span))?;
                    }

                    // ---- §15.7 comparison and branching ------------------
                    Op::JMP => {
                        if a > 0 {
                            self.close_upvalues((base + a - 1) as u32);
                        }
                        let by = ins.sbx();
                        // Every loop that is not a numeric `for` goes round
                        // through a jump back, so this is where one stops.
                        if by < 0 && stopped!() {
                            return Err(Vm::interruption(proto.span_at(here)));
                        }
                        pc = jump(pc, by);
                        // A jump back ends a loop, and a loop of nothing
                        // but arithmetic is run on plain numbers from
                        // here on, once it has gone round a few times
                        // (`plain`): a `while` has no `FORPREP` to be
                        // handed over at.
                        if by < 0
                            && a == 0
                            && !PROFILE
                            && let Some(plan) = proto.plain_loop(here, &chunk)
                            && plan.due()
                            // SAFETY: as at `FORPREP_I`.
                            && let Some(next) = unsafe { plan.run(regs, &*stop) }
                        {
                            pc = next;
                        }
                        continue;
                    }
                    Op::JLTI => jump_int!(|l, r| l < r),
                    Op::JLEI => jump_int!(|l, r| l <= r),
                    // `JLTI` and `JLEI` above are the two the compiler
                    // actually emits into hot code — the other four are
                    // absent from every profile in the suite, so they share
                    // an arm. "Skip the next instruction" is the convention:
                    // that next instruction is the `JMP` to the false branch.
                    // The peephole turns `JLTI; JMP +1` into `JGEI`, so the
                    // inverses of the hot two are hot too.
                    Op::JGEI => jump_int!(|l, r| l >= r),
                    Op::JGTI => jump_int!(|l, r| l > r),
                    Op::JEQI | Op::JNEI => {
                        let b = ins.b() as usize;
                        let eq = match (r!(a), r!(b)) {
                            (Value::Int(l), Value::Int(r)) => l == r,
                            _ => self.equal_with_nil(
                                base + a,
                                Some(base + b),
                                "integer",
                                &proto,
                                here,
                            )?,
                        };
                        if eq == (op == Op::JEQI) {
                            pc += 1;
                        }
                    }
                    // The same six against a signed 8-bit immediate, so the
                    // `LOADI` that materialised the literal is gone. `fib`'s
                    // `n < 2` is the shape, and it runs once per call.
                    Op::JLTII => jump_int_imm!(|l, imm| l < imm),
                    Op::JLEII => jump_int_imm!(|l, imm| l <= imm),
                    Op::JGTII => jump_int_imm!(|l, imm| l > imm),
                    Op::JGEII => jump_int_imm!(|l, imm| l >= imm),
                    Op::JEQII | Op::JNEII => {
                        let eq = match r!(a) {
                            Value::Int(l) => *l == ins.sc(),
                            _ => self.equal_with_nil(base + a, None, "integer", &proto, here)?,
                        };
                        if eq == (op == Op::JEQII) {
                            pc += 1;
                        }
                    }
                    Op::JLTF => jump_float!(|l, r| l < r),
                    Op::JLEF => jump_float!(|l, r| l <= r),
                    Op::JGTF => jump_float!(|l, r| l > r),
                    Op::JGEF => jump_float!(|l, r| l >= r),
                    Op::JEQ | Op::JNE => {
                        let eq = (*self.reg(base + a)) == (*self.reg(base + ins.b() as usize));
                        if eq == (op == Op::JEQ) {
                            pc += 1;
                        }
                    }
                    // `c == "{"`: what a scanner asks of every character,
                    // several times over. Not equal is the answer nearly
                    // every time, and then the jump to the next test is
                    // taken here, as `TEST`'s is.
                    Op::JEQK => {
                        if *r!(a) == chunk.constants[ins.c() as usize] {
                            pc += 1;
                        } else {
                            or_jump!();
                        }
                        continue;
                    }
                    Op::TEST => {
                        if r!(a).is_truthy() != (ins.c() != 0) {
                            pc += 1;
                        } else {
                            or_jump!();
                        }
                        continue;
                    }
                    Op::TESTSET => {
                        let src = (*self.reg(base + ins.b() as usize)).clone();
                        if src.is_truthy() == (ins.c() != 0) {
                            *self.reg_mut(base + a) = src;
                            pc += 1;
                        }
                    }
                    Op::JNIL | Op::JNOTNIL => {
                        let is_nil = matches!(*r!(a), Value::Nil);
                        if is_nil == (op == Op::JNIL) {
                            pc += 1;
                        } else {
                            or_jump!();
                        }
                        continue;
                    }
                    // `LTI` is 21.7% of `sort` and absent everywhere else, and
                    // it is the one hot opcode that measured *worse* with an arm
                    // of its own (+2% on `sort`, reproduced across passes). That
                    // fits what this benchmark is: the `CASTUNWRAP` fusion cut
                    // 30% of its instructions for 2.3% of its clock, so `sort`
                    // is bound by the native→VM crossing per comparison, not by
                    // dispatch — an extra target buys nothing there and the code
                    // it displaces still costs. Grouped.
                    Op::LTI | Op::LEI => {
                        let (l, r) = self.int_pair(base, ins, &proto, here)?;
                        let holds = if op == Op::LTI { l < r } else { l <= r };
                        self.set_reg(base + a, Value::Bool(holds));
                    }
                    Op::LTF | Op::LEF => {
                        let (l, r) = self.float_pair(base, ins, &proto, here)?;
                        let holds = if op == Op::LTF { l < r } else { l <= r };
                        self.set_reg(base + a, Value::Bool(holds));
                    }
                    Op::EQI | Op::EQF => {
                        let (b, c) = (ins.b() as usize, ins.c() as usize);
                        let eq = match (r!(b), r!(c)) {
                            (Value::Int(l), Value::Int(r)) if op == Op::EQI => l == r,
                            (Value::Float(l), Value::Float(r)) if op == Op::EQF => l == r,
                            _ => {
                                let want = if op == Op::EQI { "integer" } else { "float" };
                                self.equal_with_nil(base + b, Some(base + c), want, &proto, here)?
                            }
                        };
                        self.set_reg(base + a, Value::Bool(eq));
                    }
                    Op::EQV => {
                        let l = self.reg(base + ins.b() as usize);
                        let r = self.reg(base + ins.c() as usize);
                        // A class compiled into this chunk has its `OpEq`
                        // resolved by the compiler, which emits a direct
                        // `CALLM` and never reaches here. A *native* class
                        // cannot be: it is not in `chunk.classes`, so there is
                        // no vtable slot to call and the compiler falls back
                        // to this opcode. Its overload therefore has to be
                        // found at run time.
                        //
                        // Gated on the tag so the ordinary comparisons this
                        // opcode exists for — tables, strings, `x == nil` —
                        // pay one discriminant check and nothing else.
                        if matches!(l, Value::Foreign(_)) || matches!(r, Value::Foreign(_)) {
                            let (l, r) = ((*l).clone(), (*r).clone());
                            let span = proto.span_at(here);
                            let v = self.foreign(|_| {
                                saule_runtime::ops::binary(saule_ast::BinOp::Eq, l, r, span)
                            })?;
                            *self.reg_mut(base + a) = v;
                        } else {
                            let eq = *l == *r;
                            self.set_reg(base + a, Value::Bool(eq));
                        }
                    }
                    Op::NOT => {
                        let t = r!(ins.b() as usize).is_truthy();
                        w!(a, Value::Bool(!t));
                        continue;
                    }

                    // ---- §15.8 numeric loops ------------------------------
                    Op::FORPREP_I => {
                        let from = self.int_at(base + a, &proto, here)?;
                        let limit = self.int_at(base + a + 1, &proto, here)?;
                        let step = self.int_at(base + a + 2, &proto, here)?;
                        if step == 0 {
                            return Err(RuntimeError::ZeroStep {
                                span: proto.span_at(here),
                            });
                        }
                        if int_in_range(from, limit, step) {
                            self.set_reg(base + a + 3, Value::Int(from));
                            // A loop of nothing but arithmetic on registers
                            // is run on plain numbers (`plain`), which
                            // comes back with where to go on from, or
                            // with nothing done.
                            if !PROFILE
                                && let Some(plan) = proto.plain_loop(here, &chunk)
                                && plan.worth(super::plain::turns(from, limit, step))
                                // SAFETY: `regs` is this frame's `R[0]`,
                                // and the proto is the verified one the
                                // plan was made from; `stop` as above.
                                && let Some(next) = unsafe { plan.run(regs, &*stop) }
                            {
                                pc = next;
                                continue;
                            }
                        } else {
                            pc = jump(pc, ins.sbx());
                        }
                    }
                    Op::FORLOOP_I => {
                        // The loop's registers are `A` to `A + 3`.
                        let (Value::Int(i), Value::Int(limit), Value::Int(step)) =
                            (r!(a), r!(a + 1), r!(a + 2))
                        else {
                            let all = [a, a + 1, a + 2];
                            return Err(self.wrong_among(base, &all, "integer", &proto, here));
                        };
                        let (limit, step) = (*limit, *step);
                        // Detect overflow so a too-large step cannot loop
                        // forever — the guard `run_numeric_loop_int` has.
                        let (next, overflow) = i.overflowing_add(step);
                        if !overflow && int_in_range(next, limit, step) {
                            // Finite, but `for i = 1, 1 << 62` may as well
                            // not be.
                            if stopped!() {
                                return Err(Vm::interruption(proto.span_at(here)));
                            }
                            w!(a, Value::Int(next));
                            w!(a + 3, Value::Int(next));
                            pc = jump(pc, ins.sbx());
                        }
                        continue;
                    }
                    Op::FORPREP_F => {
                        let from = self.float_at(base + a, &proto, here)?;
                        let limit = self.float_at(base + a + 1, &proto, here)?;
                        let step = self.float_at(base + a + 2, &proto, here)?;
                        if step == 0.0 {
                            return Err(RuntimeError::ZeroStep {
                                span: proto.span_at(here),
                            });
                        }
                        if float_in_range(from, limit, step) {
                            self.set_reg(base + a + 3, Value::Float(from));
                            // As `FORPREP_I`.
                            if !PROFILE
                                && let Some(plan) = proto.plain_loop(here, &chunk)
                                && plan.worth(super::plain::turns_float(from, limit, step))
                                // SAFETY: as there.
                                && let Some(next) = unsafe { plan.run(regs, &*stop) }
                            {
                                pc = next;
                                continue;
                            }
                        } else {
                            pc = jump(pc, ins.sbx());
                        }
                    }
                    Op::FORLOOP_F => {
                        let (Value::Float(i), Value::Float(limit), Value::Float(step)) =
                            (r!(a), r!(a + 1), r!(a + 2))
                        else {
                            let all = [a, a + 1, a + 2];
                            return Err(self.wrong_among(base, &all, "float", &proto, here));
                        };
                        let (limit, step) = (*limit, *step);
                        let next = i + step;
                        if float_in_range(next, limit, step) {
                            if stopped!() {
                                return Err(Vm::interruption(proto.span_at(here)));
                            }
                            w!(a, Value::Float(next));
                            w!(a + 3, Value::Float(next));
                            pc = jump(pc, ins.sbx());
                        }
                        continue;
                    }

                    // ---- §15.8 generic iteration -------------------------
                    Op::ITERPREP => {
                        // The snapshot is the observable part (§11.2): the
                        // tree-walker copies the array and a *sorted* list of
                        // map entries before iterating, so a table mutated
                        // inside the loop does not change what the loop sees.
                        // Reproducing that exactly is why this materialises
                        // the pairs up front rather than holding a cursor.
                        //
                        // A table that is all array is not copied to get
                        // that: see `lease_array`.
                        self.ensure_stack(base + a + 6);
                        let leased = match self.reg(base + a) {
                            Value::Table(t) => lease_array(t),
                            other => {
                                return Err(not_iterable(other.type_name(), proto.span_at(here)));
                            }
                        };
                        if let Some(lease) = leased {
                            *self.reg_mut(base + a + 5) = Value::Table(lease);
                            *self.reg_mut(base + a + 1) = Value::Int(-1);
                        } else {
                            let pairs = match self.reg(base + a) {
                                Value::Table(t) => snapshot_pairs(&t.borrow()),
                                _ => Vec::new(),
                            };
                            let empty = pairs.is_empty();
                            *self.reg_mut(base + a) =
                                Value::Table(Rc::new(RefCell::new(TableObject::from_array(pairs))));
                            *self.reg_mut(base + a + 1) = Value::Int(0);
                            if empty {
                                pc = jump(pc, ins.bx() as i32);
                            }
                        }
                    }
                    Op::ITERNEXT => {
                        let at = match self.reg(base + a + 1) {
                            Value::Int(n) => *n,
                            _ => 0,
                        };
                        // An array gone over in place counts down from -1
                        // (see `lease_array`): element `-at - 1` of the
                        // array, while the lease is still the array's, and
                        // of the copy the lease holds once the array has
                        // been written to.
                        if at < 0 {
                            let i = (-(at + 1)) as usize;
                            // Cloned straight out of its slot: handed on
                            // as an `Option<Value>` it went through the
                            // stack in pieces, and reading it back whole
                            // was a third of the step.
                            let v = {
                                let (Value::Table(t), Value::Table(lease)) =
                                    (self.reg(base + a), self.reg(base + a + 5))
                                else {
                                    continue;
                                };
                                let t = t.borrow();
                                if t.array.leased_to(lease) {
                                    if i >= t.array.len() {
                                        continue;
                                    }
                                    t.array[i].clone()
                                } else {
                                    let kept = lease.borrow();
                                    if i >= kept.array.len() {
                                        continue;
                                    }
                                    kept.array[i].clone()
                                }
                            };
                            *self.reg_mut(base + a + 1) = Value::Int(at - 1);
                            *self.reg_mut(base + a + 3) = Value::Int(i as i64 + 1);
                            self.set_reg(base + a + 4, v);
                            pc = jump(pc, ins.sbx());
                            continue;
                        }
                        let i = at as usize;
                        let (k, v, more) = match self.reg(base + a) {
                            Value::Table(t) => {
                                let t = t.borrow();
                                if i * 2 + 1 < t.array.len() {
                                    (t.array[i * 2].clone(), t.array[i * 2 + 1].clone(), true)
                                } else {
                                    (Value::Nil, Value::Nil, false)
                                }
                            }
                            _ => (Value::Nil, Value::Nil, false),
                        };
                        if more {
                            self.set_reg(base + a + 1, Value::Int(i as i64 + 1));
                            self.set_reg(base + a + 3, k);
                            self.set_reg(base + a + 4, v);
                            pc = jump(pc, ins.sbx());
                        }
                    }
                    Op::ITERPREPX => {
                        // The dynamic form of `ITERPREP`, for a source the
                        // front end could not prove. It **dispatches** on
                        // the runtime value exactly as `exec_for_in`'s
                        // `match` does, and writes a mode flag to `R[A+2]`
                        // that the compiler's per-step `TEST` reads.
                        //
                        // Normalising both sources into one driver protocol
                        // was the tempting design and it is wrong: a table
                        // has no nil terminator, and Saule stores a nil
                        // rather than deleting the key, so a table holding
                        // one would end a single-variable loop early here
                        // and run to completion under the tree-walker.
                        let src = (*self.reg(base + a)).clone();
                        self.ensure_stack(base + a + 6);
                        match src {
                            Value::Table(t) => {
                                if let Some(lease) = lease_array(&t) {
                                    *self.reg_mut(base + a + 5) = Value::Table(lease);
                                    *self.reg_mut(base + a + 1) = Value::Int(-1);
                                    *self.reg_mut(base + a + 2) = Value::Bool(false);
                                    // `ensure_stack` may have moved it.
                                    regs = self.stack.as_mut_ptr().wrapping_add(base);
                                    continue;
                                }
                                let pairs = snapshot_pairs(&t.borrow());
                                let empty = pairs.is_empty();
                                *self.reg_mut(base + a) = Value::Table(Rc::new(RefCell::new(
                                    TableObject::from_array(pairs),
                                )));
                                *self.reg_mut(base + a + 1) = Value::Int(0);
                                *self.reg_mut(base + a + 2) = Value::Bool(false);
                                if empty {
                                    pc = jump(pc, ins.bx() as i32);
                                }
                            }
                            // A callable is the driver itself.
                            Value::Native(_) | Value::NativeClosure(_) | Value::VmFunction(_) => {
                                *self.reg_mut(base + a + 1) = Value::Nil;
                                *self.reg_mut(base + a + 2) = Value::Bool(true);
                            }
                            // A coroutine iterates the way an `Iterable`
                            // instance does: its `iter()` hands back a driver
                            // that resumes it once per step.
                            Value::Instance(_) | Value::Coroutine(_) => {
                                // `iter()` runs once per *loop*, not once
                                // per step, so the re-entrant call costs
                                // nothing measurable. Routed through the
                                // runtime's dynamic method dispatch, the
                                // same one `CALLMX` uses.
                                let span = proto.span_at(here);
                                let vs = self.foreign(|_| {
                                    saule_runtime::call::call_method(&src, "iter", &[], span)
                                })?;
                                let Some(driver) = vs.into_iter().next() else {
                                    return Err(bad_iter_result(
                                        &src,
                                        "nothing",
                                        proto.span_at(here),
                                    ));
                                };
                                if !matches!(
                                    driver,
                                    Value::Native(_)
                                        | Value::NativeClosure(_)
                                        | Value::VmFunction(_)
                                ) {
                                    return Err(bad_iter_result(
                                        &src,
                                        &saule_runtime::error::a_type(driver.type_name()),
                                        proto.span_at(here),
                                    ));
                                }
                                *self.reg_mut(base + a) = driver;
                                *self.reg_mut(base + a + 1) = Value::Nil;
                                *self.reg_mut(base + a + 2) = Value::Bool(true);
                            }
                            other => {
                                return Err(not_iterable(other.type_name(), proto.span_at(here)));
                            }
                        }
                    }

                    // ---- §15.9 tables -------------------------------------
                    Op::NEWT => {
                        let mut t = TableObject::new();
                        t.array.reserve(ins.b() as usize);
                        t.map.reserve(ins.c() as usize);
                        *self.reg_mut(base + a) = Value::Table(Rc::new(RefCell::new(t)));
                    }
                    Op::SETLIST => {
                        let t = self.table_at(base + a, &proto, here)?;
                        let n = ins.b() as usize;
                        let mut t = t.borrow_mut();
                        t.array.reserve(n);
                        for i in 1..=n {
                            t.array.push((*self.reg(base + a + i)).clone());
                        }
                    }
                    Op::GETARR => {
                        let t = self.table_at(base + ins.b() as usize, &proto, here)?;
                        let idx = self.int_at(base + ins.c() as usize, &proto, here)?;
                        let v = {
                            let t = t.borrow();
                            index_array(&t, idx)
                        };
                        *self.reg_mut(base + a) = v;
                    }
                    Op::SETARR => {
                        let t = self.table_at(base + a, &proto, here)?;
                        let idx = self.int_at(base + ins.b() as usize, &proto, here)?;
                        let v = (*self.reg(base + ins.c() as usize)).clone();
                        let mut t = t.borrow_mut();
                        let n = t.array.len() as i64;
                        if idx >= 1 && idx <= n {
                            t.array[(idx - 1) as usize] = v;
                        } else if idx == n + 1 {
                            t.array.push(v);
                        } else {
                            t.set(&Value::Int(idx), v).map_err(|m| {
                                saule_runtime::members::table_write_failed(m, proto.span_at(here))
                            })?;
                        }
                    }
                    // Both index forms borrow the table and the key in place.
                    // Taking `Rc::clone` of the table and a `Value::clone` of
                    // the key cost a refcount pair and a discriminant branch
                    // per index operation — three per iteration of a matrix
                    // inner loop — to produce two operands that are only read.
                    Op::GETMAP | Op::GETMAPK | Op::GETIDX | Op::GETMAPKS => {
                        let tr = base + ins.b() as usize;
                        let v = {
                            let Value::Table(t) = self.reg(tr) else {
                                return Err(operand_err(self.reg(tr), "table", &proto, here));
                            };
                            let t = t.borrow();
                            if matches!(op, Op::GETMAPK | Op::GETMAPKS) {
                                t.get(&chunk.constants[ins.c() as usize])
                            } else {
                                let key = self.reg(base + ins.c() as usize);
                                // An integer inside the array part, read in
                                // place — see `TableObject::array_index`.
                                match key {
                                    Value::Int(i) => match t.array_index(*i) {
                                        Some(slot) => t.array[slot].clone(),
                                        None => t.get(key),
                                    },
                                    _ => t.get(key),
                                }
                            }
                        };
                        // `t.name` read as the element type: the name has
                        // to be there.
                        if op == Op::GETMAPKS && matches!(v, Value::Nil) {
                            let key = &chunk.constants[ins.c() as usize];
                            return Err(missing_element(key, &proto, here));
                        }
                        self.set_reg(base + a, v);
                    }
                    // `t[i]!` — the index and the force-unwrap in one word.
                    // See the opcode's doc for the profile that justifies it.
                    // `GETIDXS` is `t[i]` read as the element type: the
                    // same read, and a `nil` is the other error.
                    Op::GETIDXU | Op::GETIDXS => {
                        let tr = base + ins.b() as usize;
                        let v = {
                            let Value::Table(t) = self.reg(tr) else {
                                return Err(operand_err(self.reg(tr), "table", &proto, here));
                            };
                            let t = t.borrow();
                            let key = self.reg(base + ins.c() as usize);
                            match key {
                                Value::Int(i) => match t.array_index(*i) {
                                    // An object, a table or a number in
                                    // the array is written to the register
                                    // from here, as the kind it is, once
                                    // the table is let go of (the register
                                    // may be the one the table is in).
                                    // Cloned as a value of any kind it was
                                    // put together on the stack as a tag
                                    // and a payload and copied from there
                                    // whole, a load that waits on both
                                    // (`Value::clone_parts`): a tenth of
                                    // `entity`, whose loop is
                                    // `es[i]!.update(dt)`.
                                    Some(slot) => match &t.array[slot] {
                                        Value::Instance(o) => {
                                            let o = Rc::clone(o);
                                            drop(t);
                                            w!(a, Value::Instance(o));
                                            continue;
                                        }
                                        Value::Table(o) => {
                                            let o = Rc::clone(o);
                                            drop(t);
                                            w!(a, Value::Table(o));
                                            continue;
                                        }
                                        Value::Int(n) => {
                                            let n = *n;
                                            drop(t);
                                            w!(a, Value::Int(n));
                                            continue;
                                        }
                                        Value::Float(f) => {
                                            let f = *f;
                                            drop(t);
                                            w!(a, Value::Float(f));
                                            continue;
                                        }
                                        // A string, the same way: `words[i]!`
                                        // is how a list of them is walked,
                                        // and `clone` below sends it out of
                                        // line to `retain` to find out
                                        // again that it is one.
                                        Value::Str(s) => {
                                            let s = s.clone();
                                            drop(t);
                                            w!(a, Value::Str(s));
                                            continue;
                                        }
                                        other => other.clone(),
                                    },
                                    None => t.get(key),
                                },
                                _ => t.get(key),
                            }
                        };
                        if matches!(v, Value::Nil) {
                            if op == Op::GETIDXS {
                                let key = self.reg(base + ins.c() as usize);
                                return Err(missing_element(key, &proto, here));
                            }
                            return Err(RuntimeError::ForceUnwrapNil {
                                span: proto.span_at(here),
                            });
                        }
                        self.set_reg(base + a, v);
                    }
                    Op::SETMAP | Op::SETMAPK | Op::SETIDX => {
                        let tr = base + a;
                        // The stored value is the one thing that genuinely
                        // moves into the table, so it is the one clone left.
                        let v = (*self.reg(base + ins.c() as usize)).clone();
                        let Value::Table(t) = self.reg(tr) else {
                            return Err(operand_err(self.reg(tr), "table", &proto, here));
                        };
                        let r = if op == Op::SETMAPK {
                            t.borrow_mut().set(&chunk.constants[ins.b() as usize], v)
                        } else {
                            let key = self.reg(base + ins.b() as usize);
                            let mut t = t.borrow_mut();
                            // An integer inside the array part, written in
                            // place. `on_store` first, exactly as `set` does
                            // it, so a container stored into an array is
                            // still seen by the cycle collector.
                            let slot = match key {
                                Value::Int(i) => t.array_index(*i),
                                _ => None,
                            };
                            match slot {
                                Some(slot) => {
                                    saule_runtime::gc::on_store(&v);
                                    t.array[slot] = v;
                                    Ok(())
                                }
                                None => t.set(key, v),
                            }
                        };
                        r.map_err(|m| {
                            saule_runtime::members::table_write_failed(m, proto.span_at(here))
                        })?;
                    }
                    Op::APPEND => {
                        let t = self.table_at(base + a, &proto, here)?;
                        let v = (*self.reg(base + ins.b() as usize)).clone();
                        t.borrow_mut().array.push(v);
                    }
                    Op::LEN => {
                        let v = match self.reg(base + ins.b() as usize) {
                            Value::Table(t) => Value::Int(t.borrow().array_len() as i64),
                            Value::Str(s) => Value::Int(s.chars().count() as i64),
                            // Anything else is `ops::unary`'s to answer, not
                            // ours. Reimplementing the message here made the
                            // engines report `#` on an integer differently —
                            // caught by `SAULE_DIFF=1 ./run_tests.sh`, which
                            // compares diagnostics as well as values.
                            other => {
                                let (v, span) = (other.clone(), proto.span_at(here));
                                self.foreign(|_| {
                                    saule_runtime::ops::unary(saule_ast::UnaryOp::Len, v, span)
                                })?
                            }
                        };
                        *self.reg_mut(base + a) = v;
                    }

                    // ---- §15.14 strings -----------------------------------
                    Op::CONCAT => {
                        // n-ary: the result costs one `String`, where the
                        // tree-walker's left-folded `..` costs n-1.
                        //
                        // Rendering goes through `display_value`, not
                        // `to_display_string`, because a class may overload
                        // `OpToString` and `..` has to honour it (§8.7) —
                        // the same reuse-rather-than-reimplement rule
                        // `ARITHX` follows. Reading the value directly is
                        // what made `"cost: " .. money` print
                        // `<instance of Money>` under this engine and `300c`
                        // under the other, which `SAULE_DIFF=1` caught the
                        // moment the compile-time refusal was lifted.
                        //
                        // Each operand is rendered **exactly once**: an
                        // overload is user code, so the second pass this
                        // used to make to measure the length would run its
                        // side effects twice.
                        let (from, to) = (base + ins.b() as usize, base + ins.c() as usize);
                        let span = proto.span_at(here);
                        self.concat(from, to, base + a, span)?;
                    }
                    Op::TOSTR => {
                        let span = proto.span_at(here);
                        let s = self.foreign(|vm| {
                            saule_runtime::ops::display_value(vm.reg(base + ins.b() as usize), span)
                        })?;
                        *self.reg_mut(base + a) = Value::Str(SauleStr::new(s));
                    }

                    // ---- §15.12 nullability -------------------------------
                    Op::COALESCE => {
                        let v = match self.reg(base + ins.b() as usize) {
                            Value::Nil => (*self.reg(base + ins.c() as usize)).clone(),
                            v => v.clone(),
                        };
                        *self.reg_mut(base + a) = v;
                    }
                    // `x!`. Tested where it is and copied by its kind: an
                    // integer as an integer, which is what a `!` on the
                    // answer of a search or a read of a byte holds. It
                    // was cloned first and tested after, through two
                    // bounds checks, and then left by the long way round.
                    Op::UNWRAPNIL => {
                        match r!(ins.b() as usize) {
                            Value::Nil => {
                                return Err(RuntimeError::ForceUnwrapNil {
                                    span: proto.span_at(here),
                                });
                            }
                            Value::Int(n) => {
                                let n = *n;
                                w!(a, Value::Int(n));
                            }
                            v => {
                                let v = v.clone();
                                w!(a, v);
                            }
                        }
                        continue;
                    }
                    // `x as T`. The test is the tree-walker's own — deep for
                    // `table<T>`, subclass-aware for classes — because it
                    // *is* the tree-walker's function, not a copy of it.
                    // Never throws: a failed cast is `nil`, and the static
                    // type is `T?`, so the caller already has to handle it.
                    Op::CASTCHK => {
                        // Tested through the register, and cloned only if it
                        // holds — the clone used to happen first, so a cast
                        // that failed paid a refcount pair to produce a value
                        // it then threw away for a `nil`.
                        let src = base + ins.b() as usize;
                        let ok = cast_holds(&chunk, ins.c() as usize, self.reg(src));
                        let v = if ok {
                            (*self.reg(src)).clone()
                        } else {
                            Value::Nil
                        };
                        *self.reg_mut(base + a) = v;
                    }
                    // `(x as T)!` — the two above, fused. See the opcode's
                    // doc for the profile that justifies it.
                    //
                    // The failure path is `UNWRAPNIL`'s, not a new one: a
                    // cast that does not hold yields `nil`, and unwrapping a
                    // `nil` is `ForceUnwrapNil` at this instruction's span.
                    // A missing `cast_types` entry is a malformed chunk, and
                    // `is_some_and` makes it fail the cast rather than panic
                    // — the same choice `CASTCHK` makes.
                    Op::CASTUNWRAP => {
                        let src = base + ins.b() as usize;
                        let ok = cast_holds(&chunk, ins.c() as usize, self.reg(src));
                        if !ok || matches!(*self.reg(src), Value::Nil) {
                            return Err(RuntimeError::ForceUnwrapNil {
                                span: proto.span_at(here),
                            });
                        }
                        let v = (*self.reg(src)).clone();
                        *self.reg_mut(base + a) = v;
                    }

                    // `v is T`. `CASTCHK`'s test, kept as its answer.
                    Op::ISTYPE => {
                        let src = base + ins.b() as usize;
                        let ok = cast_holds(&chunk, ins.c() as usize, self.reg(src));
                        *self.reg_mut(base + a) = Value::Bool(ok);
                    }

                    // The opcodes kept out of the loop: `self.items[i]` read
                    // and written without the table copied out of its field
                    // first, and `row.mid == nil` asked of the field where
                    // it lies. **One arm and one call for all of them**, out
                    // of line as `CALLNAT` is: an arm each, though each was
                    // only a call, cost `fib` 6% and `mandel` 8%, which run
                    // none of them. A failure is left in `Vm::fault`.
                    Op::ISREADY => {
                        let class = self.extra_arg(code.as_ptr(), &mut pc);
                        self.is_ready(base + a, base + ins.b() as usize, ins.c(), class);
                    }
                    Op::GETFIDX | Op::GETFIDXU | Op::GETFIDXS | Op::SETFIDX | Op::ISNILP => {
                        if !self.outlined(op, base, ins, &proto, here) {
                            return Err(self.take_fault());
                        }
                    }

                    // `x as T` where the cast converts rather than tests.
                    // The conversion is the tree-walker's own function, for
                    // the reason `CASTCHK` calls into its `cast`: one
                    // definition, so the two engines cannot drift on what
                    // `3.9 as integer` is.
                    Op::CONV => {
                        let src = base + ins.b() as usize;
                        let v = convert_to(&chunk, ins.c() as usize, self.reg(src));
                        *self.reg_mut(base + a) = v;
                    }

                    // ---- §15.13 calls and returns -------------------------
                    Op::CALL => {
                        let callee_abs = base + a;
                        let n_args = self.arg_count(ins.b(), callee_abs + 1);
                        let n_ret = if ins.c() == 0 {
                            ALL_RESULTS
                        } else {
                            ins.c() - 1
                        };
                        let site = Site::Code(&proto, here);
                        if self.dispatch_call(callee_abs, n_args, n_ret, &site, pc)? {
                            continue 'reentry;
                        }
                    }
                    Op::CALLK => {
                        // Packed 10/14 (`op::pack_call`): the module, then the proto. A proto
                        // index means nothing outside its own chunk, and
                        // `self.super()` on a parent from another module is
                        // exactly this call crossing that boundary.
                        let packed = self.extra_arg(code.as_ptr(), &mut pc);
                        let (tm, target) = crate::op::unpack_call(packed);
                        let n_args = self.arg_count(ins.b(), base + a);
                        let n_ret = if ins.c() == 0 {
                            ALL_RESULTS
                        } else {
                            ins.c() - 1
                        };
                        self.frames.last_mut().expect("frame").pc = pc as u32;
                        let dst = (base + a) as u32;
                        if self.enter_static(tm, target, dst, n_args, dst, n_ret) {
                            return Err(self.stack_overflow(&Site::Code(&proto, here)));
                        }
                        continue 'reentry;
                    }
                    Op::CALLNAT => {
                        // The callee is read **out of the constant pool in
                        // place**. It used to be cloned first, and a `Value`
                        // clone of a heap variant is a call to an
                        // `#[inline(never)]` `retain` plus a matching
                        // out-of-line drop at the end of the statement — two
                        // function calls per native call, to borrow a
                        // `Rc<NativeFn>` the chunk owns for its whole life
                        // anyway. `chunk` is a loop local rather than a field
                        // of `self`, so indexing it does not borrow `self`
                        // and `call_native` can still take `&mut`.
                        //
                        // Kept to one call so the arm stays small: spelling
                        // the operand decoding out here instead cost
                        // `loop_arith` 5.6%, and `loop_arith` makes exactly
                        // one native call in its whole run — pure code
                        // layout, the same effect the opcode-splitting item
                        // measured in both directions.
                        let k = self.extra_arg(code.as_ptr(), &mut pc);
                        if let Err(e) = self.call_nat(&chunk, k, ins, base, a, &proto, here) {
                            self.native_throw(e, pc, &proto, here)?;
                            continue 'reentry;
                        }
                    }
                    // ---- §6.4 tail calls ----------------------------
                    Op::TAILCALL => {
                        let callee_abs = base + a;
                        let n_args = self.arg_count(ins.b(), callee_abs + 1);
                        let site = Site::Code(&proto, here);
                        match self.stack[callee_abs].clone() {
                            // Only a bytecode function has a frame to
                            // replace, and it is exactly what the
                            // tree-walker trampolines: `Flow::TailCall` is
                            // built for `Value::Function` and nothing else.
                            Value::VmFunction(handle) => {
                                let handle = std::mem::ManuallyDrop::new(handle);
                                self.enter_tail_frame(handle, true, callee_abs + 1, n_args, &site)?;
                                continue 'reentry;
                            }
                            // A native, a constructor, anything else
                            // callable: no Saule frame to replace, so it is
                            // an ordinary call made right here and returned
                            // — word for word what `Stmt::Return` does.
                            other => {
                                self.call_native(&other, callee_abs, n_args, ALL_RESULTS, &site)?;
                                let n = self.arg_count(0, callee_abs);
                                if self.pop_frame(callee_abs, n) {
                                    return Ok(());
                                }
                                if self.frames.len() < entry_depth {
                                    self.results.clear();
                                    return Ok(());
                                }
                                continue 'reentry;
                            }
                        }
                    }
                    Op::TAILCALLK => {
                        let packed = self.extra_arg(code.as_ptr(), &mut pc);
                        let (tm, target) = crate::op::unpack_call(packed);
                        let n_args = self.arg_count(ins.b(), base + a);
                        let tc = Rc::clone(&self.shared.tables().chunks[tm]);
                        // SAFETY: held from the closure cache, which outlives
                        // the frame — see `Frame::owns_func`.
                        let handle = unsafe { super::frame::hold(self.closure_for(&tc, target)) };
                        let site = Site::Code(&proto, here);
                        self.enter_tail_frame(handle, false, base + a, n_args, &site)?;
                        continue 'reentry;
                    }
                    Op::TAILCALLS => {
                        let packed = self.extra_arg(code.as_ptr(), &mut pc);
                        let (cls, slot) = crate::op::unpack_static(packed);
                        let (tm, target) = match self
                            .shared
                            .tables()
                            .class_protos
                            .get(cls)
                            .and_then(|c| c.static_methods.get(slot).map(|t| (c.module, *t)))
                        {
                            Some(t) => t,
                            None => {
                                return Err(RuntimeError::Internal {
                                    message: format!(
                                        "internal: no static method {slot} on class {cls}"
                                    ),
                                    span: proto.span_at(here),
                                });
                            }
                        };
                        let n_args = self.arg_count(ins.b(), base + a);
                        let tc = Rc::clone(&self.shared.tables().chunks[tm]);
                        // SAFETY: held from the closure cache, which outlives
                        // the frame — see `Frame::owns_func`.
                        let handle = unsafe { super::frame::hold(self.closure_for(&tc, target)) };
                        let site = Site::Code(&proto, here);
                        self.enter_tail_frame(handle, false, base + a, n_args, &site)?;
                        continue 'reentry;
                    }
                    Op::RET0 => {
                        // `RET1`'s short way back, for a function that
                        // returns nothing — every method that only changes
                        // its object — to a caller that wants nothing or
                        // one value, which is then `nil`. What `pop_frame`
                        // does for the same frame, without the call and
                        // the copy of the frame out of the stack.
                        //
                        // Not when the profiler has a sample due: a loop
                        // that calls nothing is charged to its function
                        // when the function returns (`crate::sampling`),
                        // and `pop_frame` is where that is done.
                        let n = self.frames.len();
                        if n > entry_depth
                            && n >= 2
                            && self.open_upvals.is_empty()
                            && !crate::sampling::due()
                        {
                            // SAFETY: `n >= 2`.
                            let f = unsafe { self.frames.get_unchecked(n - 1) };
                            if f.n_ret <= 1 && !f.owns_func {
                                let (dst, wanted) = (f.ret_to as usize, f.n_ret);
                                // SAFETY: as in `RET1`: the frame owns
                                // nothing, so forgetting it skips no
                                // destructor.
                                unsafe { self.frames.set_len(n - 1) };
                                if wanted == 1 {
                                    self.set_reg(dst, Value::Nil);
                                }
                                // SAFETY: `n >= 2`, so a frame remains.
                                let f = unsafe { self.frames.get_unchecked(n - 2) };
                                if Rc::ptr_eq(&f.proto, &proto) {
                                    base = f.base as usize;
                                    pc = f.pc as usize;
                                    regs = self.stack.as_mut_ptr().wrapping_add(base);
                                    continue;
                                }
                                continue 'reentry;
                            }
                        }
                        if self.pop_frame(base, 0) {
                            return Ok(());
                        }
                        if self.frames.len() < entry_depth {
                            self.results.clear();
                            return Ok(());
                        }
                        continue 'reentry;
                    }
                    Op::RET1 => {
                        // The common return, without `pop_frame`'s call and
                        // its copy of the frame out of the stack: one value
                        // to a caller inside this activation that wants one,
                        // from a frame that owns no closure count, with no
                        // upvalue open anywhere to close.
                        let n = self.frames.len();
                        if n > entry_depth && n >= 2 && self.open_upvals.is_empty() {
                            // SAFETY: `n >= 2`.
                            let f = unsafe { self.frames.get_unchecked(n - 1) };
                            if f.n_ret == 1 && !f.owns_func {
                                let dst = f.ret_to as usize;
                                // SAFETY: the frame owns nothing — `owns_func`
                                // is false and its other handles are `Held` —
                                // so forgetting it instead of dropping it
                                // skips no destructor.
                                unsafe { self.frames.set_len(n - 1) };
                                // A number is returned by its parts, and
                                // left where it was: it is what the
                                // instruction before this one wrote
                                // (`Value::clone_parts`), and it owns
                                // nothing.
                                match *self.reg(base + a) {
                                    Value::Int(v) => self.set_reg(dst, Value::Int(v)),
                                    Value::Float(v) => self.set_reg(dst, Value::Float(v)),
                                    Value::Bool(v) => self.set_reg(dst, Value::Bool(v)),
                                    _ => {
                                        let v =
                                            std::mem::replace(self.reg_mut(base + a), Value::Nil);
                                        self.set_reg(dst, v);
                                    }
                                }
                                // Back into the same function — a recursive
                                // call returning — leaves code, constants and
                                // chunk as they are; only the frame moved.
                                // SAFETY: `n >= 2`, so a frame remains.
                                let f = unsafe { self.frames.get_unchecked(n - 2) };
                                if Rc::ptr_eq(&f.proto, &proto) {
                                    base = f.base as usize;
                                    pc = f.pc as usize;
                                    regs = self.stack.as_mut_ptr().wrapping_add(base);
                                    continue;
                                }
                                continue 'reentry;
                            }
                        }
                        if self.pop_frame(base + a, 1) {
                            return Ok(());
                        }
                        if self.frames.len() < entry_depth {
                            self.results.clear();
                            return Ok(());
                        }
                        continue 'reentry;
                    }
                    Op::RET => {
                        let n = self.arg_count(ins.b(), base + a);
                        if self.pop_frame(base + a, n) {
                            return Ok(());
                        }
                        if self.frames.len() < entry_depth {
                            self.results.clear();
                            return Ok(());
                        }
                        continue 'reentry;
                    }

                    // ---- §15.10 classes and instances --------------------
                    Op::NEW => {
                        let idx = ins.bx() as usize;
                        let Some(class) = self.shared.tables().classes.get(idx) else {
                            return Err(RuntimeError::Internal {
                                message: format!("internal: no class {idx} in this chunk"),
                                span: proto.span_at(here),
                            });
                        };
                        // One allocation of a `Vec<Value>` sized from the
                        // layout — replacing the per-field `String` clone
                        // plus hash insert the tree-walker pays (§8.6).
                        let inst = saule_runtime::value::InstanceObject::new(Rc::clone(class));
                        *self.reg_mut(base + a) = Value::Instance(Rc::new(RefCell::new(inst)));
                    }
                    // `obj.field!` — the read and the nil test in one word.
                    // The value is cloned **once**, straight into the
                    // destination, where `GETF` + `UNWRAPNIL` cloned it into
                    // a temp and then cloned it again out of it.
                    Op::GETFU => {
                        let slot = ins.c() as usize;
                        let v = match self.reg(base + ins.b() as usize) {
                            Value::Instance(i) => {
                                let i = i.borrow();
                                match i.fields.get(slot) {
                                    Some(v) => v.clone(),
                                    None => {
                                        return Err(field_slot_err(
                                            slot,
                                            i.fields.len(),
                                            &proto,
                                            here,
                                        ));
                                    }
                                }
                            }
                            other => return Err(operand_err(other, "instance", &proto, here)),
                        };
                        // The span is the `!`'s, so this blames the unwrap
                        // and not the field read that fed it.
                        if matches!(v, Value::Nil) {
                            return Err(RuntimeError::ForceUnwrapNil {
                                span: proto.span_at(here),
                            });
                        }
                        *self.reg_mut(base + a) = v;
                    }
                    Op::GETF => {
                        let slot = ins.c() as usize;
                        // An integer or a float is read out by its parts
                        // and written by them, after the instance is let
                        // go of (the register may be the one it is in):
                        // see `Value::clone_parts` for why by parts.
                        let v = match r!(ins.b() as usize) {
                            Value::Instance(i) => {
                                let i = i.borrow();
                                match i.fields.get(slot) {
                                    Some(Value::Int(n)) => {
                                        let n = *n;
                                        drop(i);
                                        w!(a, Value::Int(n));
                                        continue;
                                    }
                                    Some(Value::Float(f)) => {
                                        let f = *f;
                                        drop(i);
                                        w!(a, Value::Float(f));
                                        continue;
                                    }
                                    Some(v) => v.clone(),
                                    None => {
                                        return Err(field_slot_err(
                                            slot,
                                            i.fields.len(),
                                            &proto,
                                            here,
                                        ));
                                    }
                                }
                            }
                            other => return Err(operand_err(other, "instance", &proto, here)),
                        };
                        // What a field is read into is nearly always a
                        // temporary that held a number: see `set_reg`.
                        w!(a, v);
                        continue;
                    }
                    // `a.b?.c!.d` — every link in one instruction, and only
                    // the value at the end copied. See `FieldPath`.
                    Op::GETPATH => {
                        // SAFETY: the verifier proved `C < paths.len()` (§17).
                        let path = unsafe { proto.paths.get_unchecked(ins.c() as usize) };
                        if !self.path_into(base + a, base + ins.b() as usize, path, &proto) {
                            return Err(self.take_fault());
                        }
                    }
                    Op::SETF => {
                        let slot = ins.b() as usize;
                        let from = self.reg(base + ins.c() as usize);
                        // The VM's instance write, the counterpart of
                        // `InstanceObject::set_field`. See `saule_runtime::gc`.
                        saule_runtime::gc::on_store(from);
                        match self.reg(base + a) {
                            Value::Instance(i) => {
                                let mut i = i.borrow_mut();
                                let n = i.fields.len();
                                match i.fields.get_mut(slot) {
                                    // By its parts, when it is a number:
                                    // it is as often as not what the
                                    // instruction before this one wrote
                                    // (`Value::store_parts`).
                                    Some(dst) => dst.store_parts(from),
                                    None => return Err(field_slot_err(slot, n, &proto, here)),
                                }
                            }
                            other => return Err(operand_err(other, "instance", &proto, here)),
                        }
                    }
                    Op::ISA => {
                        let want = ins.c() as u32;
                        let yes = match self.reg(base + ins.b() as usize) {
                            Value::Instance(i) => self.is_a(&i.borrow().class, want),
                            _ => false,
                        };
                        *self.reg_mut(base + a) = Value::Bool(yes);
                    }
                    Op::GETSTAT | Op::GETSTATX => {
                        // `GETSTATX`: past the 255th class or slot, the two
                        // are packed in the `EXTRAARG` that follows.
                        let (cls, slot) = if op == Op::GETSTATX {
                            crate::op::unpack_static(self.extra_arg(code.as_ptr(), &mut pc))
                        } else {
                            (ins.b() as usize, ins.c() as usize)
                        };
                        let v = self
                            .shared
                            .tables()
                            .statics
                            .get(cls)
                            .and_then(|s| s.borrow().get(slot).cloned());
                        match v {
                            Some(v) => *self.reg_mut(base + a) = v,
                            None => {
                                return Err(RuntimeError::Internal {
                                    message: format!("internal: no static {slot} on class {cls}"),
                                    span: proto.span_at(here),
                                });
                            }
                        }
                    }
                    Op::SETSTAT | Op::SETSTATX => {
                        let (cls, slot) = if op == Op::SETSTATX {
                            crate::op::unpack_static(self.extra_arg(code.as_ptr(), &mut pc))
                        } else {
                            (ins.b() as usize, ins.c() as usize)
                        };
                        let v = (*self.reg(base + a)).clone();
                        match self.shared.tables().statics.get(cls).map(|s| {
                            let mut s = s.borrow_mut();
                            match s.get_mut(slot) {
                                Some(d) => {
                                    *d = v;
                                    true
                                }
                                None => false,
                            }
                        }) {
                            Some(true) => {}
                            _ => {
                                return Err(RuntimeError::Internal {
                                    message: format!("internal: no static {slot} on class {cls}"),
                                    span: proto.span_at(here),
                                });
                            }
                        }
                    }
                    Op::CALLM => {
                        // The receiver is `R[A]` and becomes the callee's
                        // `R[0]` — `self` is simply parameter 0 (§6.2), so
                        // the argument window needs no shuffling.
                        let recv = base + a;
                        let slot = ins.c() as usize;
                        let n_args = (ins.b() as usize).saturating_sub(1);
                        let hit = self.callee_packed(recv, slot, &proto, here);
                        if hit == super::call::NO_HIT {
                            return Err(self.take_fault());
                        }
                        let (tm, target) = ((hit >> 32) as usize, hit as u32);
                        self.frames.last_mut().expect("frame").pc = pc as u32;
                        // `self` counts as an argument: the frame starts at
                        // the receiver, not past it.
                        if self.enter_static(tm, target, recv as u32, n_args + 1, recv as u32, 1) {
                            return Err(self.stack_overflow(&Site::Code(&proto, here)));
                        }
                        continue 'reentry;
                    }
                    Op::CALLM_MR => {
                        // `CALLM` with the vtable slot displaced into
                        // `EXTRAARG`, which frees `C` to say how many
                        // results the call site wants. `CALLM` cannot: `C`
                        // *is* its slot. Emitted only where more or fewer
                        // than one result is asked for — a parallel `local`,
                        // or a `return` passing the callee's results through.
                        let slot = self.extra_arg(code.as_ptr(), &mut pc) as usize;
                        let recv = base + a;
                        // `B = 0` after an `UNPACK`: the arguments run from
                        // past the receiver to `top`.
                        let n_args = self.arg_count(ins.b(), recv + 1);
                        let n_ret = if ins.c() == 0 {
                            ALL_RESULTS
                        } else {
                            ins.c() - 1
                        };
                        let (tm, target) = self.vtable_lookup_cached(recv, slot, &proto, here)?;
                        self.frames.last_mut().expect("frame").pc = pc as u32;
                        if self.enter_static(
                            tm,
                            target,
                            recv as u32,
                            n_args + 1,
                            recv as u32,
                            n_ret,
                        ) {
                            return Err(self.stack_overflow(&Site::Code(&proto, here)));
                        }
                        continue 'reentry;
                    }
                    Op::CALLIF => {
                        // Interface dispatch: the receiver's class, one
                        // small-map probe into its itable, one vtable index
                        // (§8.4). `C` is already the interface's method
                        // slot, so `EXTRAARG` carries both the interface
                        // index and the result count, packed 8/16 exactly
                        // as `CALLK` packs its module — the same pressure
                        // that gives `CALLM` a second opcode in `CALLM_MR`.
                        let packed = self.extra_arg(code.as_ptr(), &mut pc);
                        let (c, iface) = ((packed >> 16) as u8, packed & 0xFFFF);
                        let recv = base + a;
                        let slot = ins.c() as usize;
                        let n_args = (ins.b() as usize).saturating_sub(1);
                        let n_ret = if c == 0 { ALL_RESULTS } else { c - 1 };
                        let hit = self.iface_callee_packed(recv, iface, slot, &proto, here);
                        if hit == super::call::NO_HIT {
                            return Err(self.take_fault());
                        }
                        let (tm, target) = ((hit >> 32) as usize, hit as u32);
                        self.frames.last_mut().expect("frame").pc = pc as u32;
                        if self.enter_static(
                            tm,
                            target,
                            recv as u32,
                            n_args + 1,
                            recv as u32,
                            n_ret,
                        ) {
                            return Err(self.stack_overflow(&Site::Code(&proto, here)));
                        }
                        continue 'reentry;
                    }
                    // `Main.fib(n - 1)` inside `Main.fib`: the frame running
                    // is the callee, so its proto, chunk and closure are
                    // copied rather than looked up.
                    Op::CALLSELF => {
                        let n_ret = if ins.c() == 0 {
                            ALL_RESULTS
                        } else {
                            ins.c() - 1
                        };
                        let dst = (base + a) as u32;
                        let n_args = (ins.b() as usize).saturating_sub(1);
                        if self.enter_self(pc as u32, dst, n_args, n_ret) {
                            return Err(self.stack_overflow(&Site::Code(&proto, here)));
                        }
                        // The same function, so the same code, constants and
                        // chunk: only where the frame starts and where it
                        // enters moved. Nothing `'reentry` re-derives
                        // changed, so it is skipped.
                        let f = self.frames.last().expect("frame");
                        base = f.base as usize;
                        pc = f.pc as usize;
                        regs = self.stack.as_mut_ptr().wrapping_add(base);
                        continue;
                    }
                    Op::CALLSTAT => {
                        let packed = self.extra_arg(code.as_ptr(), &mut pc);
                        let (cls, slot) = crate::op::unpack_static(packed);
                        // Resolved against the program-global class table, and
                        // loaded from the module that declared the class.
                        let (tm, target) = match self
                            .shared
                            .tables()
                            .class_protos
                            .get(cls)
                            .and_then(|c| c.static_methods.get(slot).map(|t| (c.module, *t)))
                        {
                            Some(t) => t,
                            None => {
                                return Err(RuntimeError::Internal {
                                    message: format!(
                                        "internal: no static method {slot} on class {cls}"
                                    ),
                                    span: proto.span_at(here),
                                });
                            }
                        };
                        // `B = 0` after an `UNPACK`, as `CALLK` reads it.
                        let n_args = self.arg_count(ins.b(), base + a);
                        self.frames.last_mut().expect("frame").pc = pc as u32;
                        let dst = (base + a) as u32;
                        let n_ret = if ins.c() == 0 {
                            ALL_RESULTS
                        } else {
                            ins.c() - 1
                        };
                        if self.enter_static(tm, target, dst, n_args, dst, n_ret) {
                            return Err(self.stack_overflow(&Site::Code(&proto, here)));
                        }
                        continue 'reentry;
                    }

                    // ---- §15.11 enums and `match` ------------------------
                    Op::VARIANT => {
                        let (e_idx, tag) = chunk.variant_refs[ins.bx() as usize];
                        let v = self
                            .shared
                            .tables()
                            .enums
                            .get(e_idx as usize)
                            .and_then(|e| e.variant_by_tag(tag).cloned());
                        match v {
                            Some(v) => *self.reg_mut(base + a) = Value::EnumVariant(v),
                            None => {
                                return Err(RuntimeError::Internal {
                                    message: format!(
                                        "internal: no singleton for enum {e_idx} tag {tag}"
                                    ),
                                    span: proto.span_at(here),
                                });
                            }
                        }
                    }
                    Op::NEWVAR => {
                        let packed = self.extra_arg(code.as_ptr(), &mut pc);
                        let n = (ins.b() as usize).saturating_sub(1);
                        self.new_variant(packed, n, base, a, &Site::Code(&proto, here))?;
                    }
                    Op::GETTAG => {
                        let t = match self.reg(base + ins.b() as usize) {
                            Value::EnumVariant(v) => v.tag as i64,
                            other => return Err(operand_err(other, "enum", &proto, here)),
                        };
                        *self.reg_mut(base + a) = Value::Int(t);
                    }
                    Op::SWITCHTAG => {
                        let table = &chunk.jump_tables[ins.bx() as usize];
                        let tag = match r!(a) {
                            Value::EnumVariant(v) => v.tag as usize,
                            other => return Err(operand_err(other, "enum", &proto, here)),
                        };
                        pc = table.targets.get(tag).copied().unwrap_or(table.default) as usize;
                        continue;
                    }
                    Op::SWITCH => {
                        let table = &chunk.jump_tables[ins.bx() as usize];
                        let tag = match self.reg(base + a) {
                            Value::Int(n) => *n,
                            other => return Err(operand_err(other, "integer", &proto, here)),
                        };
                        // One indexed jump regardless of arm count, where the
                        // tree-walker compares enum and variant *names* once
                        // per arm (§9.2).
                        pc = usize::try_from(tag)
                            .ok()
                            .and_then(|i| table.targets.get(i).copied())
                            .unwrap_or(table.default) as usize;
                    }
                    Op::JIFTAG => {
                        let t = match self.reg(base + a) {
                            Value::EnumVariant(v) => v.tag,
                            _ => u32::MAX,
                        };
                        if t == ins.b() as u32 {
                            pc += 1;
                        }
                    }
                    // `case Event.Click(x, y)` — a payload field, read in
                    // place. What `UNWRAP` + `GETARR` did, minus the copy of
                    // the payload table between them.
                    Op::GETPAY => {
                        // The field is in the variant itself; the table is
                        // only where something asked for `.value`.
                        if let Value::EnumVariant(ev) = r!(ins.b() as usize)
                            && let Some(field) = ev.field(ins.c() as usize)
                        {
                            let v = field.clone();
                            w!(a, v);
                            continue;
                        }
                        let v = match self.reg(base + ins.b() as usize) {
                            Value::EnumVariant(ev) => match ev.value() {
                                Some(Value::Table(t)) => {
                                    index_array(&t.borrow(), ins.c() as i64 + 1)
                                }
                                Some(other) => {
                                    return Err(operand_err(other, "table", &proto, here));
                                }
                                None => {
                                    let name = Value::Str(ev.variant_name.clone());
                                    return Err(operand_err(&name, "table", &proto, here));
                                }
                            },
                            other => return Err(operand_err(other, "enum", &proto, here)),
                        };
                        self.set_reg(base + a, v);
                    }
                    Op::UNWRAP => {
                        let v = match self.reg(base + ins.b() as usize) {
                            // A variant with no declared value answers with
                            // its own **name**, not nil — `read_member`'s
                            // rule for `.value`, and the reason
                            // `Direction.North.value` is `"North"`. This
                            // read nil until `GETFX` let `enums.sau` compile
                            // and `SAULE_DIFF=1` put the two side by side.
                            Value::EnumVariant(v) => v
                                .value()
                                .cloned()
                                .unwrap_or_else(|| Value::Str(v.variant_name.clone())),
                            other => return Err(operand_err(other, "enum", &proto, here)),
                        };
                        *self.reg_mut(base + a) = v;
                    }

                    // ---- §15.15 errors -----------------------------------
                    Op::THROW => {
                        let v = (*self.reg(base + a)).clone();
                        // What is thrown is an `Error`. The checker has
                        // said so wherever it could tell; this is for the
                        // value it could not place, an `any`.
                        if !self.is_error(&v) {
                            return Err(self.not_an_error(&v, proto.span_at(here)));
                        }
                        self.frames.last_mut().expect("frame").pc = pc as u32;
                        // Returning at all means a handler took it — an
                        // unhandled throw leaves through the `?`. Re-enter with
                        // the frame and pc the handler restored.
                        self.unwind(v, &proto, here)?;
                        continue 'reentry;
                    }
                    // ---- §8.5 dynamic member dispatch --------------------
                    //
                    // The escape hatch that makes an unproved receiver safe.
                    // Both defer to the runtime's member logic
                    // (`saule_runtime::members`), the one place instance
                    // fields, methods, statics, enum variants, file handles
                    // and their error messages are decided by name — the
                    // same rule `ARITHX` follows with `ops::binary`.
                    //
                    // §8.5's inline cache would collapse the common
                    // monomorphic case to a slot load; that is Phase 5, with
                    // a benchmark. Correct first.
                    Op::GETFX | Op::GETFXW => {
                        // `GETFXW`: the name's constant index past 255, in
                        // the `EXTRAARG` that follows (#170).
                        let k = if op == Op::GETFXW {
                            self.extra_arg(code.as_ptr(), &mut pc) as usize
                        } else {
                            ins.c() as usize
                        };
                        let key = chunk.constants[k].clone();
                        let Value::Str(name) = &key else {
                            return Err(RuntimeError::Internal {
                                message: "internal: GETFX key is not a string".into(),
                                span: proto.span_at(here),
                            });
                        };
                        let recv = (*self.reg(base + ins.b() as usize)).clone();
                        let span = proto.span_at(here);
                        let v = self
                            .foreign(|_| saule_runtime::members::read_member(&recv, name, span))?;
                        *self.reg_mut(base + a) = v;
                    }
                    Op::SETFX | Op::SETFXW => {
                        // The write counterpart of `GETFX`, deferring to
                        // `members::write_member` for the same reason: an
                        // instance field, a class static and a table key are
                        // three different writes, decided in one place.
                        let k = if op == Op::SETFXW {
                            self.extra_arg(code.as_ptr(), &mut pc) as usize
                        } else {
                            ins.b() as usize
                        };
                        let key = chunk.constants[k].clone();
                        let Value::Str(name) = &key else {
                            return Err(RuntimeError::Internal {
                                message: "internal: SETFX key is not a string".into(),
                                span: proto.span_at(here),
                            });
                        };
                        let recv = (*self.reg(base + a)).clone();
                        let v = (*self.reg(base + ins.c() as usize)).clone();
                        let span = proto.span_at(here);
                        self.foreign(|_| {
                            saule_runtime::members::write_member(&recv, name, v, span)
                        })?;
                    }
                    Op::CALLMX => {
                        let k = self.extra_arg(code.as_ptr(), &mut pc);
                        if let Err(e) = self.call_member_by_name(
                            k,
                            ins,
                            base,
                            a,
                            &chunk,
                            &Site::Code(&proto, here),
                            pc,
                        ) {
                            // A yield is on its way out and has thrown
                            // nothing. Named again here, and not handed
                            // on: an error is eleven words, and passed
                            // through `native_throw` and back all eleven
                            // were copied twice to carry the one that
                            // says which error it is.
                            if matches!(e, RuntimeError::Yield) {
                                return Err(RuntimeError::Yield);
                            }
                            self.native_throw(e, pc, &proto, here)?;
                            continue 'reentry;
                        }
                    }

                    // ---- §19 variadic parameters -------------------------
                    // Everything the caller passed from `A` onward becomes an
                    // array-style table, matching what `bind_params` collects
                    // into `variadic_values`. A call that passed nothing extra
                    // gets an empty table, not nil — the parameter is always a
                    // table.
                    Op::VARARG => self.vararg(base, a),
                    Op::UNPACK => {
                        if let Err(e) = self.unpack(base, a, &Site::Code(&proto, here)) {
                            self.native_throw(e, pc, &proto, here)?;
                            continue 'reentry;
                        }
                    }
                    Op::SELFFUNC => {
                        // The frame's own handle — no allocation, no cell,
                        // and therefore no cycle. See the opcode's doc.
                        let f = Rc::clone(&self.frames.last().expect("frame").func);
                        *self.reg_mut(base + a) = Value::VmFunction(f);
                    }
                    Op::NVALS => {
                        // How many values the call left in the window at
                        // `B`. `store_results` set `top` to one past the
                        // last of them when the caller asked for all, so
                        // the count is the distance from the window base —
                        // saturating, because a callee that returned
                        // nothing leaves `top` below it.
                        let win = base + ins.b() as usize;
                        let top = self.frames.last().expect("frame").top as usize;
                        *self.reg_mut(base + a) = Value::Int(top.saturating_sub(win) as i64);
                    }
                    Op::CHKTY => {
                        let ok = self.type_matches(&chunk, base + ins.b() as usize, ins.c() as u32);
                        *self.reg_mut(base + a) = Value::Bool(ok);
                    }

                    // ---- not yet implemented ------------------------------
                    // Classes, enums/`match`, `try`/`catch`, `for … in`, and
                    // the dynamic arithmetic fallback are Phase 3 (§21.4).
                    other => {
                        return Err(RuntimeError::Unsupported {
                            thing: other.name(),
                            span: proto.span_at(here),
                        });
                    }
                }
                // Whatever ran may have grown the stack, which moves it, or
                // changed `base`. The arms that can do neither skip this.
                regs = self.stack.as_mut_ptr().wrapping_add(base);
            }
        }
    }
}
