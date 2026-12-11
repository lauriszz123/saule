//! Throwing: finding the handler that catches, and the type tests it applies.
//!
//! Handlers are recorded as instruction ranges on the proto rather than
//! emitted inline (§12.1), so entering a `try` costs nothing and only a
//! throw pays — it walks the frames, and in each one the handler table.

use std::rc::Rc;

use saule_runtime::{RuntimeError, Value};

use crate::chunk::{Chunk, Proto};

use super::{Closure, Vm};

impl Vm {
    /// Find a handler for `value`, unwinding frames until one matches.
    ///
    /// The happy path pays **nothing** for this: entering a `try` emits no
    /// instructions at all, and only a `throw` ever consults the table
    /// (§12.1). It also means the thrown value never enters a
    /// `RuntimeError` unless it escapes to the top, which is what makes the
    /// tree-walker's `thrown_slot` thread-local unnecessary here.
    pub(crate) fn unwind(
        &mut self,
        value: Value,
        proto: &Proto,
        here: u32,
    ) -> Result<(), RuntimeError> {
        // Taken before the first `pop`: `proto` is borrowed from the frame
        // this throw is unwinding out of (see `Frame::proto`), so it stops
        // being safe to read the moment that frame goes. Only the escaping
        // case uses it, and a throw is cold enough not to care.
        let span = proto.span_at(here);
        // Only what this throw pops, and only kept if nothing catches it.
        let mut popped: super::trace::Popped = Vec::new();
        while let Some(frame) = self.frames.last() {
            let func = Rc::clone(&frame.func);
            let (base, pc) = (frame.base, frame.pc);
            let closure = Closure::from_handle(&func).expect("frame holds a Closure");
            let hchunk = Rc::clone(&closure.chunk);
            // The saved pc points *past* the throwing instruction, so the
            // range test uses the instruction itself.
            let at = pc.saturating_sub(1);

            let found = closure
                .proto
                .handlers
                .iter()
                .find(|h| {
                    at >= h.pc_start
                        && at < h.pc_end
                        && self.value_matches(&hchunk, &value, h.catch_ty)
                })
                .map(|h| (h.target, h.err_reg));

            if let Some((target, err_reg)) = found {
                // Anything a closure captured inside the `try` must be
                // closed before its registers are reused by the handler.
                self.close_upvalues(base + err_reg as u32);
                self.ensure_stack(base as usize + err_reg as usize + 1);
                self.stack[base as usize + err_reg as usize] = value;
                let f = self.frames.last_mut().expect("checked");
                f.pc = target;
                // Whatever a re-entrant call recorded on the way here was
                // caught too.
                super::trace::clear();
                return Ok(());
            }

            popped.push((Rc::clone(&frame.proto), Rc::clone(&frame.chunk), at));
            self.close_upvalues(base);
            self.frames.pop();
        }

        super::trace::record_popped(&popped);
        // The throwing frame is the first one popped. A throw in the entry
        // module is drawn against the file the caller ran, as before; one
        // in a function another module declared carries that module's file,
        // which is what its span is an offset into. Copied, because a
        // `RuntimeError` must be `Send`; it is made once, at the very end.
        let entry = self.shared.tables().chunks.len();
        let file = popped
            .first()
            .filter(|(_, chunk, _)| chunk.module_index + 1 < entry)
            .map(|(_, chunk, _)| std::sync::Arc::new((*chunk.source).clone()));
        // The error can only carry the value's text. A run nested in a
        // built-in's call ends here, and the `catch` around that built-in
        // is offered the value itself (`catch_fault`).
        saule_runtime::error::park_thrown(value.clone());
        Err(RuntimeError::Thrown {
            value: value.to_display_string(),
            span,
            file,
        })
    }

