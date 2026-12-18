//! Hybrid array + map tables.
//!
//! The static type system decides how a table is *typed* (`table<T>` array or
//! `table<K, V>` map). At runtime there is a single representation so a table
//! passed across these boundaries (e.g. through `any`) never has to be
//! converted. Positive integer keys collapse into the dense `array` part so
//! the common array iteration path stays a `Vec` walk.

use crate::fxhash::FxHashMap as HashMap;
use std::borrow::Borrow;
use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use super::{SauleStr, Value};

/// A hashable key for the map part of a table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TableKey {
    Int(i64),
    Str(SauleStr),
    Bool(bool),
}

/// A borrowed view of a [`TableKey`], so a `&str` can be looked up without
/// first being copied into an owned key. See [`TableObject::get_str`].
pub(crate) enum TableKeyRef<'a> {
    Int(i64),
    /// The text **and its hash**, so a probe that already knows the hash —
    /// which is every probe made with a [`SauleStr`] — does not recompute it.
    Str(&'a str, u32),
    Bool(bool),
}

impl TableKey {
    fn as_ref(&self) -> TableKeyRef<'_> {
        match self {
            TableKey::Int(i) => TableKeyRef::Int(*i),
            // `hash32` is cached on the string, so a stored key answers this
            // without touching a byte after the first time.
            TableKey::Str(s) => TableKeyRef::Str(s, s.hash32()),
            TableKey::Bool(b) => TableKeyRef::Bool(*b),
        }
    }
}

/// Fold a variant tag and a payload into the hash the map indexes with.
///
/// One function for both halves of the key, which is what keeps the owned
/// and borrowed forms agreeing bit for bit — the property the whole
/// `Borrow<dyn AsTableKeyRef>` arrangement rests on.
fn tag_hash(tag: u8, payload: i64) -> u64 {
    let mut h = crate::fxhash::FxHasher::default();
    h.write_u8(tag);
    h.write_i64(payload);
    h.finish()
}

impl TableKeyRef<'_> {
    fn key_hash(&self) -> u64 {
        match self {
            TableKeyRef::Int(i) => tag_hash(0, *i),
            TableKeyRef::Str(_, h) => tag_hash(1, *h as i64),
            TableKeyRef::Bool(b) => tag_hash(2, *b as i64),
        }
    }
}

impl PartialEq for TableKeyRef<'_> {
    /// Text, not hash. Two keys that collide must still compare unequal, so
    /// the cached hash is a filter for the map and never the answer.
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (TableKeyRef::Int(a), TableKeyRef::Int(b)) => a == b,
            (TableKeyRef::Str(a, _), TableKeyRef::Str(b, _)) => a == b,
            (TableKeyRef::Bool(a), TableKeyRef::Bool(b)) => a == b,
            _ => false,
        }
    }
}

impl Eq for TableKeyRef<'_> {}

// `TableKey` and `TableKeyRef` are used as the owned and borrowed halves of
// the same map key, so their hashes have to agree bit for bit. Writing the
// tag explicitly (rather than deriving) makes that a property of this code
// instead of a property of how the compiler happens to hash enum
// discriminants.
impl Hash for TableKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_u64(self.as_ref().key_hash());
    }
}

/// Bridge trait letting `HashMap<TableKey, _>` be probed with a borrowed
/// key, via the standard `Borrow<dyn Trait>` pattern.
pub(crate) trait AsTableKeyRef {
    fn key(&self) -> TableKeyRef<'_>;
}

impl AsTableKeyRef for TableKey {
    fn key(&self) -> TableKeyRef<'_> {
        self.as_ref()
    }
}

impl AsTableKeyRef for TableKeyRef<'_> {
    fn key(&self) -> TableKeyRef<'_> {
        match self {
            TableKeyRef::Int(i) => TableKeyRef::Int(*i),
            TableKeyRef::Str(s, h) => TableKeyRef::Str(s, *h),
            TableKeyRef::Bool(b) => TableKeyRef::Bool(*b),
        }
    }
}

impl Hash for dyn AsTableKeyRef + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_u64(self.key().key_hash());
    }
}

impl PartialEq for dyn AsTableKeyRef + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Eq for dyn AsTableKeyRef + '_ {}

impl<'a> Borrow<dyn AsTableKeyRef + 'a> for TableKey {
    fn borrow(&self) -> &(dyn AsTableKeyRef + 'a) {
        self
    }
}

