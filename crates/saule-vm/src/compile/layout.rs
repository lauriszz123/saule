//! Pass 1: class layout (`VM_DESIGN.md` §8, §17).
//!
//! Builds a [`ClassProto`] per `class` declaration: which slot each instance
//! field occupies, which vtable slot each method occupies, and where the
//! statics live. Runs before any body is compiled, so a method can reference
//! a class declared further down the file.
//!
//! ## The prefix invariant
//!
//! **A subclass's field slots and vtable slots both extend its parent's
//! rather than reordering them.** That single property is what makes
//! `GETF r3 r1 4` — compiled against the static type `Player` — still
//! correct when `r1` turns out to hold a `Warrior`, and what makes a `CALLM`
//! on slot 7 reach the override. It is C++-style virtual dispatch, and it is
//! sound here for the same reason: inheritance is single and nominal
//! (`Decl::Class.extends` is an `Option<String>`).
//!
//! Classes are therefore laid out **parents first**, which is why this pass
//! orders them by inheritance depth instead of by source order.
//!
//! ## Single-sourcing (§24.2)
//!
//! §24.2 names the worst bug this project could ship: the compiler computing
//! one field layout and the runtime computing another, so `GETF` reads the
//! wrong field, silently. The mitigation is that there is only ever **one**
//! layout — the runtime `ClassObject` the VM builds shares the very same
//! `Rc<FieldLayout>` this pass produced, so divergence is not merely
//! unlikely, it is unrepresentable.

use std::collections::HashMap;

/// One `class` declaration as gathered from a module, before anything is
/// built: its name, the name it `extends`, its members, and its source span.
///
/// Named rather than written out because `class_decls` produces it and
/// [`order_by_depth`] consumes it, and the two have to agree on the shape
/// exactly — the depth ordering indexes `.0` and `.1` by position.
type ClassDecl<'a> = (
    &'a str,
    Option<&'a str>,
    &'a [saule_ast::Spanned<ClassMember>],
    std::ops::Range<usize>,
);
use std::rc::Rc;

use saule_ast::{ClassMember, Decl, Module, Stmt};
use saule_runtime::value::FieldLayout;

use crate::chunk::{ClassIdx, ClassProto};
use crate::compile::CompileError;

/// What Pass 1 learned, consumed by codegen.
#[derive(Debug, Default, Clone)]
pub struct Layouts {
    /// Class name -> index into `Chunk::classes`.
    pub index: HashMap<String, ClassIdx>,
    /// Enum name -> index into `Chunk::enums`.
    pub enums: HashMap<String, u32>,
    /// Interface name -> index into `Chunk::interfaces`.
    pub interfaces: HashMap<String, u32>,
}

impl Layouts {
    pub fn get(&self, name: &str) -> Option<ClassIdx> {
        self.index.get(name).copied()
    }

    pub fn enum_of(&self, name: &str) -> Option<u32> {
        self.enums.get(name).copied()
    }

    pub fn interface_of(&self, name: &str) -> Option<u32> {
        self.interfaces.get(name).copied()
    }
}

/// What [`build_interfaces`] learned about a module's interfaces: the
/// protos, and each one's index by name.
pub struct Interfaces {
    pub protos: Vec<crate::chunk::InterfaceProto>,
    pub index: HashMap<String, u32>,
}

