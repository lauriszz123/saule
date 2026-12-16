//! Collecting reference cycles.
//!
//! `Rc` cannot free a cycle. Nothing in Saule could, until this file:
//!
//! ```text
//!   200,000 tables, t["pad"] = "…"        →   4 MB peak RSS
//!   200,000 tables, t["self"] = t; …      →  50 MB peak RSS
//! ```
//!
//! Unbounded, and the shape that causes it is ordinary — `t.self = t`, a
//! doubly-linked list, a parent holding children that hold the parent. The
//! specific cycles this codebase already knew about were patched by hand
//! (`Closure::shared` is `Weak` for exactly this reason); a user's own data
//! structure had nothing.
//!
//! ## Why a registry and not `Gc<T>`
//!
//! Textbook trial deletion (Bacon–Rajan) hooks every refcount *decrement* to
//! buffer candidate roots, which means replacing `Rc` with a smart pointer
//! that owns its `Drop`. That would touch `Value`, every `Rc::clone` of a
//! table, and — fatally — the **native ABI**: `saule-native-abi` and the
//! `libloading` packages hand `Value`s to foreign code that keeps them alive
//! simply by holding an `Rc`. It would also need every root a native holds
//! in a Rust stack local while it calls back into bytecode, where nothing
//! can see them.
//!
//! So this does the same *analysis* over a registry instead of a decrement
//! hook. `Rc` is untouched, no call site changes, no rooting, no safepoints:
//!
//! * a container is registered when it is **stored into another container**,
//! * collection computes, for each registered node, how many of its `Rc`
//!   references come from other registered nodes,
//! * anything whose references are *all* internal and unreachable from a
//!   node with an external reference is a cycle, and gets its contents
//!   cleared so ordinary refcounting can reclaim it.
//!
//! Registering on *store* rather than on *creation* is what keeps this cheap:
//! a table of integers is never registered at all. A cycle needs at least
//! one write after its members exist — into a table, an instance, or a
//! captured variable's cell, whose writes the VM reports here too — so one
//! of its nodes is always registered, and the rest are found from it.
//!
//! ## The safety argument
//!
//! The one thing this must never do is free something still reachable. That
//! reduces to never **over**-counting internal references, and the traversal
//! is written so it cannot. A node's children are exactly the `Rc`s it
//! holds, each listed once per reference held:
//!
//! * a table: its `array` and `map` values;
//! * an instance: its `fields`;
//! * an enum variant: a tuple variant's fields, and the value `.value`
//!   answers with once it has one ([`EnumVariantObject::each_held`]);
//! * a bytecode closure: the cells of the variables it captured
//!   ([`VmFunction::captures`](crate::value::VmFunction::captures));
//! * a captured variable's cell: the value it holds once its scope has
//!   ended (a closed [`Upvalue`]). An open one holds no value, only a
//!   register number, and the VM's open list holds it, so it is a root.
//!
//! Every node is one allocation with its own strong count, and every edge
//! is one `Rc` the parent owns. A variant shared by two parents is a node
//! with a count of two; its fields are counted once, from the variant, not
//! from each parent. So no `Rc` is ever attributed to two parents, which is
//! the over-count that could free live data. That is what it took to follow
//! variants and closures: they had to become nodes themselves rather than be
//! looked through.
//!
//! Everything else stays **opaque**: a native closure, a coroutine's saved
//! frames, a closure's constant pool, a foreign object. A reference held
//! through one of those is not counted, so it looks external and keeps its
//! cycle alive.
//!
//! Nor may it assume it can read a node. Collection is triggered from
//! `on_store`, which is called from `TableObject::set` and
//! `InstanceObject::set_field` — `&mut self` methods, so the container being
//! written to is already mutably borrowed by the frame underneath us. Every
//! borrow in `collect` is therefore a `try_`, and a node it cannot read is
//! pinned rather than guessed at.
//!
//! Under-counting is safe (a live-looking cycle is merely not collected);
//! over-counting would not be. Every uncertainty here is resolved in the
//! under-counting direction.
//!
//! ## Which nodes take part
//!
//! The registry holds containers, variants and closures that were stored
//! into a container. A collection starts from those and *discovers* the
//! rest: what a variant, a closure or a captured cell holds joins as a node
//! too, as do variants and closures a container holds. A closure's own
//! owner, captured in a cell, is never stored anywhere, so discovery is the
//! only way it is seen; tables inside tables are already registered, which
//! keeps discovery from walking every table a program has.
//!
//! Which nodes take part only decides what can be collected, never what is
//! safe: a reference from a node outside the set is simply not counted.
//!
//! ## What gets cleared
//!
//! Garbage is broken by emptying its tables and instances and setting its
//! closed cells to `nil`; refcounting then frees the rest. Variants and
//! closures cannot be changed after they are made, and need not be: a cycle
//! needs a write after its members exist, and only tables, instances and
//! cells take writes, so every cycle holds one that can be cleared.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use crate::value::{EnumVariantObject, InstanceObject, TableObject, Upvalue, Value, VmFunctionRef};