/// A [`SauleStr`] as the map key it would be, to look it up with, without
/// taking a share of it.
///
/// A string key goes into the map as `TableKey::Str`, so the direct way to
/// ask for one is with a `&TableKey` — which a caller holding a `&SauleStr`
/// does not have, and making one means a clone: a reference count up, and
/// down again when the question is answered. The other way was the
/// borrowed [`TableKeyRef`], which costs no count and goes through
/// `dyn AsTableKeyRef`: a virtual call for the hash, and for every
/// candidate an out-of-line comparison that makes two more and then a
/// `memcmp` — even when the candidate *is* the string asked about.
/// `counts[w]` in `benchmarks/sau/wordfreq.sau` is that lookup, and it
/// took more than twice what Lua's takes.
///
/// This is the first way without its cost: the key is the string's own
/// pointer, read out and never dropped. The map then hashes and compares
/// it as it does a stored key — `TableKey`'s own `Hash`, which reads the
/// cached hash, and `SauleStr`'s own `==`, which starts with the pointer —
/// with nothing virtual and nothing out of line.
struct Probe<'a> {
    key: std::mem::ManuallyDrop<TableKey>,
    /// The borrow the pointer in `key` is good for.
    of: std::marker::PhantomData<&'a SauleStr>,
}

impl<'a> Probe<'a> {
    #[inline(always)]
    fn new(s: &'a SauleStr) -> Self {
        Probe {
            // SAFETY: a second handle to the allocation `s` refers to,
            // which the borrow of `s` keeps alive for `'a`. It is never
            // dropped (`ManuallyDrop`) and never cloned (it is only handed
            // out by reference, below), so the count is what it was.
            key: std::mem::ManuallyDrop::new(TableKey::Str(unsafe { std::ptr::read(s) })),
            of: std::marker::PhantomData,
        }
    }

    #[inline(always)]
    fn key(&self) -> &TableKey {
        &self.key
    }
}

/// **The** iteration order of a table's map part, for both engines.
///
/// `for k, v in t` yields the array part and then the map part *sorted*, so
/// that iterating a table is deterministic and the order is observable. That
/// makes this comparator a language-level guarantee rather than a detail, and
/// it once lived in two places that disagreed: one compared keys by type and
/// value, the other sorted on `display()` — so `{10, 2, 3}` iterated
/// `2, 3, 10` one way and `10, 2, 3` the other, integer keys ordering
/// lexicographically on one side and numerically on the other.
///
/// Written out rather than derived. A derived `Ord` would order the variants
/// by however they happen to be declared above, which makes reordering them a
/// silent change to what every `for … in` yields — the same reason `Hash` is
/// written out with explicit tags.
impl Ord for TableKey {
    fn cmp(&self, other: &TableKey) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        match (self, other) {
            (TableKey::Int(x), TableKey::Int(y)) => x.cmp(y),
            (TableKey::Int(_), _) => Ordering::Less,
            (_, TableKey::Int(_)) => Ordering::Greater,
            (TableKey::Str(x), TableKey::Str(y)) => x.cmp(y),
            (TableKey::Str(_), _) => Ordering::Less,
            (_, TableKey::Str(_)) => Ordering::Greater,
            (TableKey::Bool(x), TableKey::Bool(y)) => x.cmp(y),
        }
    }
}