/// Collect every `interface` and number its methods.
///
/// `extends` is flattened two ways, for two different consumers. An
/// interface's own slot list includes everything it inherits, so an
/// implementing class needs one itable per interface rather than one per
/// level; and each proto names the interfaces it extends, so the class gets
/// an itable for those as well.
///
/// `outside` answers for an interface this module did not declare — one an
/// `import` brought in, by the name it has here. An interface may extend
/// one of those, and then inherits its methods and its ancestors exactly as
/// it would a local parent's; without it `interface Greeter extends Named`
/// had no `name` slot whenever `Named` lived in another file.
pub fn build_interfaces<'p>(
    module: &Module,
    outside: &dyn Fn(&str) -> Option<&'p crate::chunk::InterfaceProto>,
) -> Interfaces {
    use crate::chunk::InterfaceProto;

    let mut decls: HashMap<&str, (Vec<&str>, Vec<&str>)> = HashMap::new();
    let mut order: Vec<&str> = Vec::new();
    for st in &module.stmts {
        if let Stmt::Decl(d) = &st.value
            && let Decl::Interface {
                name,
                extends,
                methods,
                ..
            } = &d.value
        {
            let parents: Vec<&str> = extends.iter().map(|e| e.name.as_str()).collect();
            decls.insert(
                name,
                (parents, methods.iter().map(|m| m.name.as_str()).collect()),
            );
            order.push(name);
        }
    }

    fn push_unique(out: &mut Vec<String>, name: &str) {
        if !out.iter().any(|o| o == name) {
            out.push(name.to_string());
        }
    }

    /// Method names of `name`, parents first, deduplicated.
    fn gather<'a, 'p>(
        name: &'a str,
        decls: &HashMap<&'a str, (Vec<&'a str>, Vec<&'a str>)>,
        outside: &dyn Fn(&str) -> Option<&'p InterfaceProto>,
        seen: &mut Vec<&'a str>,
        out: &mut Vec<String>,
    ) {
        if seen.contains(&name) {
            return;
        }
        seen.push(name);
        let Some((extends, methods)) = decls.get(name) else {
            // Declared elsewhere: its slot list is already flat.
            if let Some(proto) = outside(name) {
                for m in &proto.methods {
                    push_unique(out, m);
                }
            }
            return;
        };
        for p in extends.iter() {
            gather(p, decls, outside, seen, out);
        }
        for m in methods {
            push_unique(out, m);
        }
    }

    /// Every interface `name` extends, transitively, excluding itself — by
    /// the name each was *declared* with, which is what an instance is
    /// asked about at run time.
    fn ancestors<'a, 'p>(
        name: &'a str,
        decls: &HashMap<&'a str, (Vec<&'a str>, Vec<&'a str>)>,
        outside: &dyn Fn(&str) -> Option<&'p InterfaceProto>,
        seen: &mut Vec<&'a str>,
        out: &mut Vec<String>,
    ) {
        if seen.contains(&name) {
            return;
        }
        seen.push(name);
        let Some((extends, _)) = decls.get(name) else {
            return;
        };
        for p in extends.iter() {
            match (decls.contains_key(p), outside(p)) {
                (false, Some(proto)) => {
                    push_unique(out, &proto.name);
                    for a in &proto.ancestors {
                        push_unique(out, a);
                    }
                }
                _ => {
                    push_unique(out, p);
                    ancestors(p, decls, outside, seen, out);
                }
            }
        }
    }

    let mut protos = Vec::new();
    let mut index = HashMap::new();
    for name in order {
        let mut methods = Vec::new();
        gather(name, &decls, outside, &mut Vec::new(), &mut methods);
        let names: Vec<Rc<str>> = methods.iter().map(|m| Rc::from(m.as_str())).collect();
        let idx = names
            .iter()
            .enumerate()
            .map(|(i, n)| (Rc::clone(n), i as u16))
            .collect();
        let mut up = Vec::new();
        ancestors(name, &decls, outside, &mut Vec::new(), &mut up);
        index.insert(name.to_string(), protos.len() as u32);
        protos.push(InterfaceProto {
            name: Rc::from(name),
            methods: names,
            index: idx,
            ancestors: up.iter().map(|a| Rc::from(a.as_str())).collect(),
        });
    }
    Interfaces { protos, index }
}