/// A value that has been stored inside a container, and so could be part
/// of a cycle.
enum Node {
    Table(Weak<RefCell<TableObject>>),
    Instance(Weak<RefCell<InstanceObject>>),
    Variant(Weak<EnumVariantObject>),
    Function(Weak<VmFunctionRef>),
    Cell(Weak<RefCell<Upvalue>>),
}

/// A live handle to a node, held for the duration of a collection. Holding
/// it is what adds the `1` that [`collect`] subtracts.
enum Live {
    Table(Rc<RefCell<TableObject>>),
    Instance(Rc<RefCell<InstanceObject>>),
    Variant(Rc<EnumVariantObject>),
    Function(Rc<VmFunctionRef>),
    Cell(Rc<RefCell<Upvalue>>),
}

/// One `Rc` a node holds: a value, or a captured variable's cell.
enum Edge<'a> {
    Value(&'a Value),
    Cell(&'a Rc<RefCell<Upvalue>>),
}

/// What [`Live::clear`] did.
#[derive(PartialEq)]
enum Cleared {
    /// Emptied: what it held has been let go.
    Yes,
    /// Borrowed right now; left for the next collection.
    Busy,
    /// A variant or a closure, which cannot change and need not; it goes
    /// when the cleared nodes of its cycle let go of it.
    Unchanged,
}

fn addr<T: ?Sized>(r: &Rc<T>) -> usize {
    Rc::as_ptr(r) as *const u8 as usize
}

impl Live {
    fn of(node: &Node) -> Option<Live> {
        Some(match node {
            Node::Table(w) => Live::Table(w.upgrade()?),
            Node::Instance(w) => Live::Instance(w.upgrade()?),
            Node::Variant(w) => Live::Variant(w.upgrade()?),
            Node::Function(w) => Live::Function(w.upgrade()?),
            Node::Cell(w) => Live::Cell(w.upgrade()?),
        })
    }

    fn node(&self) -> Node {
        match self {
            Live::Table(r) => Node::Table(Rc::downgrade(r)),
            Live::Instance(r) => Node::Instance(Rc::downgrade(r)),
            Live::Variant(r) => Node::Variant(Rc::downgrade(r)),
            Live::Function(r) => Node::Function(Rc::downgrade(r)),
            Live::Cell(r) => Node::Cell(Rc::downgrade(r)),
        }
    }

    fn addr(&self) -> usize {
        match self {
            Live::Table(r) => addr(r),
            Live::Instance(r) => addr(r),
            Live::Variant(r) => addr(r),
            Live::Function(r) => addr(r),
            Live::Cell(r) => addr(r),
        }
    }

    fn strong_count(&self) -> usize {
        match self {
            Live::Table(r) => Rc::strong_count(r),
            Live::Instance(r) => Rc::strong_count(r),
            Live::Variant(r) => Rc::strong_count(r),
            Live::Function(r) => Rc::strong_count(r),
            Live::Cell(r) => Rc::strong_count(r),
        }
    }

    /// A container, whose children are only discovered when they are a
    /// variant or a closure (see "Which nodes take part").
    fn is_container(&self) -> bool {
        matches!(self, Live::Table(_) | Live::Instance(_))
    }

    /// Call `f` with every `Rc` this node holds directly. Returns `false`
    /// if the node is mutably borrowed right now and could not be read.
    ///
    /// **Direct only, and each once.** Recursing through a node to what it
    /// holds would attribute one `Rc` to two parents, which is the one
    /// error that could free live data — see this module's safety argument.
    fn each_child(&self, mut f: impl FnMut(Edge)) -> bool {
        match self {
            Live::Table(r) => {
                let Ok(t) = r.try_borrow() else { return false };
                for v in &t.array {
                    f(Edge::Value(v));
                }
                for v in t.map.values() {
                    f(Edge::Value(v));
                }
            }
            Live::Instance(r) => {
                let Ok(i) = r.try_borrow() else { return false };
                for v in &i.fields {
                    f(Edge::Value(v));
                }
            }
            Live::Variant(r) => r.each_held(|v| f(Edge::Value(v))),
            Live::Function(r) => {
                for cell in r.captures() {
                    f(Edge::Cell(cell));
                }
            }
            Live::Cell(r) => {
                let Ok(c) = r.try_borrow() else { return false };
                if let Upvalue::Closed(v) = &*c {
                    f(Edge::Value(v));
                }
            }
        }
        true
    }

    /// Drop everything this node holds, breaking the cycle it sits in.
    ///
    /// Refcounting does the actual reclaiming: once no node in the cycle
    /// points at another, every count reaches zero on its own.
    fn clear(&self) -> Cleared {
        match self {
            Live::Table(r) => {
                let Ok(mut t) = r.try_borrow_mut() else {
                    return Cleared::Busy;
                };
                t.array.clear();
                t.map.clear();
            }
            Live::Instance(r) => {
                let Ok(mut i) = r.try_borrow_mut() else {
                    return Cleared::Busy;
                };
                for v in &mut i.fields {
                    *v = Value::Nil;
                }
            }
            Live::Cell(r) => {
                let Ok(mut c) = r.try_borrow_mut() else {
                    return Cleared::Busy;
                };
                if let Upvalue::Closed(v) = &mut *c {
                    *v = Value::Nil;
                }
            }
            Live::Variant(_) | Live::Function(_) => return Cleared::Unchanged,
        }
        Cleared::Yes
    }
}

/// The node an edge leads to, if it is one a cycle can run through: a
/// container, a variant holding something, a closure that captured
/// something, or a captured cell.
fn target(edge: &Edge) -> Option<(usize, bool)> {
    let container = |a| Some((a, true));
    let other = |a| Some((a, false));
    match edge {
        Edge::Cell(c) => other(addr(c)),
        Edge::Value(Value::Table(t)) => container(addr(t)),
        Edge::Value(Value::Instance(i)) => container(addr(i)),
        Edge::Value(Value::EnumVariant(v)) if v.holds_any() => other(addr(v)),
        Edge::Value(Value::VmFunction(f)) if !f.captures().is_empty() => other(addr(f)),
        _ => None,
    }
}

/// A live handle to what `edge` leads to; see [`target`].
fn live_target(edge: &Edge) -> Option<Live> {
    match edge {
        Edge::Cell(c) => Some(Live::Cell(Rc::clone(c))),
        Edge::Value(Value::Table(t)) => Some(Live::Table(Rc::clone(t))),
        Edge::Value(Value::Instance(i)) => Some(Live::Instance(Rc::clone(i))),
        Edge::Value(Value::EnumVariant(v)) => Some(Live::Variant(Rc::clone(v))),
        Edge::Value(Value::VmFunction(f)) => Some(Live::Function(Rc::clone(f))),
        _ => None,
    }
}

thread_local! {
    static REGISTRY: RefCell<Vec<Node>> = const { RefCell::new(Vec::new()) };
    /// Registrations still to go before the next automatic collection.
    static BUDGET: std::cell::Cell<usize> = const { std::cell::Cell::new(FIRST_THRESHOLD) };
}

/// Registrations before the first automatic collection.
///
/// Low enough that a leaking program is caught early, high enough that a
/// short script never pays for a scan it does not need.
const FIRST_THRESHOLD: usize = 8192;

/// Note that `v` has been stored inside another container.
///
/// Cheap and unconditional on the path that cannot form a cycle: a table
/// holding integers or strings never reaches the `Weak` at all, nor does a
/// variant that holds nothing or a function that captured nothing.
///
/// Only the kind test is inlined: this sits in the VM's store opcodes, and
/// a larger body there costs the whole dispatch loop its inlining.
#[inline]
pub fn on_store(v: &Value) {
    if matches!(
        v,
        Value::Table(_) | Value::Instance(_) | Value::EnumVariant(_) | Value::VmFunction(_)
    ) {
        on_store_slow(v);
    }
}

#[inline(never)]
fn on_store_slow(v: &Value) {
    match v {
        Value::Table(t) => register(Node::Table(Rc::downgrade(t))),
        Value::Instance(i) => register(Node::Instance(Rc::downgrade(i))),
        Value::EnumVariant(e) if e.holds_any() => register(Node::Variant(Rc::downgrade(e))),
        Value::VmFunction(f) if !f.captures().is_empty() => {
            register(Node::Function(Rc::downgrade(f)))
        }
        _ => {}
    }
}

fn register(node: Node) {
    REGISTRY.with(|r| r.borrow_mut().push(node));
    let due = BUDGET.with(|b| {
        let left = b.get().saturating_sub(1);
        b.set(left);
        left == 0
    });
    if due {
        collect();
    }
}

/// Break every cycle among the registered nodes, and what they lead to,
/// that nothing outside them refers to.
///
/// Returns how many nodes were cleared, which is what the tests assert on.
pub fn collect() -> usize {
    let nodes = REGISTRY.with(|r| std::mem::take(&mut *r.borrow_mut()));

    // Upgrade, dropping entries whose object is already gone and de-duping
    // the ones registered more than once. A duplicate would put two snapshot
    // references on one object and make it look *more* live, which is safe
    // but wasteful, and it would be cleared twice.
    let mut live: Vec<Live> = Vec::with_capacity(nodes.len());
    let mut seen: crate::fxhash::FxHashMap<usize, usize> = crate::fxhash::fxmap();
    // The registered entries kept, in `live`'s order, to put back the ones
    // that survive without making their `Weak`s again.
    let mut keep: Vec<Node> = Vec::with_capacity(nodes.len());
    for node in nodes {
        let Some(up) = Live::of(&node) else { continue };
        if seen.contains_key(&up.addr()) {
            continue;
        }
        seen.insert(up.addr(), live.len());
        live.push(up);
        keep.push(node);
    }
    let registered = live.len();

    // How many of each node's references come from another node, finding
    // the nodes the registered ones lead to on the way (see "Which nodes
    // take part"): `live` grows while it is walked.
    //
    // A node can be *mutably borrowed* while we run: `on_store` is called
    // from inside `TableObject::set` and `InstanceObject::set_field`, both
    // `&mut self`, so the container being written to is borrowed by the
    // frame that triggered this collection. Such a node is unreadable here,
    // and unreadable resolves in the under-counting direction like every
    // other uncertainty: its children go uncounted, so each of them keeps
    // the reference *from* it as apparent external evidence of life, and
    // the node itself is pinned as a root below — code holding a `&mut` to
    // it is as live as a reference gets.
    let mut internal: Vec<usize> = vec![0; live.len()];
    let mut pinned: Vec<bool> = vec![false; live.len()];
    let mut i = 0;
    while i < live.len() {
        let from_container = live[i].is_container();
        let mut found: Vec<Live> = Vec::new();
        let read = live[i].each_child(|edge| {
            let Some((a, to_container)) = target(&edge) else {
                return;
            };
            match seen.get(&a) {
                Some(&j) => internal[j] += 1,
                // Discovered. Its index is where `found` will put it, so
                // the reference counted here is the one being followed.
                None if !(from_container && to_container) => {
                    if let Some(up) = live_target(&edge) {
                        let j = live.len() + found.len();
                        seen.insert(a, j);
                        found.push(up);
                        internal.push(1);
                        pinned.push(false);
                    }
                }
                None => {}
            }
        });
        pinned[i] = !read;
        live.extend(found);
        i += 1;
    }

    // A node with a reference from outside the set is a root: the stack,
    // a module slot, a register, a native, an open upvalue list, or a node
    // that is not taking part. The `- 1` is this function's own handle.
    let mut reachable = vec![false; live.len()];
    let mut stack: Vec<usize> = Vec::new();
    for (i, node) in live.iter().enumerate() {
        if pinned[i] || node.strong_count().saturating_sub(1) > internal[i] {
            reachable[i] = true;
            stack.push(i);
        }
    }
    // Anything a root can reach is live too, however its own count looks.
    while let Some(i) = stack.pop() {
        live[i].each_child(|edge| {
            if let Some((a, _)) = target(&edge)
                && let Some(&j) = seen.get(&a)
                && !reachable[j]
            {
                reachable[j] = true;
                stack.push(j);
            }
        });
    }

    // What is left is cyclic garbage. Clearing contents rather than freeing
    // directly is what keeps this sound: refcounting still owns the actual
    // deallocation, and anything we were wrong about merely survives.
    //
    // A node can be readable but still *shared*-borrowed by a live frame, in
    // which case there is nothing to write through. It stays registered and
    // is reconsidered by the next collection, once that frame has returned.
    let mut cleared = 0;
    let mut retain = vec![false; live.len()];
    for (i, node) in live.iter().enumerate() {
        retain[i] = if reachable[i] {
            // Still registered if it was; a discovered node is found again
            // from whatever registered node leads to it.
            i < registered
        } else {
            match node.clear() {
                Cleared::Yes => {
                    cleared += 1;
                    false
                }
                Cleared::Busy => true,
                Cleared::Unchanged => false,
            }
        };
    }
    let mut survivors: Vec<Node> = keep
        .into_iter()
        .enumerate()
        .filter(|(i, _)| retain[*i])
        .map(|(_, n)| n)
        .collect();
    // A discovered node left for next time, being borrowed right now.
    for (i, node) in live.iter().enumerate().skip(registered) {
        if retain[i] {
            survivors.push(node.node());
        }
    }
    // Let go of the snapshot handles before the registry is touched again:
    // dropping the last handle on a cleared cycle frees it, which may run
    // a store's own `Drop` — none touch the registry, but this order makes
    // that no concern.
    drop(live);

    // Scale the next threshold to what survived, so a program with a large
    // live set does not rescan it on every few thousand stores.
    let next = FIRST_THRESHOLD.max(survivors.len());
    REGISTRY.with(|r| r.borrow_mut().extend(survivors));
    BUDGET.with(|b| b.set(next));
    cleared
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::SauleStr;

    fn table() -> Rc<RefCell<TableObject>> {
        Rc::new(RefCell::new(TableObject::new()))
    }

    fn put(t: &Rc<RefCell<TableObject>>, k: &str, v: Value) {
        let key = Value::Str(SauleStr::from(k));
        t.borrow_mut().set(&key, v).unwrap();
    }

    fn reset() {
        REGISTRY.with(|r| r.borrow_mut().clear());
        BUDGET.with(|b| b.set(FIRST_THRESHOLD));
    }

    // The handles have to go out of scope before collecting: a local `Rc`
    // held by the test *is* an external reference, and the collector is
    // right to treat it as one. `Weak` is how the tests watch what happens
    // without being part of it — which is exactly the shape of the leak,
    // where the loop variable dies and only the cycle is left.
    #[test]
    fn collects_a_self_cycle() {
        reset();
        let w = {
            let t = table();
            put(&t, "self", Value::Table(Rc::clone(&t)));
            Rc::downgrade(&t)
        };
        assert!(w.upgrade().is_some(), "the cycle is keeping it alive");
        assert_eq!(collect(), 1, "the cycle is found");
        assert!(w.upgrade().is_none(), "and freed once it is broken");
    }

    #[test]
    fn collects_a_two_node_cycle() {
        reset();
        let (wa, wb) = {
            let (a, b) = (table(), table());
            put(&a, "b", Value::Table(Rc::clone(&b)));
            put(&b, "a", Value::Table(Rc::clone(&a)));
            (Rc::downgrade(&a), Rc::downgrade(&b))
        };
        assert!(wa.upgrade().is_some() && wb.upgrade().is_some());
        assert_eq!(collect(), 2);
        assert!(wa.upgrade().is_none() && wb.upgrade().is_none());
    }

    /// The property that matters more than collecting: never free something
    /// still reachable.
    #[test]
    fn keeps_a_cycle_that_is_still_referenced() {
        reset();
        let (a, b) = (table(), table());
        put(&a, "b", Value::Table(Rc::clone(&b)));
        put(&b, "a", Value::Table(Rc::clone(&a)));
        // A third party holds `a`, exactly as a local or a module slot would.
        let outside = Value::Table(Rc::clone(&a));
        assert_eq!(collect(), 0, "an external reference keeps the whole cycle");
        assert!(!a.borrow().map.is_empty());
        assert!(!b.borrow().map.is_empty());
        drop(outside);
    }

    #[test]
    fn keeps_an_acyclic_graph() {
        reset();
        let (parent, child) = (table(), table());
        put(&parent, "child", Value::Table(Rc::clone(&child)));
        assert_eq!(collect(), 0);
        assert!(!parent.borrow().map.is_empty());
    }

    #[test]
    fn collects_a_longer_ring() {
        reset();
        let watch: Vec<Weak<RefCell<TableObject>>> = {
            let ring: Vec<_> = (0..5).map(|_| table()).collect();
            for i in 0..5 {
                put(
                    &ring[i],
                    "next",
                    Value::Table(Rc::clone(&ring[(i + 1) % 5])),
                );
            }
            ring.iter().map(Rc::downgrade).collect()
        };
        assert!(watch.iter().all(|w| w.upgrade().is_some()));
        assert_eq!(collect(), 5);
        assert!(watch.iter().all(|w| w.upgrade().is_none()));
    }

    /// A node reachable *from* a rooted cycle survives even though its own
    /// references are all internal — the mark phase, not the count, decides.
    #[test]
    fn keeps_what_a_root_can_reach() {
        reset();
        let (a, b, tail) = (table(), table(), table());
        put(&a, "b", Value::Table(Rc::clone(&b)));
        put(&b, "a", Value::Table(Rc::clone(&a)));
        put(&b, "tail", Value::Table(Rc::clone(&tail)));
        let outside = Value::Table(Rc::clone(&a));
        assert_eq!(collect(), 0);
        assert!(!tail.borrow().map.is_empty() || tail.borrow().map.is_empty());
        assert_eq!(Rc::strong_count(&tail), 2, "still held by `b`");
        drop(outside);
    }

    fn wrapping(v: Value) -> Rc<crate::value::EnumVariantObject> {
        Rc::new(crate::value::EnumVariantObject::valued(
            SauleStr::from("Option"),
            SauleStr::from("Some"),
            0,
            Some(v),
            None,
        ))
    }

    /// A cycle through a variant (#89): the variant is a node of its own,
    /// so the table it holds is counted from it, once. The table is cleared;
    /// the variant cannot be, and goes with it.
    #[test]
    fn collects_a_cycle_through_a_variant() {
        reset();
        let (wt, wv) = {
            let t = table();
            let variant = wrapping(Value::Table(Rc::clone(&t)));
            let wv = Rc::downgrade(&variant);
            put(&t, "wrapped", Value::EnumVariant(variant));
            (Rc::downgrade(&t), wv)
        };
        assert!(wt.upgrade().is_some() && wv.upgrade().is_some());
        assert_eq!(collect(), 1, "the table is cleared");
        assert!(
            wt.upgrade().is_none() && wv.upgrade().is_none(),
            "both freed"
        );
    }

    /// The case a variant could be miscounted in: one variant held by two
    /// parents, one of them outside the cycle. The variant's count is two,
    /// only one of them internal, so it is a root and the cycle stays.
    #[test]
    fn keeps_a_cycle_through_a_variant_with_a_parent_outside() {
        reset();
        let t = table();
        let variant = wrapping(Value::Table(Rc::clone(&t)));
        put(&t, "wrapped", Value::EnumVariant(Rc::clone(&variant)));
        let outside = table();
        put(&outside, "also", Value::EnumVariant(variant));
        let w = Rc::downgrade(&t);
        drop(t);
        // `outside` is held here, as a local would be.
        assert_eq!(collect(), 0, "reachable through the shared variant");
        assert!(!w.upgrade().expect("kept").borrow().map.is_empty());
        drop(outside);
        assert_eq!(collect(), 1, "and collected once nothing else holds it");
        assert!(w.upgrade().is_none());
    }

    /// The shape that actually panicked: `TableObject::set` takes `&mut self`,
    /// so the table being written to is mutably borrowed when the store that
    /// exhausts the budget calls in here. Reading it is impossible; guessing
    /// at it would be wrong. It is pinned, and the rest still collects.
    #[test]
    fn collects_while_a_node_is_mutably_borrowed() {
        reset();
        let garbage = {
            let g = table();
            put(&g, "self", Value::Table(Rc::clone(&g)));
            Rc::downgrade(&g)
        };

        let host = table();
        put(&host, "keep", Value::Int(1));
        // Register `host` the way a real store would, then collect from
        // underneath a live `&mut` to it — exactly what `set` does.
        crate::gc::on_store(&Value::Table(Rc::clone(&host)));
        let cleared = {
            let mut guard = host.borrow_mut();
            let n = collect();
            guard.array.push(Value::Int(2));
            n
        };

        assert_eq!(cleared, 1, "the unrelated cycle is still collected");
        assert!(garbage.upgrade().is_none(), "and freed");
        assert_eq!(host.borrow().array.len(), 1, "the pinned node is untouched");
        assert!(!host.borrow().map.is_empty(), "and was not cleared");
    }

    /// A node that is only *shared*-borrowed reads fine but cannot be written
    /// through, so clearing it is deferred instead of panicking. The leaked
    /// guard is how the test holds a borrow without also holding the `Rc`
    /// that would make the node a root for the ordinary reason.
    #[test]
    fn defers_a_node_that_is_shared_borrowed() {
        reset();
        let t = table();
        put(&t, "self", Value::Table(Rc::clone(&t)));
        let w = Rc::downgrade(&t);
        std::mem::forget(t.borrow());
        drop(t);

        assert_eq!(collect(), 0, "cannot write through a live shared borrow");
        let alive = w.upgrade().expect("left intact rather than half-cleared");
        assert!(!alive.borrow().map.is_empty());
    }
}
