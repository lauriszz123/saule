//! Turning a chunk's class and enum protos into runtime objects.
//!
//! This runs once per module, before its top level does. Everything it
//! builds is shared with the compiler's own view — the layout `Rc` in
//! particular — so the two cannot disagree about which slot holds what.

use std::cell::RefCell;
use std::rc::Rc;

use saule_runtime::Value;
use saule_runtime::fxhash::FxHashMap;
use saule_runtime::value::VmFunctionRef;

use crate::chunk::{Chunk, ClassProto, EnumProto};

use super::{Closure, VmShared};

/// Materialise one runtime `ClassObject` per `ClassProto`.
///
/// The layout `Rc` is **shared**, not rebuilt: the class the VM hands to an
/// instance and the layout the compiler resolved `GETF` against are the same
/// allocation, so they cannot disagree about which slot a field occupies
/// (§24.2).
///
/// The method maps are filled here too, from the chunk's flattened `vindex`
/// and `vtable`. They used to be left empty, on the reasoning that dispatch
/// goes through the vtable rather than the map — true for `CALLM`, and false
/// for everything that asks a *class* a question from outside the VM.
/// `display_value` asking "is there a `toString`?" got `no` and printed
/// `<instance of Money>` with no error at all.
///
/// Protos are ordered parents-first by Pass 1, so a parent is always
/// available when its child is built.
#[allow(clippy::type_complexity)]
pub(crate) fn build_classes(
    chunks: &[Rc<Chunk>],
    table: &Rc<Vec<ClassProto>>,
    weak: &std::rc::Weak<VmShared>,
) -> (
    Vec<Rc<saule_runtime::value::ClassObject>>,
    FxHashMap<usize, u32>,
    Vec<Rc<RefCell<Vec<Value>>>>,
) {
    let mut classes = Vec::with_capacity(table.len());
    let mut class_of = saule_runtime::fxhash::fxmap();
    let mut statics = Vec::with_capacity(table.len());
    build_classes_from(
        chunks,
        table,
        weak,
        0,
        &mut classes,
        &mut class_of,
        &mut statics,
    );
    (classes, class_of, statics)
}

/// Append runtime `ClassObject`s for `table[start..]` onto existing tables,
/// leaving earlier entries (and their `Rc` identities and statics) untouched.
pub(crate) fn build_classes_from(
    chunks: &[Rc<Chunk>],
    table: &Rc<Vec<ClassProto>>,
    weak: &std::rc::Weak<VmShared>,
    start: usize,
    classes: &mut Vec<Rc<saule_runtime::value::ClassObject>>,
    class_of: &mut FxHashMap<usize, u32>,
    statics: &mut Vec<Rc<RefCell<Vec<Value>>>>,
) {
    use saule_runtime::value::{ClassObject, MethodRef, SlotStatics};

    // A method proto captures nothing — it reaches module slots through
    // `GETMOD` and statics through `GETSTAT` — so an upvalue-free closure is
    // the whole of it, and one per method is enough.
    //
    // Loaded from the chunk of the module that **declared** the class: a
    // proto index only means something within its own chunk.
    let bind = |module: usize, target: u32| -> Option<Rc<VmFunctionRef>> {
        let chunk = chunks.get(module)?;
        (target != u32::MAX).then(|| {
            VmFunctionRef::new(Closure {
                proto: Rc::clone(chunk.proto(target)),
                chunk: Rc::clone(chunk),
                upvals: Vec::new(),
                shared: weak.clone(),
            })
        })
    };

    for proto in &table[start..] {
        let parent = proto.parent.map(|p| Rc::clone(&classes[p as usize]));

        // `vindex` and `vtable` are both prefix-extensions of the parent's,
        // so this map is already flattened in the sense `lookup_method`
        // requires: one probe finds an inherited method too.
        let methods = proto
            .vindex
            .iter()
            .filter_map(|(name, &slot)| {
                let target = proto.vtable.get(slot as usize).copied()?;
                // The **declaring** class's module, not this one's: an
                // inherited slot holds a proto index into the ancestor's
                // chunk. See `ClassProto::vowner`.
                let owner = *proto.vowner.get(slot as usize)?;
                let module = table.get(owner as usize)?.module;
                Some((name.to_string(), MethodRef(bind(module, target)?)))
            })
            .collect();
        let static_methods = proto
            .smindex
            .iter()
            // `smindex` is flattened, so an entry may name a parent — and
            // both the proto vector and the module it belongs to are the
            // *declaring* class's, not this one's.
            .filter_map(|(name, &s)| {
                let owner = &table[s.class as usize];
                let target = owner.static_methods.get(s.slot as usize).copied()?;
                Some((name.to_string(), MethodRef(bind(owner.module, target)?)))
            })
            .collect();

        // The statics `GETSTAT`/`SETSTAT` index, shared with the class
        // object so a read by name — `k.count` on a class held in a local,
        // which is `GETFX` — sees the same cell. Only this class's *own*
        // statics: `sindex` is flattened, and an inherited entry is found
        // on the parent, whose object carries it.
        let own = statics.len() as u32;
        let values = Rc::new(RefCell::new(vec![Value::Nil; proto.n_statics as usize]));
        let index = proto
            .sindex
            .iter()
            .filter(|(_, s)| s.class == own)
            .map(|(name, s)| (name.to_string(), s.slot))
            .collect();

        let interfaces: Vec<String> = proto.interfaces.iter().map(|i| i.to_string()).collect();

        let class = Rc::new(ClassObject {
            interfaces,
            name: proto.name.to_string(),
            parent,
            layout: Rc::clone(&proto.layout),
            methods,
            static_fields: RefCell::new(Default::default()),
            slot_statics: Some(SlotStatics {
                index,
                values: Rc::clone(&values),
            }),
            static_methods,
        });
        class_of.insert(Rc::as_ptr(&class) as usize, classes.len() as u32);
        classes.push(class);
        statics.push(values);
    }
}