impl PartialOrd for TableKey {
    fn partial_cmp(&self, other: &TableKey) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl TableKey {
    pub fn from_value(v: &Value) -> Option<TableKey> {
        match v {
            Value::Int(i) => Some(TableKey::Int(*i)),
            // Was `(**s).clone()` — a fresh `String` allocation and a
            // memcpy on *every map insert*. Sharing the allocation is the
            // whole point of `SauleStr`.
            Value::Str(s) => Some(TableKey::Str(s.clone())),
            Value::Bool(b) => Some(TableKey::Bool(*b)),
            _ => None,
        }
    }

    pub fn to_value(&self) -> Value {
        match self {
            TableKey::Int(i) => Value::Int(*i),
            TableKey::Str(s) => Value::Str(s.clone()),
            TableKey::Bool(b) => Value::Bool(*b),
        }
    }

    pub fn display(&self) -> String {
        match self {
            TableKey::Int(i) => crate::itoa::i64_to_string(*i),
            TableKey::Str(s) => format!("\"{s}\""),
            TableKey::Bool(b) => b.to_string(),
        }
    }
}

/// The array part of a table: a `Vec<Value>`, read and written as one
/// (it derefs to it), which also knows when a `for … in` is going over it.
///
/// ## Why it is not a plain `Vec`
///
/// A loop over a table sees the table **as it was when the loop began**
/// (LANGUAGE §11.2): what the body adds, removes or replaces does not
/// change what the loop goes on to see. The way to get that used to be to
/// copy the whole table as every loop began, which is two allocations and
/// a reference count taken and given back for every element — paid by
/// every loop, to guard against the rare one that changes what it is going
/// over. A view tree walked every frame is hundreds of such loops.
///
/// Now the copy is made **only if the array is written to while a loop is
/// going over it**, and then once:
///
/// * a loop beginning takes the array's *lease* ([`ArrayPart::lease`]): an
///   empty table shared between this array and every loop going over it
///   as it is now;
/// * the loop reads the live array, for as long as its lease is empty;
/// * every write to the array goes through `DerefMut` — there is no other
///   way to get a `&mut Vec` out of this — which first copies the array
///   into the lease, if a loop still holds it, and lets go of it. The
///   loops read the copy from then on, and a loop beginning after gets a
///   new lease.
///
/// An array nothing changes keeps its lease from one loop to the next, so
/// going over it again allocates nothing at all. The cost to everything
/// else is one `Option` test per `&mut` access; a read is the `Vec`'s own.
///
/// A lease is told from a copy by being empty: a loop over an empty array
/// never begins, so a copy has at least one element.
#[derive(Debug, Default)]
pub struct ArrayPart {
    items: Vec<Value>,
    lease: Option<Rc<RefCell<TableObject>>>,
}

impl ArrayPart {
    /// The lease of the array as it is now, for a loop about to go over
    /// it: the one it has, or a new one.
    pub fn lease(&mut self) -> Rc<RefCell<TableObject>> {
        Rc::clone(
            self.lease
                .get_or_insert_with(|| Rc::new(RefCell::new(TableObject::new()))),
        )
    }

    /// Whether `lease` is still this array's: nothing has written to it
    /// since the loop holding `lease` began, and the loop reads it as it is.
    #[inline(always)]
    pub fn leased_to(&self, lease: &Rc<RefCell<TableObject>>) -> bool {
        match &self.lease {
            Some(mine) => Rc::ptr_eq(mine, lease),
            None => false,
        }
    }

    /// The array is about to be written to: the loops going over it keep
    /// what it holds now.
    #[cold]
    #[inline(never)]
    fn written(&mut self) {
        if let Some(lease) = self.lease.take()
            && Rc::strong_count(&lease) > 1
        {
            lease.borrow_mut().array.items = self.items.clone();
        }
    }
}

impl Drop for ArrayPart {
    /// Let go of the elements without a call for each one that is a
    /// number.
    ///
    /// A `Vec<Value>` drops by calling `Value`'s drop glue once for every
    /// element, to find for a table of numbers that there was nothing to
    /// do each time. Asked first whether it owns anything, an element that
    /// does not costs a compare.
    fn drop(&mut self) {
        for value in self.items.iter_mut() {
            if !value.is_scalar() {
                // Dropped here, and what is left in its place owns nothing.
                *value = Value::Nil;
            }
        }
        // SAFETY: every element is now a scalar, which has no destructor:
        // forgetting them is all that dropping them would do. The buffer
        // is still the `Vec`'s to free.
        unsafe { self.items.set_len(0) };
    }
}

impl From<Vec<Value>> for ArrayPart {
    fn from(items: Vec<Value>) -> Self {
        Self { items, lease: None }
    }
}

impl std::ops::Deref for ArrayPart {
    type Target = Vec<Value>;

    #[inline(always)]
    fn deref(&self) -> &Vec<Value> {
        &self.items
    }
}

impl std::ops::DerefMut for ArrayPart {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Vec<Value> {
        if self.lease.is_some() {
            self.written();
        }
        &mut self.items
    }
}

impl<'a> IntoIterator for &'a ArrayPart {
    type Item = &'a Value;
    type IntoIter = std::slice::Iter<'a, Value>;

