#[test]
fn value_is_still_two_words() {
    // `VM_DESIGN.md` §4.1 measures `Value` at 16 bytes and argues from that
    // number that NaN-boxing is not worth it: no variant payload exceeds one
    // word, so the enum is a payload word plus a tag word.
    //
    // `Value::VmFunction` must not break that. An `Rc<dyn Trait>` is a *fat*
    // pointer — two words — which would push the whole enum to 24 bytes and
    // silently inflate every register, every table slot and every argument
    // in the language.
    assert_eq!(std::mem::size_of::<saule_runtime::Value>(), 16);
    assert_eq!(std::mem::size_of::<Option<saule_runtime::Value>>(), 16);
}

#[test]
fn a_clone_of_a_shared_value_takes_one_share_and_gives_it_back() {
    // `Value::clone` copies the bits and takes the share separately
    // (`Value::retain`). One share for one clone, of every kind that has
    // one to take: fewer and the value is freed while a copy is live, more
    // and it is never freed.
    use saule_runtime::Value;
    use saule_runtime::value::{SauleStr, TableObject};
    use std::cell::RefCell;
    use std::rc::Rc;

    let table = Rc::new(RefCell::new(TableObject::new()));
    let value = Value::Table(Rc::clone(&table));
    assert_eq!(Rc::strong_count(&table), 2);
    let copies: Vec<Value> = (0..5).map(|_| value.clone()).collect();
    assert_eq!(Rc::strong_count(&table), 7);
    assert!(
        copies.iter().all(|c| *c == value),
        "a copy is the same table"
    );
    drop(copies);
    assert_eq!(Rc::strong_count(&table), 2);
    drop(value);
    assert_eq!(Rc::strong_count(&table), 1);

    // A string, which is what a register copy most often carries.
    let text = Value::Str(SauleStr::new("shared".to_string()));
    let copy = text.clone();
    let (Value::Str(a), Value::Str(b)) = (&text, &copy) else {
        unreachable!()
    };
    assert!(SauleStr::ptr_eq(a, b), "a copy shares the allocation");
    drop(text);
    assert_eq!(copy.to_display_string(), "shared", "and keeps it alive");

    // The scalars, which own nothing.
    for v in [
        Value::Nil,
        Value::Bool(true),
        Value::Int(-7),
        Value::Float(1.5),
    ] {
        assert_eq!(v.clone(), v);
    }
}