/// Collect every `enum` and assign **dense tags in declaration order**.
///
/// Dense is the whole point (§9.1): it is what lets a `match` over an enum
/// compile to one indexed jump instead of a chain of string comparisons.
pub fn build_enums(
    module: &Module,
    chunk: &mut crate::chunk::Chunk,
    layouts: &mut Layouts,
) -> Result<(), CompileError> {
    use crate::chunk::{EnumProto, VariantProto};
    use saule_ast::EnumVariant;

    for st in &module.stmts {
        let Stmt::Decl(d) = &st.value else { continue };
        let Decl::Enum {
            name,
            variants,
            methods,
            ..
        } = &d.value
        else {
            continue;
        };
        // An enum method is a bare `Method` with no `Spanned` wrapper, so it
        // has no `NodeId` — which is why `Bindings` has no `FunctionInfo`
        // keyed on it (§0.6). That turns out to cost nothing here: the
        // resolver *does* walk the body (`resolve/decls.rs`'s `Decl::Enum`
        // arm calls `enter_function` with `NodeId::NONE`), so every
        // identifier inside has a binding, and the frame layout is the
        // compiler's to compute anyway.
        //
        // The names are recorded now and the protos filled by `enum_decl` in
        // pass 2, mirroring a class: a method may mention a type declared
        // further down the file.
        let mut method_protos = HashMap::new();
        for m in methods {
            method_protos.insert(Rc::from(m.name.as_str()), u32::MAX);
        }

        let mut protos = Vec::with_capacity(variants.len());
        let mut by_name = HashMap::new();
        for (tag, v) in variants.iter().enumerate() {
            let (vname, arity, value) = match &v.value {
                EnumVariant::Bare(n) => (n.clone(), 0u8, None),
                // A literal is known now and baked into the singleton. Any
                // other expression can only be evaluated when the
                // declaration runs — it may call a function or read a
                // module variable — so it has no value here, and
                // `Compiler::enum_values` emits the code that sets it.
                EnumVariant::Valued(n, expr) => {
                    let k = crate::compile::literal_value(&expr.value)
                        .map(|val| chunk.add_constant(val));
                    (n.clone(), 0, k)
                }
                EnumVariant::Tuple { name, fields } => (name.clone(), fields.len() as u8, None),
            };
            by_name.insert(Rc::from(vname.as_str()), tag as u32);
            protos.push(VariantProto {
                name: Rc::from(vname.as_str()),
                arity,
                value,
            });
        }

        layouts.enums.insert(name.clone(), chunk.enums.len() as u32);
        let module = chunk.module_index;
        chunk.enums_mut().push(EnumProto {
            name: Rc::from(name.as_str()),
            module,
            variants: protos,
            by_name,
            methods: method_protos,
        });
    }
    Ok(())
}