    /// Offer a failure the program did not throw to a `catch` that takes
    /// it, as a `RuntimeError` holding its message.
    ///
    /// `None` when a handler took it: the frames above the handler's are
    /// gone and its frame is at the `catch`, ready to be run. Otherwise the
    /// error comes back untouched, with every frame where it was, so that
    /// an uncaught failure reads exactly as it did before there was
    /// anything to catch it.
    ///
    /// Only the frames of the run that failed are looked at, from
    /// `entry_depth` up: the ones below belong to whatever called into
    /// this run, and get their turn when the error reaches them.
    ///
    /// **Not every error.** A `throw` has already looked for its handler
    /// ([`unwind`](Self::unwind)), an internal error is the engine's own
    /// and nothing a program can recover from, and a failed import has no
    /// frame of the program's around it.
    ///
    /// **The frame that failed is not placed by its own pc.** The loop
    /// keeps the pc in a register and writes it to the frame only at a
    /// call, so on the way out of a failure the frame's pc is whatever the
    /// last call left. What is left is the instruction whose span the
    /// failure asked for (`Proto::last_asked`), taken when that span is
    /// where the error points; and failing that, the error's place in the
    /// source (`Proto::handler_holds`), which says yes only when it cannot
    /// be wrong. Every frame below was left at a call, and its pc is the
    /// one to go by, as for a `throw`.
    #[cold]
    #[inline(never)]
    pub(crate) fn catch_fault(
        &mut self,
        e: RuntimeError,
        entry_depth: usize,
    ) -> Option<RuntimeError> {
        if matches!(
            e,
            RuntimeError::Thrown { .. }
                | RuntimeError::Yield
                | RuntimeError::Internal { .. }
                | RuntimeError::ImportError { .. }
                | RuntimeError::ImportFailed { .. }
                | RuntimeError::InModule { .. }
                | RuntimeError::Interrupted { .. }
        ) {
            return Some(e);
        }
        // Nor anything else while a stop is pending: a native reports a
        // callback's interruption as a failure of its own, and catching that
        // would let the program carry on. What ends the run is the stop,
        // so that is what it reports — not a failure the program would have
        // caught, had it not been stopped as the failure was raised.
        if self.interrupted() {
            let span = miette::Diagnostic::labels(&e)
                .and_then(|mut labels| labels.next())
                .map_or(0..0, |label| label.offset()..label.offset() + label.len());
            return Some(Vm::interruption(span));
        }
        let floor = entry_depth.saturating_sub(1);
        // A run nested in this one that failed left its frames behind.
        let live = self
            .dead_from
            .take()
            .map_or(self.frames.len(), |d| d.min(self.frames.len()));
        if live <= floor {
            return Some(e);
        }
        let top = live - 1;
        // Where the failure is, in the file of the frame it is in.
        let offset = match &e {
            RuntimeError::Raised { origin, .. } => Some(*origin),
            _ => miette::Diagnostic::labels(&e)
                .and_then(|mut labels| labels.next())
                .filter(|label| !label.is_empty())
                .map(|label| label.offset()),
        };
        // What the handler is given: the value a `throw` in a callback threw,
        // when that is what failed the built-in that called it (#73), and
        // otherwise a `RuntimeError` with the failure's text. A program with
        // no such class (one built before there was one) has nothing to be
        // handed, and the failure ends it.
        let Some(value) =
            saule_runtime::error::parked_thrown().or_else(|| self.runtime_error(e.to_string()))
        else {
            return Some(e);
        };
        // The instruction that failed, when the error is the one it built:
        // the pc its span was asked for, if that span is where the error
        // points.
        let failed_at = {
            let frame = &self.frames[top];
            let closure = Closure::from_handle(&frame.func).expect("frame holds a Closure");
            closure.proto.last_asked().filter(|&pc| {
                let span = closure.proto.span_of(pc);
                offset.is_some_and(|o| span.start == o || span.contains(&o))
            })
        };

        let mut found = None;
        for i in (floor..=top).rev() {
            let frame = &self.frames[i];
            let closure = Closure::from_handle(&frame.func).expect("frame holds a Closure");
            let at = frame.pc.saturating_sub(1);
            let hit = closure
                .proto
                .handlers
                .iter()
                .find(|h| {
                    let covers = if i == top {
                        match failed_at {
                            Some(pc) => pc >= h.pc_start && pc < h.pc_end,
                            None => offset.is_some_and(|o| closure.proto.handler_holds(h, o)),
                        }
                    } else {
                        at >= h.pc_start && at < h.pc_end
                    };
                    covers && self.value_matches(&closure.chunk, &value, h.catch_ty)
                })
                .map(|h| (h.target, h.err_reg));
            if let Some(hit) = hit {
                found = Some((i, hit));
                break;
            }
        }
        let Some((i, (target, err_reg))) = found else {
            return Some(e);
        };

        // As `unwind` leaves them: what a closure captured in a frame that
        // is going, or inside the `try`, is closed before the registers are
        // used again.
        while self.frames.len() > i + 1 {
            let base = self.frames.last().expect("checked").base;
            self.close_upvalues(base);
            self.frames.pop();
        }
        let base = self.frames[i].base;
        self.close_upvalues(base + err_reg as u32);
        self.ensure_stack(base as usize + err_reg as usize + 1);
        self.stack[base as usize + err_reg as usize] = value;
        self.frames[i].pc = target;
        super::trace::clear();
        None
    }