    fn into_iter(self) -> Self::IntoIter {
        self.items.iter()
    }
}

#[derive(Debug, Default)]
pub struct TableObject {
    /// 1-based logical indices stored 0-based here.
    pub array: ArrayPart,
    /// All non-array entries (non-integer keys or sparse integer keys).
    pub map: HashMap<TableKey, Value>,
}

impl TableObject {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_array(items: Vec<Value>) -> Self {
        Self {
            array: items.into(),
            map: HashMap::default(),
        }
    }

    /// Array length (Lua-style `#t`). Does not include map entries.
    pub fn array_len(&self) -> usize {
        self.array.len()
    }

    /// Where Saule index `i` lives in the array part, if it lives there.
    ///
    /// The integer-key fast path the dispatch loop takes before falling back
    /// to [`get`](Self::get) and [`set`](Self::set), which are out of line
    /// and test every kind of key. A key this answers `Some` for is exactly
    /// one those two would have resolved to the array part, so the fast path
    /// changes how a lookup is made and never what it finds. `0` and
    /// negatives wrap to an index no array reaches.
    #[inline(always)]
    pub fn array_index(&self, i: i64) -> Option<usize> {
        let slot = (i as usize).wrapping_sub(1);
        (slot < self.array.len()).then_some(slot)
    }

    /// Read by arbitrary value index. Returns `Nil` for missing keys.
    pub fn get(&self, key: &Value) -> Value {
        if let Value::Int(i) = key
            && *i >= 1
            && (*i as usize) <= self.array.len()
        {
            return self.array[(*i as usize) - 1].clone();
        }
        if let Value::Str(s) = key {
            // By the string itself: its cached hash, and its pointer
            // before its bytes. See `Probe`.
            return match self.map.get(Probe::new(s).key()) {
                Some(v) => v.clone(),
                None => Value::Nil,
            };
        }
        match TableKey::from_value(key) {
            Some(k) => self.map.get(&k).cloned().unwrap_or(Value::Nil),
            None => Value::Nil,
        }
    }

    /// Read a string key without materialising an owned [`TableKey`].
    ///
    /// `t.foo` used to cost three allocations — an `Rc<String>` for the
    /// name, a `String` clone inside `TableKey::from_value`, and the
    /// `TableKey` itself — purely to hash a `&str` we already had. The
    /// borrowed-key lookup does it with none.
    pub fn get_str(&self, key: &str) -> Value {
        self.map
            .get(&TableKeyRef::Str(key, super::hash_str(key)) as &dyn AsTableKeyRef)
            .cloned()
            .unwrap_or(Value::Nil)
    }

    /// Write by arbitrary value index. Positive integers ≤ len+1 grow the
    /// array part; everything else lands in the map.
    pub fn set(&mut self, key: &Value, value: Value) -> Result<(), String> {
        // A container coming to rest inside another container is the only
        // way a cycle can form, so it is the only thing the collector needs
        // to hear about. Everything else — every integer, every string —
        // returns from here immediately. See `crate::gc`.
        crate::gc::on_store(&value);
        if let Value::Int(i) = key
            && *i >= 1
        {
            let slot = (*i as usize) - 1;
            if slot < self.array.len() {
                self.array[slot] = value;
                return Ok(());
            }
            if slot == self.array.len() {
                self.array.push(value);
                // Pull any contiguous map entries into the array.
                //
                // Guarded on a non-empty map, and that guard is the whole
                // point: appending to an array-shaped `table<T>` is the
                // common write, and without it every append hashed
                // `TableKey::Int` and probed a map that could not contain
                // it. `interp`'s stack push, `array`'s fill loop and every
                // `Table.insert` were paying for a lookup that only a table
                // with sparse integer keys can ever answer.
                if !self.map.is_empty() {
                    let mut next = self.array.len() as i64 + 1;
                    while let Some(v) = self.map.remove(&TableKey::Int(next)) {
                        self.array.push(v);
                        next += 1;
                    }
                }
                return Ok(());
            }
        }
        let Some(k) = TableKey::from_value(key) else {
            // Title, then the advice after ` — `, which the caller turns into
            // the help line (see `RuntimeError::native`).
            return Err(format!(
                "cannot use {} as a table key — a key must be an `integer`, a `string` or a `boolean`{}",
                crate::error::a_type(key.type_name()),
                if matches!(key, Value::Nil) {
                    "; check that the key has a value before using it"
                } else {
                    ""
                }
            ));
        };
        self.grow_hint();
        self.map.insert(k, value);
        Ok(())
    }