/// Collect every `class` in `module` and append its proto to the program's
/// shared table.
///
/// `classes` and `interfaces` are the **program's** tables, not this
/// module's: a `ClassIdx` is program-global so a subclass in one module can
/// extend a parent in another and inherit its real field and vtable slots
/// (§24.2). They arrive holding every module compiled before this one —
/// `program::load_units` guarantees post-order — and this appends.
///
/// `imported` maps the names this module's `import` statements bring into
/// scope to those already-assigned global indices. A single-module compile
/// passes an empty one.
///
/// The returned `Layouts` is what *this* module sees: its own declarations
/// plus its imports.
pub fn build(
    module: &Module,
    classes: &mut Vec<ClassProto>,
    interfaces: &mut Vec<crate::chunk::InterfaceProto>,
    imported: &Layouts,
) -> Result<Layouts, CompileError> {
    let Interfaces {
        protos: mut ifaces,
        index: mut iface_index,
    } = {
        // An imported interface, by the name this module knows it under.
        let already: &[crate::chunk::InterfaceProto] = interfaces;
        let outside = |name: &str| {
            imported
                .interfaces
                .get(name)
                .and_then(|i| already.get(*i as usize))
        };
        build_interfaces(module, &outside)
    };
    // Renumber this module's interfaces onto the end of the program's table,
    // then fold in what the imports already named.
    let base = interfaces.len() as u32;
    for v in iface_index.values_mut() {
        *v += base;
    }
    for (name, idx) in &imported.interfaces {
        iface_index.entry(name.clone()).or_insert(*idx);
    }
    interfaces.append(&mut ifaces);
    let ifaces = &*interfaces;
    // Gather declarations first so a forward `extends` resolves.
    let mut implements: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut decls: Vec<ClassDecl<'_>> = Vec::new();
    for s in &module.stmts {
        if let Stmt::Decl(d) = &s.value
            && let Decl::Class {
                name,
                extends,
                members,
                implements: imps,
                ..
            } = &d.value
        {
            let imp_names: Vec<&str> = imps.iter().map(|i| i.name.as_str()).collect();
            implements.insert(name, imp_names);
            decls.push((
                name,
                extends.as_ref().map(|e| e.name.as_str()),
                members,
                d.span.clone(),
            ));
        }
    }

    let ordered = order_by_depth(&decls)?;

    // Starts as what the imports brought in, so a parent declared in another
    // module resolves to the very index that module's layout pass assigned
    // it — which is what makes this subclass's field and vtable slots extend
    // the parent's *real* ones rather than a second guess at them (§24.2).
    let mut index: HashMap<String, ClassIdx> = imported.index.clone();

    for &i in &ordered {
        let (name, extends, members, span) = &decls[i];
        let parent_idx = match extends {
            Some(p) => match index.get(*p) {
                Some(idx) => Some(*idx),
                // Neither declared here nor imported. Refusing is still the
                // right answer: without the parent's layout every slot in
                // this class would be a guess.
                None => {
                    return Err(CompileError::unsupported(
                        "a class extending one the compiler cannot see",
                        span.clone(),
                    ));
                }
            },
            None => None,
        };

        // Classes are appended in `ordered`, so this is the index this
        // class will have — which its own statics must be recorded against.
        let self_idx = classes.len() as ClassIdx;
        let mut proto = build_one(name, self_idx, parent_idx, members, classes, span)?;
        // `Assignable<T>` is a *behaviour* contract rather than a method
        // table, so it needs no itable — only a flag the binding site can
        // test. `saule-semantic` and the typechecker have already checked
        // that an implementing class declares `of`; codegen re-checks by
        // looking the static up, and declines to coerce if it is missing
        // rather than emitting a call to nothing.
        proto.assignable = implements
            .get(*name)
            .is_some_and(|v| v.contains(&saule_ast::ops::ASSIGNABLE.interface));
        // An itable per implemented interface: interface slot -> this
        // class's vtable slot. Built once here, so a `CALLIF` is a small-map
        // probe and an indexed load rather than a name lookup (§8.4).
        //
        // The parent's first. A subclass is everything its parent is, and
        // its vtable extends the parent's with overrides written in place,
        // so the parent's tables are correct for it as they stand. Without
        // them a `Student extends Person` could not be called through the
        // interface `Person` implements.
        if let Some(p) = parent_idx {
            proto.itables = classes[p as usize].itables.clone();
        }
        let mut missing: Vec<(String, String)> = Vec::new();
        // The interface itself, then everything it extends: a `Combatant`
        // is a `Damageable`, and a call through the parent interface looks
        // for the parent's own itable. An ancestor is found by the name it
        // was declared with — this module may never have imported it.
        let mut implemented: Vec<u32> = Vec::new();
        for local in implements.get(*name).into_iter().flatten() {
            let Some(&ii) = iface_index.get(*local) else {
                // Not an interface the compiler can see. Recorded by the
                // name written, so the instance still answers to it.
                if !proto.interfaces.iter().any(|n| &**n == *local) {
                    proto.interfaces.push(Rc::from(*local));
                }
                continue;
            };
            let iface = &ifaces[ii as usize];
            let mut all = vec![ii];
            for ancestor in &iface.ancestors {
                let found = iface_index
                    .get(&**ancestor)
                    .copied()
                    .filter(|i| ifaces[*i as usize].name == *ancestor)
                    .or_else(|| {
                        ifaces
                            .iter()
                            .position(|p| p.name == *ancestor)
                            .map(|i| i as u32)
                    });
                match found {
                    Some(i) => all.push(i),
                    None => {
                        if !proto.interfaces.contains(ancestor) {
                            proto.interfaces.push(Rc::clone(ancestor));
                        }
                    }
                }
            }
            for i in all {
                if !implemented.contains(&i) {
                    implemented.push(i);
                }
            }
        }
        for &ii in implemented.iter() {
            let iface = &ifaces[ii as usize];
            if !proto.interfaces.contains(&iface.name) {
                proto.interfaces.push(Rc::clone(&iface.name));
            }
            let slots: Option<Vec<u16>> = iface
                .methods
                .iter()
                .map(|m| proto.vindex.get(m).copied())
                .collect();
            match slots {
                Some(s) => {
                    proto.itables.insert(ii, s);
                }
                // The class is missing a method its interface requires. The
                // type checker reports this first; this is the backstop that
                // keeps a class whose itable has a hole in it from compiling.
                None => missing.extend(
                    iface
                        .methods
                        .iter()
                        .filter(|m| !proto.vindex.contains_key(&**m))
                        .map(|m| (iface.name.to_string(), m.to_string())),
                ),
            }
        }
        if !missing.is_empty() {
            return Err(crate::compile::missing_methods(
                name,
                &missing,
                span.clone(),
            ));
        }
        let proto = proto;
        index.insert((*name).to_string(), classes.len() as ClassIdx);
        classes.push(proto);
    }

    Ok(Layouts {
        index,
        enums: imported.enums.clone(),
        interfaces: iface_index,
    })
}