    /// Whether `v` is an instance of `Error` or of a class below it.
    pub(crate) fn is_error(&self, v: &Value) -> bool {
        match v {
            Value::Instance(i) => self.is_a(&i.borrow().class, crate::compile::builtin::ERROR),
            _ => false,
        }
    }

    /// The failure of a `throw` whose value is not an `Error`.
    #[cold]
    #[inline(never)]
    pub(crate) fn not_an_error(&self, v: &Value, span: std::ops::Range<usize>) -> RuntimeError {
        let what = match v {
            Value::Instance(i) => i.borrow().class.name.clone(),
            other => other.type_name().to_string(),
        };
        RuntimeError::fault(
            format!(
                "`throw` takes an `Error`, and this is {}",
                saule_runtime::error::a_type(&what)
            ),
            "not an `Error`",
            span,
        )
        .with_help("throw `Error(\"...\")`, or an instance of a class that extends `Error`")
    }

    /// A `RuntimeError` whose `message` is `message`: an instance of the
    /// class the compiler put second in every program's class table.
    pub(crate) fn runtime_error(&self, message: String) -> Option<Value> {
        use saule_runtime::stdlib::errors;
        use saule_runtime::value::{InstanceObject, SauleStr};

        let class = self
            .shared
            .tables()
            .classes
            .get(crate::compile::builtin::RUNTIME_ERROR as usize)
            .filter(|c| c.name == errors::RUNTIME_ERROR)?;
        // A native that described its failure as an instance of a class of
        // its own (`NetError`) gets one, saying what a `RuntimeError` would.
        if let Some(typed) = saule_runtime::call::take_typed_failure(&message) {
            let mut inst = InstanceObject::new(typed_class(class, &typed));
            if !inst.set_field(errors::MESSAGE, Value::Str(SauleStr::new(message))) {
                return None;
            }
            for (name, value) in typed.fields {
                inst.set_field(name, value);
            }
            return Some(Value::Instance(Rc::new(std::cell::RefCell::new(inst))));
        }
        let mut inst = InstanceObject::new(Rc::clone(class));
        if !inst.set_field(errors::MESSAGE, Value::Str(SauleStr::new(message))) {
            return None;
        }
        Some(Value::Instance(Rc::new(std::cell::RefCell::new(inst))))
    }

    pub(crate) fn type_matches(&self, chunk: &Chunk, reg: usize, ty: u32) -> bool {
        let v = &self.stack[reg];
        self.value_matches(chunk, v, ty)
    }

