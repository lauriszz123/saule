//! Class codegen (`VM_DESIGN.md` §8).
//!
//! Pass 1 ([`super::layout`]) already decided every field slot and vtable
//! slot. This module compiles the bodies into those slots and emits the
//! instructions that use them.
//!
//! ## What a member access costs
//!
//! `p.health` becomes `GETF r3 r1 4` — one indexed load out of a `Vec<Value>`
//! — whenever the typechecker proved `p`'s class. No hash, no string, no
//! chain walk. When it did not, the access falls back to the dynamic form
//! rather than guessing, because a wrong slot reads a *different field* and
//! nothing would notice.
//!
//! ## Construction
//!
//! `ClassName(args)` is three steps: `NEW` allocates the instance with every
//! slot nil, a synthetic `field_init` proto fills in the declared defaults
//! parent-first (mirroring the tree-walker's `init_fields` recursion), and
//! the constructor runs as an ordinary `CALLM` on the `init` slot.
//!
//! The instance is built in its own register and the constructor called on a
//! *copy*, because `CALLM` writes its result over the receiver — and `init`
//! returns nil, which would otherwise discard the object being built.

use std::ops::Range;

use saule_ast::{ClassMember, Decl, Expr, Spanned};

use super::CompileError;
use super::ctx::Compiler;
use crate::chunk::ClassIdx;
use crate::op::{Instruction, Op};

