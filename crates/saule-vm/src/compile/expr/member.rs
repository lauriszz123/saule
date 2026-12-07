//! `a.b` and `a[b]`: reads, writes, and what a member turned out to be.
//!
//! A member access is only an indexed load when the receiver's class was
//! proved. Everything else — an unproved receiver, a table key, a static
//! reached through an instance — takes a different opcode, and
//! [`MemberAccess`] is the resolved answer that picks it.

use std::ops::Range;

use saule_ast::{Expr, Spanned};
use saule_runtime::Value;

use super::super::ctx::Compiler;
use super::CompileError;
use crate::op::{Instruction, Op};

/// What `obj.name` turned out to be, once resolved against a proved class.
///
/// A `static` field can be reached through an instance as well as through
/// the class, so "member read" covers both shapes and the difference is
/// which opcode loads it.
#[derive(Debug, Clone, Copy)]
pub(crate) enum MemberAccess {
    Field(u16),
    Static(crate::chunk::StaticSlot),
}

impl Compiler<'_> {
    /// `obj.name`, or `obj.name!` when `unwrap_at` carries the `!`'s span.
    ///
    /// Fusing the force-unwrap in is worth a parameter for the reason
    /// [`index_to`](Self::index_to) takes the same one: a nullable field is
    /// how a link in an object graph is declared, so `node.next!` is not a
    /// special case but how walking one is written. See [`Op::GETFU`].
    ///
    /// Only an instance **field** fuses — [`member_read`](Self::member_read)
    /// says whether it did, and everything else gets a plain `UNWRAPNIL` on
    /// top of whichever opcode reached the member.
    pub(crate) fn member_to(
        &mut self,
        e: &Spanned<Expr>,
        obj: &Spanned<Expr>,
        name: &str,
        dst: u16,
        unwrap_at: Option<&std::ops::Range<usize>>,
    ) -> Result<(), CompileError> {
        if self.member_read(e, obj, name, dst, unwrap_at)? {
            return Ok(());
        }
        // The member was reached by an opcode with no fused form. `B` and
        // `A` are the same register: the test reads the value just written
        // and writes it straight back.
        if let Some(bang) = unwrap_at {
            let a = self.reg8(dst, bang)?;
            self.emit(Instruction::abc(Op::UNWRAPNIL, a, a, 0), bang);
        }
        Ok(())
    }

    /// [`member_to`](Self::member_to)'s body: emit the read, and report
    /// whether it fused the `!` in itself.
    fn member_read(
        &mut self,
        e: &Spanned<Expr>,
        obj: &Spanned<Expr>,
        name: &str,
        dst: u16,
        unwrap_at: Option<&std::ops::Range<usize>>,
    ) -> Result<bool, CompileError> {
        let span = &e.span;
        let a = self.reg8(dst, span)?;

        // `self.count` inside a `static fn`. There, `self` denotes the
        // **class** — `call_static_method_multi` binds it to
        // `Value::Class` — so this is a static read, resolved at compile
        // time. Which also means the VM never needs a class in a register:
        // `self` bare in a static method is still refused, and no fixture
        // asks for it.
        if matches!(obj.value, Expr::Self_)
            && !self.f.in_method
            && let Some(class) = self.f.current_class
            && let Some(&s) = self.chunk.classes[class as usize].sindex.get(name)
        {
            self.emit_getstat(a, s, span);
            return Ok(false);
        }

        // `Status.Alive` — a singleton variant reference.
        if let Expr::Ident(en) = &obj.value
            && self.not_shadowed(en)
            && let Some(e_idx) = self.layouts.enum_of(en)
            && let Some(&tag) = self.chunk.enums[e_idx as usize].by_name.get(name)
        {
            self.variant_ref_to(e_idx, tag, dst, span)?;
            return Ok(false);
        }

        // `Counter.total` — the receiver is a type name, not a value. No
        // subclass ambiguity here: the class is named outright.
        if let Some(class) = self.class_named_by(obj)
            && let Some(&s) = self.chunk.classes[class as usize].sindex.get(name)
        {
            self.emit_getstat(a, s, span);
            return Ok(false);
        }

        // `Math.pi`, `Os.sep`, `IoMode.Write` — a stdlib member holding a
        // value. The prelude is fixed before a program runs, so this is
        // resolved to the value itself and the read costs one `LOADK` —
        // the same compile-time resolution `String.len` already gets on the
        // call path, applied to members that are not functions.
        //
        // Gated on the **resolver's** classification, not on a hand-rolled
        // "is it a local, a class, an enum" check. A top-level `local Math`
        // is a *module slot* rather than a frame local, so `f.lookup` misses
        // it — and folding then read the stdlib's `pi` where the program
        // meant its own table. The resolver already answers "what is this
        // name", and `Prelude` is the only answer that may be folded.
        if let Expr::Ident(recv) = &obj.value
            && !self.mutated_receivers.contains(recv)
            && let Some(v) = self.prelude_member(obj.id, recv, name)
        {
            let k = self.constant(v, span)?;
            self.emit(Instruction::abx(Op::LOADK, a, k), span);
            return Ok(false);
        }

        // `variant.value` — the payload a valued variant carries. Not a
        // field: an enum variant has no layout, so this is `UNWRAP`.
        if name == "value"
            && self
                .ty_name(obj.id)
                .is_some_and(|t| self.layouts.enum_of(t).is_some())
        {
            let m = self.mark();
            let r = self.expr_tmp(obj)?;
            let b = self.reg8(r, span)?;
            self.emit(Instruction::abc(Op::UNWRAP, a, b, 0), span);
            self.free_to(m);
            return Ok(false);
        }

        // `p.health` where the front end proved `p`'s class: one indexed
        // load. Without a proved class there is no safe slot to use — a
        // wrong one reads a different field silently — so it is refused
        // rather than guessed.
        // `t.foo` on a table is `t["foo"]` — Lua-style sugar, and a miss is
        // `nil` rather than an error, so it is a safe probe (`members.rs`).
        // Nothing to do with field slots.
        if matches!(self.types.get(&obj.id), Some(saule_ast::Type::Table { .. })) {
            let m = self.mark();
            let r = self.expr_tmp(obj)?;
            let key = self.constant(
                Value::Str(saule_runtime::value::SauleStr::new(name.to_string())),
                span,
            )?;
            let strict = unwrap_at.is_none() && self.read_is_strict(e, obj);
            self.map_key_read(dst, r, key, span, strict)?;
            self.free_to(m);
            return Ok(false);
        }

        // No proved class: `GETFX` asks the tree-walker's own `read_member`
        // at run time (§8.5). A missing type selects the dynamic form; it is
        // never a wrong opcode.
        let Some(class) = self.class_of_expr(obj) else {
            let m = self.mark();
            let r = self.expr_tmp(obj)?;
            let key = self.constant(
                Value::Str(saule_runtime::value::SauleStr::new(name.to_string())),
                span,
            )?;
            let Ok(kc) = u8::try_from(key) else {
                return Err(CompileError::unsupported(
                    "a dynamic member name past the 256-constant window",
                    span.clone(),
                ));
            };
            let (a, b) = (self.reg8(dst, span)?, self.reg8(r, span)?);
            self.emit(Instruction::abc(Op::GETFX, a, b, kc), span);
            self.free_to(m);
            return Ok(false);
        };
        let Some(access) = self.member_access(class, name) else {
            return Err(CompileError::unsupported(
                "a member that is neither an instance field nor a static",
                span.clone(),
            ));
        };
        // The receiver is evaluated even when the answer is a static: the
        // tree-walker evaluates it too, and it may have side effects.
        //
        // A receiver already in a register is read where it is. One operand,
        // so there is nothing evaluated between the read and the load and
        // the purity question `binary_to` has to ask does not arise here.
        // This is `oop`'s hottest pair: `MOVE r 0` then `GETF`, 2,000,002
        // times, for a `self` that never left register 0.
        let in_place = self.operand_is_pure(obj);
        let m = self.mark();
        let r = self.operand_to_reg(obj, in_place)?;
        let b = self.reg8(r, span)?;
        // `obj.field!` is one `GETFU`. A *static* read is not fused: it
        // goes through `GETSTAT`, which has no unwrapping form and no
        // measured pair asking for one.
        let fused = match (unwrap_at, access) {
            (Some(bang), MemberAccess::Field(slot)) => {
                self.emit(Instruction::abc(Op::GETFU, a, b, slot as u8), bang);
                true
            }
            _ => {
                self.emit_member_load(access, a, b, span);
                false
            }
        };
        self.free_to(m);
        Ok(fused)
    }

    /// Whether the table read `e` (`obj[k]`, `obj.name`) has to find an
    /// element: it is read as the element type, and nothing around it takes
    /// a `nil`.
    ///
    /// The typechecker marks the reads that may answer `nil`
    /// ([`TypeTable::nil_ok`](saule_typeck::TypeTable::nil_ok)): under `??`,
    /// `!`, `?.`, `== nil`, a condition, or headed for a nullable slot. A
    /// table declared with nullable elements (`table<K, V?>`) answers `nil`
    /// by its type. Every other read is of a `V`, and a key the table does
    /// not have is an error at the read (`GETIDXS`), so that no register
    /// proved `V` holds the `nil` a missing key reads as.
    ///
    /// Only for the read written `e` itself: the read inside `t?[k]` is
    /// compiled with the `?[` node, which is nullable whatever it finds.
    pub(crate) fn read_is_strict(&self, e: &Spanned<Expr>, obj: &Spanned<Expr>) -> bool {
        if !matches!(e.value, Expr::Index { .. } | Expr::Member { .. }) {
            return false;
        }
        if self.types.nil_ok(e.id) {
            return false;
        }
        !matches!(
            self.types.get(&obj.id),
            Some(saule_ast::Type::Table { value, .. })
                if matches!(**value, saule_ast::Type::Nullable(_))
        )
    }

    /// `R[dst] := R[table][K[key]]` — a table read on a constant key.
    ///
    /// `GETMAPK` carries the constant index in its 8-bit `C`, so a key
    /// interned past 255 does not fit. Rather than cap a module at 256
    /// constants — which any real program reaches, on an operation as
    /// ordinary as `t.name` — the key is materialised into a register and
    /// the general `GETIDX` does the read. One extra instruction, no cliff.
    pub(crate) fn map_key_read(
        &mut self,
        dst: u16,
        table: u16,
        key: u16,
        span: &Range<usize>,
        strict: bool,
    ) -> Result<(), CompileError> {
        let (a, b) = (self.reg8(dst, span)?, self.reg8(table, span)?);
        let (keyed, indexed) = if strict {
            (Op::GETMAPKS, Op::GETIDXS)
        } else {
            (Op::GETMAPK, Op::GETIDX)
        };
        if let Ok(c) = u8::try_from(key) {
            self.emit(Instruction::abc(keyed, a, b, c), span);
            return Ok(());
        }
        let m = self.mark();
        let k = self.alloc(span)?;
        let kr = self.reg8(k, span)?;
        self.emit(Instruction::abx(Op::LOADK, kr, key), span);
        self.emit(Instruction::abc(indexed, a, b, kr), span);
        self.free_to(m);
        Ok(())
    }

    /// `R[table][K[key]] := R[value]`, with the same 8-bit escape hatch as
    /// [`Self::map_key_read`] — `SETMAPK` holds the key index in `B`.
    pub(crate) fn map_key_write(
        &mut self,
        table: u16,
        key: u16,
        value: u16,
        span: &Range<usize>,
    ) -> Result<(), CompileError> {
        let (a, c) = (self.reg8(table, span)?, self.reg8(value, span)?);
        if let Ok(b) = u8::try_from(key) {
            self.emit(Instruction::abc(Op::SETMAPK, a, b, c), span);
            return Ok(());
        }
        let m = self.mark();
        let k = self.alloc(span)?;
        let kr = self.reg8(k, span)?;
        self.emit(Instruction::abx(Op::LOADK, kr, key), span);
        self.emit(Instruction::abc(Op::SETIDX, a, kr, c), span);
        self.free_to(m);
        Ok(())
    }

    /// How `obj.name` resolves against a class the front end proved.
    ///
    /// `None` means "refuse", never "guess" — including the one case where
    /// the static answer would depend on the receiver's *runtime* class
    /// rather than its declared one.
    pub(crate) fn member_access(
        &self,
        class: crate::chunk::ClassIdx,
        name: &str,
    ) -> Option<MemberAccess> {
        let proto = &self.chunk.classes[class as usize];
        if let Some(slot) = proto.layout.slot(name) {
            return Some(MemberAccess::Field(slot));
        }
        let s = *proto.sindex.get(name)?;
        // A class-level default with no `init` is a *static*, so `b.label`
        // is a legitimate static read through an instance. The slot is
        // resolved against the receiver's declared class — which is the
        // right cell unless some subclass redeclares the name, since then
        // the answer depends on what the receiver actually is at run time.
        if self.a_subclass_shadows_static(class, name, s) {
            return None;
        }
        Some(MemberAccess::Static(s))
    }

    /// Whether any descendant of `class` declares its own `name`, making a
    /// statically resolved static read ambiguous.
    fn a_subclass_shadows_static(
        &self,
        class: crate::chunk::ClassIdx,
        name: &str,
        resolved: crate::chunk::StaticSlot,
    ) -> bool {
        self.chunk.classes.iter().enumerate().any(|(i, c)| {
            i as u32 != class
                && c.sindex.get(name).is_some_and(|s| *s != resolved)
                && self.descends_from(i as u32, class)
        })
    }

    fn descends_from(
        &self,
        mut who: crate::chunk::ClassIdx,
        ancestor: crate::chunk::ClassIdx,
    ) -> bool {
        while let Some(p) = self.chunk.classes[who as usize].parent {
            if p == ancestor {
                return true;
            }
            who = p;
        }
        false
    }

    /// The slot of the field `e` reads, when `e` is `self.name` in a method
    /// and `name` is a field declared as a table: what
    /// [`GETFIDX`](Op::GETFIDX) and [`SETFIDX`](Op::SETFIDX) index without
    /// loading.
    ///
    /// `self` only, because the two opcodes take their receiver from
    /// register 0. A declared table only: an `any` or a class there indexes
    /// through something else (`OpIndex`, a run-time lookup), and a `table?`
    /// is tested for nil first.
    pub(crate) fn self_table_field(&self, e: &Spanned<Expr>) -> Option<u8> {
        let Expr::Member { obj, name } = &e.value else {
            return None;
        };
        if !matches!(obj.value, Expr::Self_) || !self.f.in_method {
            return None;
        }
        if !matches!(self.types.get(&e.id), Some(saule_ast::Type::Table { .. })) {
            return None;
        }
        let class = self.class_of_expr(obj)?;
        let slot = self.chunk.classes[class as usize].layout.slot(name)?;
        u8::try_from(slot).ok()
    }

    /// Load a resolved member into `a` from a receiver in `b`.
    pub(crate) fn emit_member_load(
        &mut self,
        access: MemberAccess,
        a: u8,
        b: u8,
        span: &std::ops::Range<usize>,
    ) {
        match access {
            MemberAccess::Field(slot) => {
                self.emit(Instruction::abc(Op::GETF, a, b, slot as u8), span)
            }
            MemberAccess::Static(s) => self.emit_getstat(a, s, span),
        }
    }

    /// `obj[index]`.
    ///
    /// `GETIDX` is a *table* read despite §15.9 calling it the dynamic form,
    /// so an instance receiver needs its `OpIndex` overload resolved here —
    /// for the same reason the arithmetic overloads are (§8.7): a bytecode
    /// method never reaches the runtime `ClassObject`'s method map, so no
    /// run-time lookup could find it.
    /// `t[i]`, or `t[i]!` when `unwrap_at` carries the `!`'s span.
    ///
    /// Fusing the force-unwrap in is worth a parameter because indexing a
    /// `table<T>` yields `T?`: the unwrapped form is not a special case, it
    /// is how every typed element read in the language is written. See
    /// [`Op::GETIDXU`].
    pub(crate) fn index_to(
        &mut self,
        e: &Spanned<Expr>,
        obj: &Spanned<Expr>,
        index: &Spanned<Expr>,
        dst: u16,
        unwrap_at: Option<&std::ops::Range<usize>>,
    ) -> Result<(), CompileError> {
        let span = &e.span;

        if let Some(class) = self.class_of_expr(obj) {
            let contract = saule_ast::ops::OP_INDEX;
            let Some(&slot) = self.chunk.classes[class as usize]
                .vindex
                .get(contract.method)
            else {
                // A class receiver with no `index` method: `GETIDX` would
                // report "expected `table`", blaming the compiler for a
                // program error. The tree-walker has the right message.
                return Err(CompileError::unsupported(
                    "an index read on a class with no `OpIndex` overload",
                    span.clone(),
                ));
            };
            let m = self.mark();
            let base = self.alloc_n(2, span)?;
            self.expr_to(obj, base)?;
            self.expr_to(index, base + 1)?;
            let a = self.reg8(base, span)?;
            self.emit(Instruction::abc(Op::CALLM, a, 2, slot as u8), span);
            self.move_result(base, dst, span)?;
            self.free_to(m);
            // An `OpIndex` overload returns whatever the method returns, so
            // there is no `GETIDX` to fuse with — the unwrap stays its own
            // instruction, exactly as it was before the fusion existed.
            if let Some(bang) = unwrap_at {
                let a = self.reg8(dst, bang)?;
                self.emit(Instruction::abc(Op::UNWRAPNIL, a, a, 0), bang);
            }
            return Ok(());
        }

        // A receiver whose type is *named* but has no compiled layout: a
        // class from a native package. There is no vtable to resolve against
        // — a native method is a symbol in a shared library, not a proto in
        // this chunk — so dispatch by name with `CALLMX`, exactly as an
        // ordinary method call on a native receiver already does (§8.5).
        //
        // Reached only for a `Type::Named`, and a `table` is never one, so
        // the `GETIDX` path below keeps every table read it had. The registry
        // lookup is what distinguishes a native class that really does
        // declare `OpIndex` from one that does not: without it this would
        // turn "no `OpIndex` overload" into a run-time "no method `index`"
        // instead of the compile-time error that case deserves.
        if let Some(ty) = self.ty_name(obj.id)
            && saule_semantic::lookup_method(ty, saule_ast::ops::OP_INDEX.method).is_some()
        {
            let contract = saule_ast::ops::OP_INDEX;
            let m = self.mark();
            let base = self.alloc_n(2, span)?;
            self.expr_to(obj, base)?;
            self.expr_to(index, base + 1)?;
            let key = self.constant(
                saule_runtime::Value::Str(saule_runtime::value::SauleStr::new(
                    contract.method.to_string(),
                )),
                span,
            )?;
            let a = self.reg8(base, span)?;
            // One receiver plus one argument; one result.
            self.emit(
                Instruction::abc(Op::CALLMX, a, 2, super::results::Want::Fixed(1).c()),
                span,
            );
            self.emit(Instruction::ax_of(Op::EXTRAARG, key as u32), span);
            self.move_result(base, dst, span)?;
            self.free_to(m);
            if let Some(bang) = unwrap_at {
                let a = self.reg8(dst, bang)?;
                self.emit(Instruction::abc(Op::UNWRAPNIL, a, a, 0), bang);
            }
            return Ok(());
        }

        // Past here the receiver is a table, or something only the run
        // knows. Whether the element has to be there is the checker's call.
        let strict = self.read_is_strict(e, obj);

        // `self.items[i]`: the element read out of the field's table where
        // it lies (`GETFIDX`), not after a `GETF` has copied the table into
        // a register.
        if let Some(slot) = self.self_table_field(obj)
            && self.operand_is_pure(index)
        {
            let m = self.mark();
            let i = self.operand_to_reg(index, true)?;
            let (a, c) = (self.reg8(dst, span)?, self.reg8(i, span)?);
            match unwrap_at {
                Some(bang) => self.emit(Instruction::abc(Op::GETFIDXU, a, slot, c), bang),
                None if strict => self.emit(Instruction::abc(Op::GETFIDXS, a, slot, c), span),
                None => self.emit(Instruction::abc(Op::GETFIDX, a, slot, c), span),
            }
            self.free_to(m);
            return Ok(());
        }

        // `t[i]` on two things already in registers is the shape every
        // array-style loop is made of, and it emitted two `MOVE`s per read.
        let in_place = self.operand_is_pure(obj) && self.operand_is_pure(index);
        let m = self.mark();
        let o = self.operand_to_reg(obj, in_place)?;
        let i = self.operand_to_reg(index, in_place)?;
        let (a, b, c) = (
            self.reg8(dst, span)?,
            self.reg8(o, span)?,
            self.reg8(i, span)?,
        );
        match unwrap_at {
            Some(bang) => self.emit(Instruction::abc(Op::GETIDXU, a, b, c), bang),
            None if strict => self.emit(Instruction::abc(Op::GETIDXS, a, b, c), span),
            None => self.emit(Instruction::abc(Op::GETIDX, a, b, c), span),
        }
        self.free_to(m);
        Ok(())
    }
}