/// Every enum's name and its variants' names, as the `SauleStr`s a variant
/// object holds, made once per engine and indexed like `VmShared::enums`.
///
/// Constructing a payload variant — `Event.Click(x, y)` — used to build both
/// names afresh: a `String` from the enum table and a `SauleStr` box around
/// it, twice. That was four of the seven allocations each construction made,
/// for strings that never change. Cloning these is a refcount bump each.
pub(crate) fn build_variant_names(table: &Rc<Vec<EnumProto>>) -> Vec<VariantNames> {
    let mut out = Vec::with_capacity(table.len());
    build_variant_names_from(table, 0, &mut out);
    out
}

pub(crate) fn build_variant_names_from(
    table: &Rc<Vec<EnumProto>>,
    start: usize,
    out: &mut Vec<VariantNames>,
) {
    use saule_runtime::value::SauleStr;
    out.extend(table[start..].iter().map(|proto| {
        VariantNames {
            enum_name: SauleStr::from(&*proto.name),
            variants: proto
                .variants
                .iter()
                .map(|v| SauleStr::from(&*v.name))
                .collect(),
        }
    }));
}

/// One enum's names — see [`build_variant_names`].
#[derive(Debug)]
pub(crate) struct VariantNames {
    pub(crate) enum_name: saule_runtime::value::SauleStr,
    /// By tag.
    pub(crate) variants: Vec<saule_runtime::value::SauleStr>,
}

/// Materialise one runtime enum per `EnumProto`.
///
/// Bare and valued variants are **singletons**, so `Status.Alive` is the
/// same `Rc` every time it is mentioned and identity comparison works
/// (§9.1). A tuple variant has no singleton: each call constructs a
/// fresh object carrying its own payload, stamped with the same tag.
pub(crate) fn build_enums(
    chunks: &[Rc<Chunk>],
    table: &Rc<Vec<EnumProto>>,
    weak: &std::rc::Weak<VmShared>,
) -> Vec<Rc<saule_runtime::value::EnumObject>> {
    let mut enums = Vec::with_capacity(table.len());
    build_enums_from(chunks, table, weak, 0, &mut enums);
    enums
}

/// Append runtime `EnumObject`s for `table[start..]` onto `enums`.
pub(crate) fn build_enums_from(
    chunks: &[Rc<Chunk>],
    table: &Rc<Vec<EnumProto>>,
    weak: &std::rc::Weak<VmShared>,
    start: usize,
    enums: &mut Vec<Rc<saule_runtime::value::EnumObject>>,
) {
    use saule_runtime::value::{EnumObject, EnumVariantObject, MethodRef};
    for proto in &table[start..] {
        // A variant's value indexes the *declaring* module's pool.
        let chunk = &chunks[proto.module];
        let mut variants = saule_runtime::fxhash::FxHashMap::default();
        let mut by_tag = Vec::with_capacity(proto.variants.len());
        let mut tags = saule_runtime::fxhash::FxHashMap::default();
        let mut tuple_variants = saule_runtime::fxhash::FxHashMap::default();

        for (tag, v) in proto.variants.iter().enumerate() {
            tags.insert(v.name.to_string(), tag as u32);
            if v.arity > 0 {
                tuple_variants.insert(v.name.to_string(), v.arity as usize);
                by_tag.push(None);
                continue;
            }
            let obj = Rc::new(EnumVariantObject::valued(
                proto.name.to_string().into(),
                v.name.to_string().into(),
                tag as u32,
                // A variant whose value is an expression has none yet;
                // its declaration sets it when it runs.
                v.value.map(|k| chunk.constants[k as usize].clone()),
                None,
            ));
            variants.insert(v.name.to_string(), Rc::clone(&obj));
            by_tag.push(Some(obj));
        }

        // An enum method captures nothing — module slots through
        // `GETMOD`, statics through `GETSTAT` — so an upvalue-free
        // closure over the *declaring* module's chunk is the whole of
        // it, exactly as a class method's is. A proto index only means
        // something within its own chunk, which is why this reads
        // `proto.module` rather than the running one.
        let methods = proto
            .methods
            .iter()
            .filter(|&(_, &target)| target != u32::MAX)
            .map(|(name, &target)| {
                (
                    name.to_string(),
                    MethodRef(VmFunctionRef::new(Closure {
                        proto: Rc::clone(chunk.proto(target)),
                        chunk: Rc::clone(chunk),
                        upvals: Vec::new(),
                        shared: weak.clone(),
                    })),
                )
            })
            .collect();

        let e = Rc::new(EnumObject {
            name: proto.name.to_string(),
            variants: variants.clone(),
            by_tag,
            tags,
            tuple_variants,
            methods,
        });
        for v in variants.values() {
            *v.enum_obj.borrow_mut() = Some(Rc::clone(&e));
        }
        enums.push(e);
    }
}