impl Compiler<'_> {
    /// Compile every method of a `class` into the slots Pass 1 assigned.
    ///
    /// Driven **parents-first**, by `ClassIdx` rather than by declaration
    /// order, because a body may need an ancestor's compiled proto:
    /// `self.super()` resolves the parent's `init` statically, out of the
    /// vtable row of whichever ancestor declared it. Compiling in
    /// declaration order meant a subclass written above its parent could not
    /// find that proto — `saule check` accepted the program and codegen
    /// refused it.
    ///
    /// Static field initialisers are *not* done here: they belong to the
    /// module body, in declaration order. See [`Compiler::class_statics`].
    pub fn class_bodies(&mut self, d: &Spanned<Decl>) -> Result<(), CompileError> {
        let span = &d.span;
        let Decl::Class {
            name,
            members,
            type_bounds,
            ..
        } = &d.value
        else {
            unreachable!("class_bodies called with a non-class");
        };
        let Some(idx) = self.layouts.get(name) else {
            return Err(CompileError::unsupported("this class", span.clone()));
        };
        let depth = self.push_type_bounds(type_bounds);
        let out = self.class_methods(name, idx, members, span);
        self.type_bounds.truncate(depth);
        out
    }

    fn class_methods(
        &mut self,
        name: &str,
        idx: ClassIdx,
        members: &[Spanned<ClassMember>],
        span: &Range<usize>,
    ) -> Result<(), CompileError> {

        // Instance methods, into their vtable slots. The slot map is read
        // out first: compiling a body borrows the compiler mutably.
        let vslots: Vec<(u16, usize)> = self.chunk.classes[idx as usize]
            .member_of_vslot
            .iter()
            .map(|(a, b)| (*a, *b))
            .collect();
        for (slot, member_i) in vslots {
            let ClassMember::Method(m) = &members[member_i].value else {
                continue;
            };
            let proto = self.method_proto(name, idx, m, /* has_self */ true, span)?;
            self.chunk.classes_mut()[idx as usize].vtable[slot as usize] = proto;
        }

        // Static methods have no receiver, so parameter 0 is the user's.
        let sslots: Vec<usize> = self.chunk.classes[idx as usize].member_of_sslot.clone();
        for (slot, member_i) in sslots.into_iter().enumerate() {
            let ClassMember::Method(m) = &members[member_i].value else {
                continue;
            };
            self.pending_self_static = Some(crate::op::pack_static(idx, slot as u32));
            let proto = self.method_proto(name, idx, m, /* has_self */ false, span);
            self.pending_self_static = None;
            if Self::returns_early_only(m) {
                self.inline_statics
                    .insert(crate::op::pack_static(idx, slot as u32), std::rc::Rc::new(m.clone()));
            }
            self.chunk.classes_mut()[idx as usize].static_methods[slot] = proto?;
        }

        Ok(())
    }

    /// Evaluate a class's static field initialisers into the module body.
    ///
    /// Separate from [`Compiler::class_bodies`] precisely because the two
    /// want different orders. These are *statements*, emitted into the
    /// module body and run in declaration order, where one static may
    /// reference another; the bodies above are compile-time table entries
    /// and have to go parents-first.
    pub fn class_statics(&mut self, d: &Spanned<Decl>) -> Result<(), CompileError> {
        let span = &d.span;
        let Decl::Class { name, members, .. } = &d.value else {
            unreachable!("class_statics called with a non-class");
        };
        let Some(idx) = self.layouts.get(name) else {
            return Err(CompileError::unsupported("this class", span.clone()));
        };

        self.static_defaults(idx, members, span)
    }

    /// Compile every method of an `enum` into a proto, and record its index.
    ///
    /// An enum method is an instance method with no layout behind it: `self`
    /// is the *variant object*, which has no field slots, so every access
    /// through it takes the dynamic path (`GETFX` / `CALLMX`) and defers to
    /// the tree-walker's own `read_member` — which is what makes `.value`
    /// and `.name` mean the same thing under both engines by construction.
    ///
    /// Dispatch is dynamic too: `CALLMX` on a variant receiver reaches
    /// `dispatch_member_call_multi`, which finds the `MethodRef` the VM's
    /// start-up pass put in the runtime `EnumObject`. There is no vtable to
    /// build because an enum cannot be extended, so a name probe is the
    /// whole of it.
    pub fn enum_decl(&mut self, d: &Spanned<Decl>) -> Result<(), CompileError> {
        let span = &d.span;
        let Decl::Enum { name, methods, .. } = &d.value else {
            unreachable!("enum_decl called with a non-enum");
        };
        if methods.is_empty() {
            return Ok(());
        }
        let Some(idx) = self.layouts.enum_of(name) else {
            return Err(CompileError::unsupported(
                "an enum the compiler did not lay out",
                span.clone(),
            ));
        };
        for m in methods {
            let proto = self.enum_method_proto(name, m, span)?;
            self.chunk.enums_mut()[idx as usize]
                .methods
                .insert(std::rc::Rc::from(m.name.as_str()), proto);
        }
        Ok(())
    }

    /// The declaration statement of an enum: set each variant whose value is
    /// an expression rather than a literal.
    ///
    /// Emitted where the declaration stands in the module body, because
    /// that is when the expression may be evaluated — it can call a
    /// function or read a module variable declared above it. A literal
    /// value was baked into the singleton when the program was built, and
    /// needs nothing here.
    ///
    /// The store is a call to a native rather than an opcode of its own: it
    /// runs once per variant per program, and a new arm in the dispatch loop
    /// would cost every program that never declares such an enum.
    pub fn enum_values(&mut self, d: &Spanned<Decl>) -> Result<(), CompileError> {
        let Decl::Enum { name, variants, .. } = &d.value else {
            unreachable!("enum_values called with a non-enum");
        };
        let Some(idx) = self.layouts.enum_of(name) else {
            return Err(CompileError::unsupported(
                "an enum the compiler did not lay out",
                d.span.clone(),
            ));
        };
        for (tag, v) in variants.iter().enumerate() {
            let saule_ast::EnumVariant::Valued(_, expr) = &v.value else {
                continue;
            };
            if crate::compile::literal_value(&expr.value).is_some() {
                continue;
            }
            let span = &v.span;
            let m = self.mark();
            // `CALLNAT`'s window: `A` is the result, arguments from `A+1`.
            let base = self.alloc_n(3, span)?;
            self.variant_ref_to(idx, tag as u32, base + 1, span)?;
            self.expr_to(expr, base + 2)?;
            let setter = saule_runtime::Value::Native(std::rc::Rc::new(
                saule_runtime::NativeFn::new("<enum variant value>", set_variant_value),
            ));
            let k = self.constant(setter, span)?;
            let a = self.reg8(base, span)?;
            self.emit(Instruction::abc(Op::CALLNAT, a, 3, 1), span);
            self.emit(Instruction::ax_of(Op::EXTRAARG, k as u32), span);
            self.free_to(m);
        }
        Ok(())
    }

    /// One enum method body. Shaped like [`Self::method_proto`] with
    /// `has_self` set and no owning class — `self` is a variant, not an
    /// instance, so there is no `current_class` for a static or a field slot
    /// to resolve against.
    fn enum_method_proto(
        &mut self,
        enum_name: &str,
        m: &saule_ast::Method,
        span: &Range<usize>,
    ) -> Result<u32, CompileError> {
        self.push_function(Some(&format!("{enum_name}.{}", m.name)));
        self.f.ret_arity = crate::compile::ctx::func::ret_arity_of(m.return_ty.as_ref());
        self.f.in_method = true;

        let outcome = (|| -> Result<(), CompileError> {
            let n = m.params.len() as u16 + 1;
            let label = self.func_label();
            self.f
                .regs
                .reserve_params(n)
                .map_err(|o| o.at(&label, span.clone()))?;
            self.f.n_params = n as u8;
            self.f.declare("self", 0);
            for (i, p) in m.params.iter().enumerate() {
                self.f.declare(&p.name, 1 + i as u16);
            }
            self.f.entries = self.param_entries(&m.params, 1, span)?;
            self.coerce_params(&m.params, 1, span)?;
            for st in &m.body {
                self.stmt(st)?;
            }
            Ok(())
        })();

        let proto = self.pop_function(span);
        outcome?;
        Ok(self.chunk.add_proto(proto))
    }

    /// Compile one method body into a proto.
    fn method_proto(
        &mut self,
        class_name: &str,
        class: ClassIdx,
        m: &saule_ast::Method,
        has_self: bool,
        span: &Range<usize>,
    ) -> Result<u32, CompileError> {
        let depth = self.push_type_bounds(&m.type_bounds);
        let out = self.method_proto_inner(class_name, class, m, has_self, span);
        self.type_bounds.truncate(depth);
        out
    }

    /// Push `bounds` onto [`Compiler::type_bounds`] and answer the depth to
    /// truncate back to once the body they scope is compiled.
    pub(crate) fn push_type_bounds(&mut self, bounds: &[saule_ast::TypeBound]) -> usize {
        let depth = self.type_bounds.len();
        for b in bounds {
            self.type_bounds.push((b.param.clone(), b.bound.name.clone()));
        }
        depth
    }

    fn method_proto_inner(
        &mut self,
        class_name: &str,
        class: ClassIdx,
        m: &saule_ast::Method,
        has_self: bool,
        span: &Range<usize>,
    ) -> Result<u32, CompileError> {
        self.push_function(Some(&format!("{class_name}.{}", m.name)));
        self.f.ret_arity = crate::compile::ctx::func::ret_arity_of(m.return_ty.as_ref());
        self.f.current_class = Some(class);
        self.f.in_method = has_self;
        self.f.self_static = self.pending_self_static.take();
        // Only when `self` is really bound: a static method's lambdas must
        // not think they have a receiver.
        self.f.self_class = has_self.then_some(class);

        let outcome = (|| -> Result<(), CompileError> {
            // `self` is parameter 0 — the receiver already sits at the base
            // of the frame because `CALLM` puts it there (§6.2), so nothing
            // is copied on entry.
            let n = m.params.len() as u16 + u16::from(has_self);
            let label = self.func_label();
            self.f
                .regs
                .reserve_params(n)
                .map_err(|o| o.at(&label, span.clone()))?;
            self.f.n_params = n as u8;
            let first = u16::from(has_self);
            if has_self {
                self.f.declare("self", 0);
            }
            for (i, p) in m.params.iter().enumerate() {
                self.f.declare(&p.name, first + i as u16);
            }
            self.f.entries = self.param_entries(&m.params, first, span)?;
            self.coerce_params(&m.params, first, span)?;
            for st in &m.body {
                self.stmt(st)?;
            }
            Ok(())
        })();

        let proto = self.pop_function(span);
        outcome?;
        Ok(self.chunk.add_proto(proto))
    }

    /// Build the synthetic proto that fills in declared field defaults.
    ///
    /// Runs the parent's first, mirroring `init_fields`'s recursion in the
    /// tree-walker, so a subclass's defaults can overwrite an inherited one
    /// and the ordering is observably the same.
    ///
    /// # Why this is a pass of its own
    ///
    /// [`Compiler::construct_to`] reads `classes[c].field_init` at the
    /// moment a construction is *compiled*, and emits no call at all when
    /// it is still `None`. So this proto has to exist before any body that
    /// might construct the class — and that includes the class's own
    /// methods.
    ///
    /// It used to be built at the end of [`Compiler::class_decl`], after
    /// that class's method bodies. Every construction compiled before it
    /// therefore skipped the defaults silently and left the fields nil:
    ///
    /// * `A()` inside a `static fn` of `A` — the factory pattern,
    ///   `Tensor.node`, `Foo.of`;
    /// * `A()` inside an instance method of `A` — the operator pattern,
    ///   `fn add(other: Vec2) -> Vec2` returning a fresh `Vec2`;
    /// * `Later()` inside a method of a class declared earlier in the
    ///   module.
    ///
    /// None of them failed at construction. The first *typed* read of such
    /// a field died instead, far away, as `expected `integer` but the
    /// register held `nil`` inside an innocent accessor.
    pub(super) fn field_init_proto(
        &mut self,
        class: ClassIdx,
        members: &[Spanned<ClassMember>],
        span: &Range<usize>,
    ) -> Result<(), CompileError> {
        let defaults: Vec<(u16, &Spanned<Expr>)> = members
            .iter()
            .filter_map(|m| match &m.value {
                ClassMember::Field {
                    name,
                    default: Some(d),
                    ..
                } => self.chunk.classes[class as usize]
                    .layout
                    .slot(name)
                    .map(|slot| (slot, d)),
                _ => None,
            })
            .collect();

        // The parent's field initializer, with the module that declared it —
        // a proto index alone would name the wrong function once the parent
        // lives in another module.
        let parent_init = self.chunk.classes[class as usize].parent.and_then(|p| {
            let pc = &self.chunk.classes[p as usize];
            pc.field_init.map(|f| (pc.module, f))
        });
        if defaults.is_empty() && parent_init.is_none() {
            return Ok(());
        }

        self.push_function(Some("<field-init>"));
        self.f.current_class = Some(class);
        self.f.in_method = true;
        self.f.self_class = Some(class);
        let outcome = (|| -> Result<(), CompileError> {
            let label = self.func_label();
            self.f
                .regs
                .reserve_params(1)
                .map_err(|o| o.at(&label, span.clone()))?;
            self.f.n_params = 1;
            self.f.declare("self", 0);

            if let Some((pmod, parent)) = parent_init {
                let m = self.mark();
                let base = self.alloc(span)?;
                let a = self.reg8(base, span)?;
                self.emit(Instruction::abc(Op::MOVE, a, 0, 0), span);
                self.emit(Instruction::abc(Op::CALLK, a, 2, 1), span);
                let t = self.call_target(pmod, parent, span)?;
                self.emit(Instruction::ax_of(Op::EXTRAARG, t), span);
                self.free_to(m);
            }
            for (slot, d) in defaults {
                let m = self.mark();
                let r = self.expr_tmp(d)?;
                let c = self.reg8(r, span)?;
                self.emit(Instruction::abc(Op::SETF, 0, slot as u8, c), span);
                self.free_to(m);
            }
            Ok(())
        })();
        let proto = self.pop_function(span);
        outcome?;
        let idx = self.chunk.add_proto(proto);
        self.chunk.classes_mut()[class as usize].field_init = Some(idx);
        Ok(())
    }

    /// Evaluate static-field initializers into their slots, in the module
    /// body, where the tree-walker also evaluates them.
    fn static_defaults(
        &mut self,
        class: ClassIdx,
        members: &[Spanned<ClassMember>],
        span: &Range<usize>,
    ) -> Result<(), CompileError> {
        let inits: Vec<(crate::chunk::StaticSlot, Spanned<Expr>)> = members
            .iter()
            .filter_map(|m| match &m.value {
                ClassMember::Field {
                    name,
                    default: Some(d),
                    ..
                } => self.chunk.classes[class as usize]
                    .sindex
                    .get(name.as_str())
                    // Only this class's *own* statics: an inherited entry
                    // names the parent's cell, which the parent's own
                    // initializer already filled.
                    .filter(|s| s.class == class)
                    .map(|s| (*s, d.clone())),
                _ => None,
            })
            .collect();

        for (s, d) in inits {
            let m = self.mark();
            let r = self.expr_tmp(&d)?;
            let a = self.reg8(r, span)?;
            self.emit_setstat(a, s, span);
            self.free_to(m);
        }
        Ok(())
    }

    /// `ClassName(args)`.
    pub fn construct_to(
        &mut self,
        class: ClassIdx,
        args: &[&Spanned<Expr>],
        dst: u16,
        span: &Range<usize>,
    ) -> Result<(), CompileError> {
        self.construct_spread_to(class, args, None, dst, span)
    }

    /// [`construct_to`](Self::construct_to), with `Some(xs)` for a call that
    /// ends `...xs` (#54): its elements are laid out after the arguments by
    /// `UNPACK`, and `init` is called with `CALLM_MR`, which takes a count
    /// known at run time where `CALLM` does not.
    pub fn construct_spread_to(
        &mut self,
        class: ClassIdx,
        args: &[&Spanned<Expr>],
        spread: Option<&Spanned<Expr>>,
        dst: u16,
        span: &Range<usize>,
    ) -> Result<(), CompileError> {
        let m = self.mark();
        let inst = self.alloc(span)?;
        let ia = self.reg8(inst, span)?;
        self.emit(Instruction::abx(Op::NEW, ia, class as u16), span);

        if let Some(fi) = self.chunk.classes[class as usize].field_init {
            let fm = self.mark();
            let base = self.alloc(span)?;
            let a = self.reg8(base, span)?;
            self.emit(Instruction::abc(Op::MOVE, a, ia, 0), span);
            self.emit(Instruction::abc(Op::CALLK, a, 2, 1), span);
            // The **declaring** class's module, not the one doing the
            // constructing: `field_init` is a synthetic proto of the module
            // that declared the class, and a `ProtoIdx` means nothing
            // outside its own chunk. Constructing an imported class whose
            // fields have non-constant defaults called whatever proto
            // happened to sit at that index in the *calling* module — an
            // arbitrary function, with the new instance as its receiver.
            let owner = self.chunk.classes[class as usize].module;
            let t = self.call_target(owner, fi, span)?;
            self.emit(Instruction::ax_of(Op::EXTRAARG, t), span);
            self.free_to(fm);
        }

        if let Some(slot) = self.chunk.classes[class as usize].init {
            // Called on a *copy* of the instance: `CALLM` writes its result
            // over the receiver, and `init` returns nil.
            let cm = self.mark();
            let base = self.alloc_n(args.len() as u16 + 1 + spread.is_some() as u16, span)?;
            let a = self.reg8(base, span)?;
            self.emit(Instruction::abc(Op::MOVE, a, ia, 0), span);
            for (i, arg) in args.iter().enumerate() {
                self.expr_to(arg, base + 1 + i as u16)?;
            }
            if let Some(list) = spread {
                let at = base + 1 + args.len() as u16;
                self.expr_to(list, at)?;
                let u = self.reg8(at, span)?;
                self.emit(Instruction::abc(Op::UNPACK, u, 0, 0), span);
                // `CALLM_MR`, the slot in `EXTRAARG`, so `B` can say "to
                // `top`"; `C = 1` asks for no result.
                self.emit(Instruction::abc(Op::CALLM_MR, a, 0, 1), span);
                self.emit(Instruction::ax_of(Op::EXTRAARG, slot as u32), span);
                self.free_to(cm);
                self.move_result(inst, dst, span)?;
                self.free_to(m);
                return Ok(());
            }
            // The object was made on the line above, so its class is this
            // one and no other: a small `init` is compiled right here, with
            // nothing to test (`compile::inline`).
            if !self.inline_method(class, slot, base, args.len() + 1, false, true, span)? {
                self.emit_callm(a, args.len() as u8 + 1, slot, span);
            }
            self.free_to(cm);
        }

        self.move_result(inst, dst, span)?;
        self.free_to(m);
        Ok(())
    }

    /// The class a receiver expression statically denotes, if the front end
    /// proved one. `None` means "fall back", never "guess".
    pub fn class_of_expr(&self, e: &Spanned<Expr>) -> Option<ClassIdx> {
        if matches!(e.value, Expr::Self_) {
            // `self_class` first, because it is the one that survives into a
            // lambda — `self.setState() do … end` written inside a callback
            // still has a receiver, and its class is the enclosing method's.
            // `current_class` remains the fallback so a *static* method's
            // bare `self` answers exactly what it always did.
            return self.f.self_class.or(self.f.current_class);
        }
        let name = self.ty_name(e.id)?;
        // A bounded type parameter is its bound, innermost declaration
        // first so a method's `T` shadows its class's.
        let name = self
            .type_bounds
            .iter()
            .rev()
            .find(|(param, _)| param == name)
            .map_or(name, |(_, bound)| bound.as_str());
        self.layouts.get(name)
    }

    /// Refuse a class that does not satisfy an interface it declares.
    ///
    /// The tree-walker validates this when it *declares* the class
    /// (`eval/stmt/classes.rs`), and nothing earlier in the pipeline does —
    /// `tests/errors/classes/implements_missing_method.sau` exists to record that as a
    /// typeck gap. So the compiler has to check too, or a program that
    /// should have been rejected compiles and runs with a hole in its
    /// itable.
    ///
    /// Interfaces *declared in this module* are checked in Pass 1, where the
    /// itable is built and a missing slot is visible directly. This pass
    /// covers the rest: the stdlib contracts (`Iterable`, `OpAdd`, …),
    /// looked up exactly the way the tree-walker looks them up — by name, in
    /// a prelude scope.
    pub fn check_interface_conformance(
        &self,
        module: &saule_ast::Module,
    ) -> Result<(), CompileError> {
        for s in &module.stmts {
            let saule_ast::Stmt::Decl(d) = &s.value else {
                continue;
            };
            let Decl::Class {
                name, implements, ..
            } = &d.value
            else {
                continue;
            };
            let Some(idx) = self.layouts.get(name) else {
                continue;
            };
            // Type arguments are erased by the time layouts are built, so
            // conformance is resolved against the interface's head name.
            for iname in implements.iter().map(|i| i.name.as_str()) {
                // Declared here: Pass 1 already answered.
                if self.layouts.interface_of(iname).is_some() {
                    continue;
                }
                let Some(saule_runtime::Value::Interface(iface)) = self.prelude_value(iname) else {
                    // An interface from another module, or none at all. The
                    // tree-walker errors on the second and this compiler
                    // cannot see the first, so neither is ours to compile.
                    return Err(CompileError::unsupported(
                        "a class implementing an interface this compiler cannot see",
                        d.span.clone(),
                    ));
                };
                let cls = &self.chunk.classes[idx as usize];
                // `vindex` and `smindex` are already flattened over the
                // parent chain, so a method satisfied by inheritance counts —
                // which is what the tree-walker's flattened `methods` map
                // does too.
                let mut missing: Vec<(String, String)> = iface
                    .methods
                    .keys()
                    .filter(|m| {
                        !cls.vindex.contains_key(m.as_str())
                            && !cls.smindex.contains_key(m.as_str())
                    })
                    .map(|m| (iname.to_string(), m.clone()))
                    .collect();
                if !missing.is_empty() {
                    // A map: sorted, so the message does not change between
                    // runs.
                    missing.sort();
                    return Err(crate::compile::missing_methods(
                        name,
                        &missing,
                        d.span.clone(),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Whether a bare name still means the class / enum / stdlib entity it
    /// looks like, rather than a value binding that shadows it.
    ///
    /// Two lookups, because a `local` lands in two different places
    /// depending on where it was written: inside a function it is a frame
    /// local (`FuncCtx::lookup`), at the top of the module it is a module
    /// slot (`shadowed_names`). Checking only the first read a class's
    /// static where `local Foo = {...}` meant its own table.
    pub fn not_shadowed(&self, name: &str) -> bool {
        self.f.lookup(name).is_none() && !self.shadowed_names.contains(name)
    }

    /// The class a receiver denotes, seeing through one layer of `?`.
    ///
    /// Separate from [`Self::class_of_expr`] on purpose. Stripping the `?`
    /// is only sound where the nil case is handled *outside* the slot-based
    /// access, which is exactly what `?.` does and what a plain `.` does
    /// not — so the two callers must not share one helper.
    pub fn class_of_nullable_expr(&self, e: &Spanned<Expr>) -> Option<ClassIdx> {
        if let Some(c) = self.class_of_expr(e) {
            return Some(c);
        }
        match self.types.get(&e.id)? {
            saule_ast::Type::Nullable(inner) => match inner.as_ref() {
                saule_ast::Type::Named(n) => self.layouts.get(n),
                _ => None,
            },
            _ => None,
        }
    }

    /// A class *named* by an expression — `Counter.total`, where the
    /// receiver is a type name rather than a value.
    pub fn class_named_by(&self, e: &Spanned<Expr>) -> Option<ClassIdx> {
        match &e.value {
            Expr::Ident(n) if self.not_shadowed(n) => self.layouts.get(n),
            _ => None,
        }
    }

    /// The class `self` is in a `static fn`, where it stands for the class
    /// (`self.count`, `self.make()`); `None` for anything else.
    pub fn static_self(&self, e: &Spanned<Expr>) -> Option<ClassIdx> {
        match &e.value {
            Expr::Self_ if !self.f.in_method => self.f.current_class,
            _ => None,
        }
    }
}

/// `(variant, value)`: give a valued variant the value its declaration
/// computed. See [`Compiler::enum_values`].
pub(crate) fn set_variant_value(
    args: &[saule_runtime::Value],
) -> Result<saule_runtime::Value, String> {
    if let [saule_runtime::Value::EnumVariant(v), value] = args {
        // Set once, and a module body runs once — a second call has nothing
        // to change.
        v.set_value(value.clone());
    }
    Ok(saule_runtime::Value::Nil)
}