    /// Widen the map's growth step from 2x to 3x once it is big enough for
    /// the difference to be worth paying for.
    ///
    /// `hashbrown` grows by doubling, and every growth rehashes each key
    /// already stored — for `TableKey::Str` that means walking the string's
    /// bytes again, not re-reading a cached hash. Filling a map to `n`
    /// entries therefore rehashes ~`n` keys in total (the geometric sum of
    /// the doublings), which is why `benchmarks/sau/map.sau` spent 14% of
    /// its runtime inside `reserve_rehash`.
    ///
    /// Reserving two further capacities at the growth point makes each step
    /// 3x, so that sum falls to ~`n/2` and half the rehashing disappears —
    /// worth 6-8% of `map` on both engines. What it buys with is slack:
    /// capacity settles in `[n, 3n)` rather than `[n, 2n)`.
    ///
    /// 4x was measured too and is not better: it ran `map` within 0.1% of
    /// 3x for a looser `[n, 4n)` bound, so the extra step buys nothing the
    /// allocator does not already give back. Caching each key's hash inside
    /// `TableKey` — the other way to make rehashing cheap — was worth a
    /// further 2% on top, which does not pay for reshaping a `pub` enum
    /// that also carries the `Ord` iteration-order contract below.
    ///
    /// The `>= SMALL` guard is what keeps that trade honest. Most tables in
    /// a Saule program are record-shaped — a handful of string keys — and
    /// they are numerous, so over-allocating each one would trade a
    /// benchmark win for a memory regression everywhere else. Below the
    /// threshold `hashbrown`'s own doubling stands, and rehashing a few
    /// dozen keys costs nothing worth reclaiming.
    #[inline]
    fn grow_hint(&mut self) {
        /// Chosen so a record-shaped table never reaches it.
        const SMALL: usize = 32;
        let cap = self.map.capacity();
        if cap >= SMALL && self.map.len() == cap {
            self.map.reserve(cap * 2);
        }
    }

    /// Remove a hash-map entry by key. Returns the previous value (or
    /// `nil` if absent). Array slots are left untouched — use this only
    /// for the map portion.
    pub fn remove(&mut self, key: &Value) -> Value {
        // A key in the array part: taken out, and every key after it keeps
        // its own, laid in the map, the array ending before it. Left in
        // the array, `t[1]` of `{a, b, c}` was never removed at all (a
        // bar `uikit` forgot stayed in its list of bars, and every
        // list's fade was laid out by a bar long gone).
        if let Value::Int(i) = key
            && *i >= 1
            && let Some(slot) = (*i as usize).checked_sub(1)
            && slot < self.array.len()
        {
            if slot + 1 == self.array.len() {
                return self.array.pop().unwrap_or(Value::Nil);
            }
            let after = self.array.split_off(slot + 1);
            let removed = self.array.pop().unwrap_or(Value::Nil);
            for (n, value) in after.into_iter().enumerate() {
                self.map.insert(TableKey::Int(*i + 1 + n as i64), value);
            }
            return removed;
        }
        let Some(k) = TableKey::from_value(key) else {
            return Value::Nil;
        };
        self.map.remove(&k).unwrap_or(Value::Nil)
    }
}

#[cfg(test)]
mod lease_tests {
    use super::*;

    #[test]
    fn a_key_in_the_array_is_removed_and_the_rest_keep_theirs() {
        let item = |s: &str| Value::Int(s.len() as i64);
        let mut t = TableObject::from_array(vec![item("a"), item("bb"), item("ccc")]);
        assert!(matches!(t.remove(&Value::Int(1)), Value::Int(1)));
        assert!(matches!(t.get(&Value::Int(1)), Value::Nil), "gone");
        assert!(matches!(t.get(&Value::Int(2)), Value::Int(2)), "kept its key");
        assert!(matches!(t.get(&Value::Int(3)), Value::Int(3)), "kept its key");
        // The last one, and one past the end.
        assert!(matches!(t.remove(&Value::Int(3)), Value::Int(3)));
        assert!(matches!(t.get(&Value::Int(3)), Value::Nil));
        assert!(matches!(t.remove(&Value::Int(9)), Value::Nil));
        assert!(matches!(t.get(&Value::Int(2)), Value::Int(2)));
        // From the end of the array.
        let mut u = TableObject::from_array(vec![item("a"), item("bb")]);
        assert!(matches!(u.remove(&Value::Int(2)), Value::Int(2)));
        assert_eq!(u.array_len(), 1);
        assert!(matches!(u.get(&Value::Int(1)), Value::Int(1)));
    }