/// Order classes so a parent is always built before its children.
fn order_by_depth(decls: &[ClassDecl<'_>]) -> Result<Vec<usize>, CompileError> {
    let position: HashMap<&str, usize> = decls.iter().enumerate().map(|(i, d)| (d.0, i)).collect();
    let mut done = vec![false; decls.len()];
    let mut out = Vec::with_capacity(decls.len());

    for start in 0..decls.len() {
        // Walk up to the root, then emit downwards.
        let mut chain = Vec::new();
        let mut cur = Some(start);
        while let Some(i) = cur {
            if done[i] {
                break;
            }
            if chain.contains(&i) {
                // `saule-semantic` rejects inheritance cycles, so this only
                // fires on an unanalysed module — but it must terminate
                // rather than loop.
                return Err(CompileError::unsupported(
                    "a cyclic class hierarchy",
                    decls[i].3.clone(),
                ));
            }
            chain.push(i);
            cur = decls[i].1.and_then(|p| position.get(p).copied());
        }
        for i in chain.into_iter().rev() {
            if !done[i] {
                done[i] = true;
                out.push(i);
            }
        }
    }
    Ok(out)
}

fn build_one(
    name: &str,
    self_idx: ClassIdx,
    parent: Option<ClassIdx>,
    members: &[saule_ast::Spanned<ClassMember>],
    built: &[ClassProto],
    span: &std::ops::Range<usize>,
) -> Result<ClassProto, CompileError> {
    // A class with no `init` promotes its *private* defaulted fields to
    // statics, evaluated once at class-declaration time — the rule
    // `README.md` states under Static Members, and what lets a class stand
    // in for a small module.
    //
    // `is_private` is the half that used to be missing. Promoting a public
    // `n: integer = 5` too made the plainest class there is — fields with
    // defaults, no constructor — silently share them between instances and
    // refuse `c.n = 9`, reported as "class `C` declares no instance field
    // `n`" about a field declared one line up. A public field with a default
    // is an ordinary instance field whose default runs at construction,
    // which is what writing it that way says.
    let has_init = members
        .iter()
        .any(|m| matches!(&m.value, ClassMember::Method(me) if me.name == "init" && !me.is_static));

    let mut own_fields: Vec<Rc<str>> = Vec::new();
    let mut statics: Vec<Rc<str>> = Vec::new();
    let mut instance_methods: Vec<(Rc<str>, usize)> = Vec::new();
    let mut static_methods: Vec<(Rc<str>, usize)> = Vec::new();

    for (i, m) in members.iter().enumerate() {
        match &m.value {
            ClassMember::Field {
                is_static,
                is_private,
                name: fname,
                default,
                ..
            } => {
                if *is_static || (!has_init && *is_private && default.is_some()) {
                    statics.push(Rc::from(fname.as_str()));
                } else {
                    own_fields.push(Rc::from(fname.as_str()));
                }
            }
            ClassMember::Method(me) => {
                if me.is_static {
                    static_methods.push((Rc::from(me.name.as_str()), i));
                } else {
                    instance_methods.push((Rc::from(me.name.as_str()), i));
                }
            }
        }
    }

    // Fields: the parent's slots, then this class's own. A redeclared name
    // keeps the parent's slot so the prefix invariant survives shadowing.
    let parent_proto = parent.map(|p| &built[p as usize]);
    // Built through `FieldLayout::build`, the runtime's own rule for laying
    // out a subclass over its parent (§24.2).
    let own_defs: Vec<saule_runtime::value::FieldDef> = own_fields
        .iter()
        .map(|n| saule_runtime::value::FieldDef {
            name: n.to_string(),
        })
        .collect();
    let layout = FieldLayout::build(parent_proto.map(|p| p.layout.as_ref()), &own_defs);
    if layout.len() > u8::MAX as usize {
        return Err(CompileError::unsupported(
            "a class with more than 255 fields",
            span.clone(),
        ));
    }

    // Vtable: a copy of the parent's, overrides written in place, new
    // methods appended. `usize::MAX` is a placeholder for "body not compiled
    // yet"; codegen fills it in.
    let mut vtable: Vec<u32> = parent_proto.map(|p| p.vtable.clone()).unwrap_or_default();
    // Inherited slots keep naming the ancestor that declared them, so their
    // proto index is still read out of that ancestor's chunk. See
    // `ClassProto::vowner`.
    let mut vowner: Vec<ClassIdx> = parent_proto.map(|p| p.vowner.clone()).unwrap_or_default();
    let mut vindex: HashMap<Rc<str>, u16> =
        parent_proto.map(|p| p.vindex.clone()).unwrap_or_default();
    let mut member_of_slot: HashMap<u16, usize> = HashMap::new();
    for (mname, member_i) in instance_methods {
        match vindex.get(&mname) {
            Some(&slot) => {
                // An override: this class supplies the body, so the slot
                // stops naming the ancestor.
                //
                // **And the inherited index has to go.** What the clone
                // above put here is the ancestor's proto — a real, filled
                // index whenever the ancestor came from another module —
                // and codegen has not run yet. A subclass laid out after
                // this one and before that codegen would clone *that* value
                // and keep it, because Pass 2a only fills a slot still
                // holding `u32::MAX`. The result was a grandchild running
                // its grandparent's method, or reading a proto index past
                // the end of its own module's vector.
                vtable[slot as usize] = u32::MAX;
                vowner[slot as usize] = self_idx;
                member_of_slot.insert(slot, member_i);
            }
            None => {
                let slot = vtable.len() as u16;
                vtable.push(u32::MAX);
                vowner.push(self_idx);
                vindex.insert(Rc::clone(&mname), slot);
                member_of_slot.insert(slot, member_i);
            }
        }
    }
    debug_assert_eq!(vowner.len(), vtable.len(), "one owner per vtable slot");
    if vtable.len() > u8::MAX as usize {
        return Err(CompileError::unsupported(
            "a class with more than 255 methods",
            span.clone(),
        ));
    }
    // What a packed class-and-static operand can name (`op::pack_static`).
    if self_idx >= crate::op::MAX_STATIC_CLASSES {
        return Err(CompileError::unsupported(
            "a program with more than 16384 classes",
            span.clone(),
        ));
    }

    // Inherited entries keep naming the class that declared them, so a
    // subclass finds a parent's `static fn` in one probe and still loads it
    // from the parent's own proto vector.
    let mut smindex: HashMap<Rc<str>, crate::chunk::StaticSlot> =
        parent_proto.map(|p| p.smindex.clone()).unwrap_or_default();
    let mut static_slots: Vec<usize> = Vec::new();
    for (mname, member_i) in static_methods {
        smindex.insert(
            mname,
            crate::chunk::StaticSlot {
                class: self_idx,
                slot: static_slots.len() as u16,
            },
        );
        static_slots.push(member_i);
    }

    // Inherited entries keep pointing at the class that declared them, so
    // every reader and writer of an inherited static addresses the one cell
    // the parent initialized — the tree-walker's `declaring_static_field`
    // rule, expressed as data. Only this class's *own* statics claim slots
    // in this class's storage, so `n_statics` counts from zero rather than
    // continuing the parent's.
    let mut sindex: HashMap<Rc<str>, crate::chunk::StaticSlot> =
        parent_proto.map(|p| p.sindex.clone()).unwrap_or_default();
    let mut n_statics = 0u16;
    for s in statics {
        // A redeclared static shadows the parent's, which is what the
        // tree-walker does too: the subclass's own `static_fields` entry is
        // found before the chain walk reaches the parent.
        sindex.insert(
            s,
            crate::chunk::StaticSlot {
                class: self_idx,
                slot: n_statics,
            },
        );
        n_statics += 1;
    }

    if static_slots.len() as u32 > crate::op::MAX_STATIC_SLOTS
        || n_statics as u32 > crate::op::MAX_STATIC_SLOTS
    {
        return Err(CompileError::unsupported(
            "a class with more than 1024 static fields or static methods",
            span.clone(),
        ));
    }

    let init = vindex.get("init").copied();

    Ok(ClassProto {
        name: Rc::from(name),
        // Overwritten by `compile_into`, which knows the module index.
        module: 0,
        parent,
        layout: Rc::new(layout),
        field_template: None,
        field_init: None,
        vtable,
        vowner,
        vindex,
        // Set by the caller, which is where the `implements` list lives.
        assignable: false,
        n_statics,
        sindex,
        statics_init: None,
        static_methods: static_slots.iter().map(|_| u32::MAX).collect(),
        smindex,
        itables: HashMap::new(),
        interfaces: Vec::new(),
        init,
        // Which member declaration fills each slot; codegen consumes this
        // and it is not part of the runtime shape.
        member_of_vslot: member_of_slot,
        member_of_sslot: static_slots,
    })
}
