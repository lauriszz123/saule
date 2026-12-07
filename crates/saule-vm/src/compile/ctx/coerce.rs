//! Binding arguments to parameters, and values to declared types (§19).
//!
//! Saule resolves named and defaulted arguments at *compile* time, so a
//! call site emits a plain positional call. Declared types are the other
//! half: an `integer` parameter handed a `float` gets its conversion
//! emitted here rather than tested for at run time.

use std::ops::Range;
use std::rc::Rc;

use crate::compile::CompileError;
use crate::op::{Instruction, Op};

use super::Compiler;

impl Compiler<'_> {
    /// Emit per-arity entry stubs for a callee's defaulted parameters
    /// (§19), and hand back the `entries` table.
    ///
    /// Call sites do nothing for a default: `CALLK` pushes a frame and jumps
    /// to `proto.entry_for(n_args)`, and the stub the arity lands on fills in
    /// what was not passed. Zero cost when every argument was supplied,
    /// because that entry point *is* the body.
    ///
    /// **Defaults are evaluated in the callee's frame**, which §19 calls the
    /// one genuine correctness trap here. Stubs get that right by
    /// construction: parameter `k`'s default compiles into register `k` of
    /// the callee, so a default that mentions an earlier parameter —
    /// `fn f(a: integer, b: integer = a * 2)` — reads the register holding
    /// `a`, exactly as `bind_params` reads the callee's scope. Compiling the
    /// default at the *call site* instead would have resolved `a` against
    /// the caller.
    ///
    /// The stubs fall through into one another, so entering at arity `k`
    /// fills `k`, `k+1`, … and then runs the body — one instruction stream,
    /// no jumps.
    /// `base` is the register (and argument index) the *first* written
    /// parameter occupies: 1 for an instance method, whose register 0 is
    /// `self` and whose `self` counts as an argument, and 0 otherwise.
    pub fn param_entries(
        &mut self,
        params: &[saule_ast::Param],
        base: u16,
        span: &Range<usize>,
    ) -> Result<Vec<u32>, CompileError> {
        // A variadic parameter gathers the surplus arguments into a table,
        // and it has to happen however the frame was entered — so it is the
        // proto's *first* instruction, before any default stub.
        if let Some(i) = params.iter().position(|p| p.variadic) {
            // `bind_params` rejects both of these at run time; refusing here
            // keeps the compiler from emitting code for a signature the
            // other engine would not accept.
            if i + 1 != params.len() || params.iter().filter(|p| p.variadic).count() > 1 {
                return Err(CompileError::unsupported(
                    "a variadic parameter that is not the last one",
                    span.clone(),
                ));
            }
            // Mixing the two would need an entry stub per arity that also
            // re-gathers, and nothing in the corpus does it.
            if params.iter().any(|p| p.default.is_some()) {
                return Err(CompileError::unsupported(
                    "a signature with both a default and a variadic parameter",
                    span.clone(),
                ));
            }
            let a = self.reg8(base + i as u16, span)?;
            self.emit(Instruction::abc(Op::VARARG, a, 0, 0), span);
            self.f.variadic_param = Some(Rc::from(params[i].name.as_str()));
            // No defaults, so every arity enters at 0 — which is the
            // `VARARG` just emitted.
            return Ok(Vec::new());
        }
        let Some(first_default) = params.iter().position(|p| p.default.is_some()) else {
            // Nothing defaulted: `entry_for` falls back to 0 for every
            // arity, which is the body.
            return Ok(Vec::new());
        };
        let base = base as usize;
        let n_params = base + params.len();
        // The gap mask is an `i64`, one bit per parameter. No corpus
        // signature comes near this, and refusing beats a silently dropped
        // bit.
        if params.len() > 63 {
            return Err(CompileError::unsupported(
                "a signature with more than 63 parameters and a default",
                span.clone(),
            ));
        }
        // One index past the arities: `entries[n_params + 1]` is the
        // gap-filling entry built below.
        let mut entries = vec![0u32; n_params + 2];

        // **pc 0 has to keep meaning "fill every default".** `entry_for`
        // falls back to it for any arity this table does not cover, and the
        // gap stub immediately below would read a mask register such a
        // caller never wrote. One jump buys that back, and nothing
        // well-typed ever executes it: every arity a checked call can
        // produce has an explicit entry.
        let over_arity = self.emit_jump(Op::JMP, 0, span);

        // ── The gap-filling entry (§19) ─────────────────────────────────
        //
        // Reached only from a call site that skipped a defaulted parameter
        // with supplied parameters *after* it — `VStack(alignment: …,
        // sizing: …, children: …)` over a signature whose second parameter
        // is `distribution: Distribution = Distribution.Start`. The
        // per-arity stubs cannot express that: they fill a *suffix*, and
        // there is no arity meaning "fill slot 1 but not slot 2".
        //
        // So the caller says which slots it left behind. `R[n_params]` — one
        // register past the declared parameters, passed as an extra
        // argument, which is why this entry sits at arity `n_params + 1` —
        // holds a bitmask of exactly those slots. Every other slot is a real
        // argument and must not be touched, which is what rules out testing
        // the slot itself for `nil`: an explicitly passed `nil` is a value,
        // not an absence, and `bind_params` treats it as one.
        //
        // The defaults still run here, in the callee's frame, in parameter
        // order — so `b: integer = a * 2` reads the register holding `a`
        // whether `a` was passed or defaulted, exactly as the chain below
        // does and exactly as `bind_params` does.
        entries[n_params + 1] = self.f.label_here() as u32;
        let mask = self.alloc(span)?;
        debug_assert_eq!(
            mask as usize, n_params,
            "the mask register must be the one the caller passes as its extra argument"
        );
        let maskr = self.reg8(mask, span)?;
        let m = self.mark();
        let bit = self.alloc(span)?;
        let test = self.alloc(span)?;
        let (bitr, testr) = (self.reg8(bit, span)?, self.reg8(test, span)?);
        for (k, p) in params.iter().enumerate() {
            let Some(d) = &p.default else { continue };
            let kbit = self.constant(saule_runtime::Value::Int(1i64 << k), span)?;
            self.emit(Instruction::abx(Op::LOADK, bitr, kbit), span);
            self.emit(Instruction::abc(Op::BAND, testr, maskr, bitr), span);
            // `JNEII` skips the next instruction when the bit is set, so the
            // jump *over* the default is taken exactly when the caller
            // supplied that slot.
            self.emit(Instruction::abc(Op::JNEII, testr, 0, 0), span);
            let supplied = self.emit_jump(Op::JMP, 0, span);
            self.expr_to(d, (base + k) as u16)?;
            self.patch_here(supplied)?;
        }
        self.free_to(m);
        let to_body = self.emit_jump(Op::JMP, 0, span);

        // ── The per-arity chain ─────────────────────────────────────────
        self.patch_here(over_arity)?;
        for (k, p) in params.iter().enumerate().skip(first_default) {
            entries[base + k] = self.f.label_here() as u32;
            // A parameter after the first defaulted one with no default of
            // its own keeps whatever `push_frame` left — `nil` — which is
            // what a nullable parameter should get anyway (§19 step 5).
            if let Some(d) = &p.default {
                self.expr_to(d, (base + k) as u16)?;
            }
        }
        // Every arity at or below the first default enters the same place:
        // a call missing a *required* argument is a typecheck error, so this
        // only decides what an unchecked caller sees, and "fill every
        // default" is the sane answer.
        let first_pc = entries[base + first_default];
        for e in entries.iter_mut().take(base + first_default) {
            *e = first_pc;
        }
        // Full arity: straight to the body — and the gap entry's jump lands
        // here too, so both routes run `coerce_params` once.
        entries[n_params] = self.f.label_here() as u32;
        self.patch_here(to_body)?;
        Ok(entries)
    }

    /// Coerce every parameter whose declared type asks for it (§`coerce.rs`).
    ///
    /// **Emitted after the default entry stubs, and that placement is the
    /// point.** `entries[n_params]` is recorded at the end of
    /// `param_entries`, so a full-arity call enters exactly here, and the
    /// stubs for the lower arities fall through into it. One copy therefore
    /// covers every way the frame can be entered — a coercion at pc 0 would
    /// be jumped straight over by any call that lands on a stub.
    ///
    /// `base` matches `param_entries`: 1 for an instance method, whose
    /// register 0 is `self`.
    pub fn coerce_params(
        &mut self,
        params: &[saule_ast::Param],
        base: u16,
        span: &Range<usize>,
    ) -> Result<(), CompileError> {
        for (i, p) in params.iter().enumerate() {
            // A variadic parameter is a table of the surplus arguments, not
            // a slot with a declared element type, so it never coerces.
            if p.variadic {
                continue;
            }
            self.coerce_to_declared(base + i as u16, Some(&p.ty), span)?;
        }
        Ok(())
    }

    /// `Assignable<T>`: build the declared class from a bare value, in place.
    ///
    /// The tree-walker does this in `eval/coerce.rs::to_declared`, and this
    /// is that function expressed as code rather than a call — the one place
    /// the "reuse rather than reimplement" rule cannot be followed, because
    /// `to_declared` needs an `Environment` to resolve the class name and the
    /// VM has a class *table* instead. So the decisions it makes at run time
    /// are made here at compile time, and only the two it cannot make
    /// statically are emitted as branches:
    ///
    /// * a declared type that is not a `Named` class, a class that does not
    ///   implement `Assignable`, or one with no `of` static — decided here,
    ///   emitting nothing at all;
    /// * `nil`, which fills a nullable slot on its own terms, and a value
    ///   that is *already* an instance of the class — the overwhelmingly
    ///   common case, and the one `to_declared` also keeps free.
    ///
    /// `Type::Nullable` is stripped first: `Text?` names the same target for
    /// a non-nil value.
    ///
    /// Emits nothing when no conversion can apply, so callers wrap a binding
    /// unconditionally, exactly as they do in the tree-walker.
    pub fn coerce_to_declared(
        &mut self,
        r: u16,
        declared: Option<&saule_ast::Type>,
        span: &Range<usize>,
    ) -> Result<(), CompileError> {
        fn strip(t: &saule_ast::Type) -> &saule_ast::Type {
            match t {
                saule_ast::Type::Nullable(inner) => strip(inner),
                other => other,
            }
        }
        let Some(saule_ast::Type::Named(name)) = declared.map(strip) else {
            return Ok(());
        };
        // A module-level `local Text = {…}` must not make the class's `of`
        // fire on a slot declared as that local's type. Trap 1.
        if !self.not_shadowed(name) {
            return Ok(());
        }
        let Some(idx) = self.layouts.get(name) else {
            // No compiled layout: a class from a native package. Its `of` is
            // a symbol in a shared library rather than a proto in this chunk,
            // so there is no static slot for `CALLSTAT` and the conversion
            // goes out by name instead.
            return self.coerce_via_named_of(r, name, span);
        };
        if !self.chunk.classes[idx as usize].assignable {
            return Ok(());
        }
        let Some((sclass, sslot)) = self.static_method_of(name, saule_ast::ops::ASSIGNABLE.method)
        else {
            return Ok(());
        };

        let ra = self.reg8(r, span)?;
        // nil → leave it alone. `JNIL` skips the next instruction when the
        // value is nil, so the jump past the bail-out is what runs for a
        // *non*-nil value.
        self.emit(Instruction::abc(Op::JNIL, ra, 0, 0), span);
        let not_nil = self.emit_jump(Op::JMP, 0, span);
        let keep_nil = self.emit_jump(Op::JMP, 0, span);
        self.patch_here(not_nil)?;

        // Already an instance of the class → leave it alone.
        let m = self.mark();
        let isa = self.alloc(span)?;
        let ia = self.reg8(isa, span)?;
        let cidx = u8::try_from(idx).map_err(|_| CompileError::Unsupported {
            thing: "an `Assignable` class past the 256th in a program",
            span: span.clone(),
        })?;
        self.emit(Instruction::abc(Op::ISA, ia, ra, cidx), span);
        // `TEST` skips the next instruction when truthiness matches `C`, so
        // with `C = 0` an instance skips the jump into the conversion.
        self.emit(Instruction::abc(Op::TEST, ia, 0, 0), span);
        let convert = self.emit_jump(Op::JMP, 0, span);
        let keep_isa = self.emit_jump(Op::JMP, 0, span);
        self.free_to(m);
        self.patch_here(convert)?;

        // `C.of(value)` — an ordinary static call, into a fresh window whose
        // single result lands back in `r`.
        let m2 = self.mark();
        let base = self.alloc_n(1, span)?;
        self.move_result(r, base, span)?;
        let ba = self.reg8(base, span)?;
        self.emit(Instruction::abc(Op::CALLSTAT, ba, 2, 2), span);
        self.emit(
            Instruction::ax_of(Op::EXTRAARG, crate::op::pack_static(sclass, sslot as u32)),
            span,
        );
        self.move_result(base, r, span)?;
        self.free_to(m2);

        self.patch_here(keep_nil)?;
        self.patch_here(keep_isa)?;
        Ok(())
    }

    /// `Assignable` for a class the compiler has no layout for — a native
    /// package's.
    ///
    /// Two differences from the compiled path above, both forced:
    ///
    /// * **The call goes out by name.** `CALLMX` with the class in the
    ///   receiver slot reaches a static, because dispatching a member call on
    ///   a `Value::Class` *is* the static lookup.
    /// * **There is no `ISA` guard.** `ISA` takes a compiled class index and
    ///   a native class has none, so "is it already one?" cannot be asked
    ///   here. Instead `of` is called for every non-nil value and the package
    ///   answers the question itself — which it must do by returning the
    ///   *same object* when handed one, or `local b: C = a` would deep-copy
    ///   where the language promises an alias.
    ///
    /// Emits nothing unless the class really declares `Assignable` and has an
    /// `of` static, so a native class with an unrelated `of` is left alone.
    fn coerce_via_named_of(
        &mut self,
        r: u16,
        name: &str,
        span: &Range<usize>,
    ) -> Result<(), CompileError> {
        let contract = saule_ast::ops::ASSIGNABLE;
        if !saule_semantic::class_implements(name, contract.interface) {
            return Ok(());
        }
        if saule_semantic::lookup_method(name, contract.method).is_none() {
            return Ok(());
        }
        // The class value, as a compile-time constant.
        //
        // **Not** a module slot: a native package's exports are folded into
        // constants at compile time and never reach one, so `GETMOD` here
        // would read a slot nothing writes and quietly load `nil` — which it
        // did, and `program.rs` warns about exactly that above `Imported`.
        let Some(class_value) = self.native_imports.get(name).cloned() else {
            return Ok(());
        };

        let ra = self.reg8(r, span)?;
        // nil fills a nullable slot on its own terms, exactly as above.
        self.emit(Instruction::abc(Op::JNIL, ra, 0, 0), span);
        let not_nil = self.emit_jump(Op::JMP, 0, span);
        let keep_nil = self.emit_jump(Op::JMP, 0, span);
        self.patch_here(not_nil)?;

        let m = self.mark();
        // `CALLMX` lays out the receiver at `A` and the arguments after it.
        let base = self.alloc_n(2, span)?;
        let ba = self.reg8(base, span)?;
        // Dispatching a member call on a `Value::Class` *is* the static
        // lookup, so the class in the receiver slot reaches `of`.
        let k = self.constant(class_value, span)?;
        self.emit(Instruction::abx(Op::LOADK, ba, k), span);
        self.move_result(r, base + 1, span)?;
        let key = self.constant(
            saule_runtime::Value::Str(saule_runtime::value::SauleStr::new(
                contract.method.to_string(),
            )),
            span,
        )?;
        self.emit(
            Instruction::abc(
                Op::CALLMX,
                ba,
                2,
                crate::compile::expr::results::Want::Fixed(1).c(),
            ),
            span,
        );
        self.emit(Instruction::ax_of(Op::EXTRAARG, key as u32), span);
        self.move_result(base, r, span)?;
        self.free_to(m);

        self.patch_here(keep_nil)?;
        Ok(())
    }
}