    #[test]
    fn an_array_nothing_writes_to_keeps_its_lease_and_is_never_copied() {
        let mut t = TableObject::from_array(vec![Value::Int(1), Value::Int(2)]);
        let first = t.array.lease();
        assert!(t.array.leased_to(&first));
        // Read as much as wanted: still the same lease, and empty.
        assert_eq!(t.array.len(), 2);
        assert!(t.array.iter().all(|v| matches!(v, Value::Int(_))));
        let again = t.array.lease();
        assert!(Rc::ptr_eq(&first, &again));
        assert!(RefCell::borrow(&first).array.is_empty());
    }

    #[test]
    fn a_write_leaves_the_loops_holding_the_lease_what_the_array_held() {
        let mut t = TableObject::from_array(vec![Value::Int(1), Value::Int(2)]);
        let lease = t.array.lease();
        t.array.push(Value::Int(3));
        // The loop's copy is the array as it was; the array has moved on,
        // and is no longer leased to that loop.
        assert!(!t.array.leased_to(&lease));
        assert_eq!(RefCell::borrow(&lease).array.len(), 2);
        assert_eq!(t.array.len(), 3);
        // A second write copies nothing more, and a loop beginning now
        // gets a lease of its own.
        t.array.push(Value::Int(4));
        assert_eq!(RefCell::borrow(&lease).array.len(), 2);
        let later = t.array.lease();
        assert!(!Rc::ptr_eq(&lease, &later));
        assert!(RefCell::borrow(&later).array.is_empty());
    }

    #[test]
    fn a_write_with_no_loop_going_copies_nothing() {
        let mut t = TableObject::from_array(vec![Value::Int(1)]);
        // The loop is over: its lease was let go of.
        drop(t.array.lease());
        t.array.push(Value::Int(2));
        let fresh = t.array.lease();
        assert!(RefCell::borrow(&fresh).array.is_empty());
        assert_eq!(t.array.len(), 2);
    }
}

#[cfg(test)]
mod string_key_tests {
    use super::*;
    use crate::value::SauleStr;

    fn key(text: &str) -> Value {
        Value::Str(SauleStr::new(text.to_string()))
    }

    #[test]
    fn a_string_key_is_found_by_its_text_whichever_string_asks() {
        // The lookup starts with the pointer and must not end there: the
        // string asked with is rarely the one the key was stored as.
        let mut t = TableObject::new();
        let stored = key("alpha");
        t.set(&stored, Value::Int(1)).unwrap();
        t.set(&key("beta"), Value::Int(2)).unwrap();

        assert!(matches!(t.get(&stored), Value::Int(1)), "the same string");
        assert!(matches!(t.get(&key("alpha")), Value::Int(1)), "another");
        assert!(matches!(t.get(&key("beta")), Value::Int(2)));
        assert!(matches!(t.get(&key("gamma")), Value::Nil), "not a key");
        assert!(matches!(t.get(&key("alph")), Value::Nil), "a prefix");
        assert!(matches!(t.get(&key("")), Value::Nil), "the empty string");
        // And the borrowed lookup, by text alone, agrees.
        assert!(matches!(t.get_str("alpha"), Value::Int(1)));
        assert!(matches!(t.get_str("gamma"), Value::Nil));
    }

    #[test]
    fn looking_a_string_key_up_takes_no_share_of_it() {
        // `Probe` reads the string's pointer out and never drops it. Were
        // it dropped, each lookup would give back a share nobody took,
        // and the string would be freed while the caller still held it.
        let mut t = TableObject::new();
        let Value::Str(stored) = key("alpha") else {
            unreachable!()
        };
        t.set(&Value::Str(stored.clone()), Value::Int(1)).unwrap();
        let asking = Value::Str(stored.clone());
        let Value::Str(other) = key("alpha") else {
            unreachable!()
        };
        let shares = |s: &SauleStr| s.share_count();
        let (before, other_before) = (shares(&stored), shares(&other));
        for _ in 0..100 {
            assert!(matches!(t.get(&asking), Value::Int(1)));
            assert!(matches!(t.get(&Value::Str(other.clone())), Value::Int(1)));
            assert!(matches!(t.get(&key("missing")), Value::Nil));
        }
        assert_eq!(shares(&stored), before);
        assert_eq!(shares(&other), other_before);
    }
}
