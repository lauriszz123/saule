//! Writes to `const` fields.
//!
//! A plain name declared `const` is the resolver's to guard — it knows
//! every binding. A field is reached through a receiver, and only the type
//! checker knows which class that receiver is, so `self.id = v` and
//! `Config.max = v` are checked here.
//!
//! * A `static const` is never assigned: it takes its value where it is
//!   declared.
//! * An instance `const` field is assigned by its default, or by
//!   `self.field = v` directly in the `init` of the class that declares it.
//!   Not in a function or lambda written inside that `init`, which may run
//!   after the object is built; not on another object of the class; not in a
//!   subclass's `init`, which runs after the parent's has set the field.

use saule_ast::{Expr, Spanned};

use super::member_assign_class;
use crate::TypeCheckError;
use crate::state::{Scope, current_init_of};
use crate::to_source_span;

/// Refuse a field `class` declares without `const` when a parent declares
/// it `const`. A redeclared field is the same field — one slot on the
/// object — so a mutable redeclaration would let the subclass rewrite the
/// value its parent promised never changes.
pub(crate) fn check_not_unmade_const(
    class: &str,
    field: &str,
    span: std::ops::Range<usize>,
    errors: &mut Vec<TypeCheckError>,
) {
    let Some(parent) = crate::state::with_classes(|r| r.get(class).and_then(|c| c.parent.clone()))
    else {
        return;
    };
    if let Some((owner, _)) = saule_semantic::lookup_const_field(&parent, field) {
        errors.push(TypeCheckError::ConstFieldRedeclared {
            class: class.to_string(),
            parent: owner,
            field: field.to_string(),
            span: to_source_span(span),
        });
    }
}

/// Refuse `target = …` when `target` is a `const` field this write may not
/// set.
pub(crate) fn check_const_field_write(
    target: &Spanned<Expr>,
    scope: &Scope,
    errors: &mut Vec<TypeCheckError>,
) {
    let Expr::Member { obj, name } = &target.value else {
        return;
    };
    let Some(class) = member_assign_class(obj, scope) else {
        return;
    };
    let Some((owner, is_static)) = saule_semantic::lookup_const_field(&class, name) else {
        return;
    };
    let span = to_source_span(target.span.clone());
    if is_static {
        errors.push(TypeCheckError::AssignToStaticConst {
            class: owner,
            field: name.clone(),
            span,
        });
        return;
    }
    let reason = match current_init_of() {
        Some(c) if c == owner => {
            if matches!(obj.value, Expr::Self_) {
                return;
            }
            "assigned on another object, not on `self`".to_string()
        }
        Some(c) => format!("assigned in `{c}`'s `init`, not in `{owner}`'s"),
        None => "assigned outside `init`".to_string(),
    };
    errors.push(TypeCheckError::AssignToConstField {
        class: owner,
        field: name.clone(),
        reason,
        span,
    });
}