    /// Does `v` satisfy the type descriptor `ty`?
    ///
    /// `type_descs` are per chunk, so the descriptor is read from the module
    /// whose code posed the question — the `catch` clause's own, not
    /// whichever module happens to be running.
    fn value_matches(&self, chunk: &Chunk, v: &Value, ty: u32) -> bool {
        use crate::chunk::TypeDesc;
        let Some(desc) = chunk.type_descs.get(ty as usize) else {
            return true;
        };
        match desc {
            TypeDesc::Any => true,
            TypeDesc::Nil => matches!(v, Value::Nil),
            TypeDesc::Bool => matches!(v, Value::Bool(_)),
            TypeDesc::Int => matches!(v, Value::Int(_)),
            TypeDesc::Float => matches!(v, Value::Float(_)),
            TypeDesc::Str => matches!(v, Value::Str(_)),
            TypeDesc::Table => matches!(v, Value::Table(_)),
            TypeDesc::Function => matches!(
                v,
                Value::Native(_) | Value::NativeClosure(_) | Value::VmFunction(_)
            ),
            TypeDesc::Class(idx) => match v {
                Value::Instance(i) => self.is_a(&i.borrow().class, *idx),
                _ => false,
            },
            TypeDesc::Enum(idx) => match v {
                Value::EnumVariant(ev) => chunk
                    .enums
                    .get(*idx as usize)
                    .is_some_and(|e| e.name.as_ref() == ev.enum_name.as_str()),
                _ => false,
            },
            TypeDesc::Nullable(inner) => {
                matches!(v, Value::Nil) || self.value_matches(chunk, v, *inner)
            }
            // A name with no class index here: an interface, or a class
            // from a module this one did not import. Answered by name, up
            // the instance's chain — its own class, each one above it, and
            // the interfaces any of them implements — which is the test
            // `v is T` and `v as T` make.
            TypeDesc::Named(n) => match v {
                Value::Instance(i) => {
                    let mut class = Some(Rc::clone(&i.borrow().class));
                    while let Some(c) = class {
                        if c.name == n.as_ref() || c.interfaces.iter().any(|i| i == n.as_ref()) {
                            return true;
                        }
                        class = c.parent.clone();
                    }
                    false
                }
                Value::EnumVariant(ev) => ev.enum_name == n.as_ref(),
                _ => false,
            },
        }
    }

    /// Whether `class` is `want` or descends from it.
    pub(crate) fn is_a(&self, class: &Rc<saule_runtime::value::ClassObject>, want: u32) -> bool {
        let Some(target) = self.shared.tables().classes.get(want as usize) else {
            return false;
        };
        let mut cur = Some(Rc::clone(class));
        while let Some(c) = cur {
            if Rc::ptr_eq(&c, target) {
                return true;
            }
            cur = c.parent.clone();
        }
        false
    }
}

thread_local! {
    /// The classes [`typed_class`] made, by name. Each is below one
    /// program's `RuntimeError`, and made again for another's.
    static TYPED_CLASSES: std::cell::RefCell<
        std::collections::HashMap<&'static str, Rc<saule_runtime::value::ClassObject>>,
    > = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// The class a native's described failure arrives as: `typed.class`, below
/// `runtime_error` — the program's own `RuntimeError` — with the fields
/// `typed` names after the ones it inherits.
///
/// Not in the program's class table: no module declares it. A `catch e:
/// NetError` finds it by name up the instance's chain, and `catch e:
/// RuntimeError` or `e: Error` by the parent, which is the program's own.
fn typed_class(
    runtime_error: &Rc<saule_runtime::value::ClassObject>,
    typed: &saule_runtime::call::TypedFailure,
) -> Rc<saule_runtime::value::ClassObject> {
    use saule_runtime::value::{ClassObject, FieldDef, FieldLayout};

    TYPED_CLASSES.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(class) = cache.get(typed.class)
            && class
                .parent
                .as_ref()
                .is_some_and(|p| Rc::ptr_eq(p, runtime_error))
        {
            return Rc::clone(class);
        }
        let own: Vec<FieldDef> = typed
            .fields
            .iter()
            .map(|(name, _)| FieldDef {
                name: (*name).to_string(),
            })
            .collect();
        let class = Rc::new(ClassObject {
            name: typed.class.to_string(),
            parent: Some(Rc::clone(runtime_error)),
            interfaces: Vec::new(),
            layout: Rc::new(FieldLayout::build(Some(&runtime_error.layout), &own)),
            methods: runtime_error.methods.clone(),
            static_fields: Default::default(),
            slot_statics: None,
            static_methods: Default::default(),
        });
        cache.insert(typed.class, Rc::clone(&class));
        class
    })
}
