//! Writing the types in a seed under other names.
//!
//! Types are compared by name, and a name means what the module that wrote
//! it says it means. What an import brings in is therefore renamed to the
//! importing file's names for those types: `saule_runtime`'s
//! `module/origins.rs` works out which, and [`ModuleSeed::yield_to`] makes
//! way for the types the file declares itself.

use std::collections::{HashMap, HashSet};

use saule_ast::Type;

use crate::{AliasInfo, ClassInfo, EnumInfo, FunctionSig, MethodSig, ModuleSeed};

/// A type's name in the module that declared it → its name here.
pub type Renames = HashMap<String, String>;

/// What a type is called in a file where its own name is another type's:
/// `Thing (b/Maker)` for the `Thing` that `b/Maker.sau` has in scope. No
/// program can write it, so it is never taken for a name in one.
pub fn foreign_name(name: &str, place: &str) -> String {
    format!("{name} ({place})")
}

/// Whether `name` is a [`foreign_name`], which an editor must not offer.
pub fn is_foreign_name(name: &str) -> bool {
    name.ends_with(')')
}

impl ModuleSeed {
    /// Give up the names in `own`, the types the file itself declares. A
    /// type in the seed that has one of them is another module's, and
    /// everything here that mentions it goes on meaning that one (#163).
    pub(crate) fn yield_to(&mut self, own: &HashSet<String>) {
        let map: Renames = own
            .iter()
            .filter_map(|n| Some((n.clone(), self.foreign_names.get(n)?.clone())))
            .collect();
        if map.is_empty() {
            return;
        }
        for info in self.classes.values_mut() {
            class(info, &map);
        }
        for info in self.enums.values_mut() {
            enumeration(info, &map);
        }
        for (key, extends) in &mut self.interfaces {
            let params = self
                .interface_type_params
                .get(key)
                .map(Vec::as_slice)
                .unwrap_or_default();
            let sigs = self.interface_methods.get_mut(key);
            interface(Some(extends), sigs, &map, params);
        }
        for sig in self.functions.values_mut() {
            function(sig, &map);
        }
        for t in self.variables.values_mut() {
            ty(t, &map, &[]);
        }
        for a in self.aliases.values_mut() {
            alias(a, &map);
        }
        rekey(&mut self.classes, &map);
        rekey(&mut self.enums, &map);
        rekey(&mut self.interfaces, &map);
        rekey(&mut self.interface_methods, &map);
        rekey(&mut self.interface_type_params, &map);
    }
}

fn rekey<V>(entries: &mut HashMap<String, V>, map: &Renames) {
    for (from, to) in map {
        if let Some(v) = entries.remove(from) {
            entries.insert(to.clone(), v);
        }
    }
}

fn name(n: &mut String, map: &Renames, params: &[&str]) {
    if params.contains(&n.as_str()) {
        return;
    }
    if let Some(to) = map.get(n.as_str()) {
        *n = to.clone();
    }
}

pub fn ty(t: &mut Type, map: &Renames, params: &[&str]) {
    match t {
        Type::Named(n) => name(n, map, params),
        Type::Nullable(inner) => ty(inner, map, params),
        Type::Table { key, value } => {
            if let Some(key) = key {
                ty(key, map, params);
            }
            ty(value, map, params);
        }
        Type::Tuple(items) => items.iter_mut().for_each(|t| ty(t, map, params)),
        Type::Function { params: args, ret } => {
            args.iter_mut().for_each(|t| ty(t, map, params));
            ty(ret, map, params);
        }
        Type::Generic(g) => {
            name(&mut g.name, map, params);
            g.args.iter_mut().for_each(|t| ty(t, map, params));
        }
    }
}

fn bounds(list: &mut [saule_ast::TypeBound], map: &Renames, params: &[&str]) {
    for b in list {
        name(&mut b.bound.name, map, params);
        b.bound.args.iter_mut().for_each(|t| ty(t, map, params));
    }
}

/// A method's types; `outer` are the type parameters of what declares it.
pub fn method(sig: &mut MethodSig, map: &Renames, outer: &[&str]) {
    let own = sig.type_params.clone();
    let params: Vec<&str> = outer
        .iter()
        .copied()
        .chain(own.iter().map(String::as_str))
        .collect();
    bounds(&mut sig.type_bounds, map, &params);
    for p in &mut sig.params {
        ty(&mut p.ty, map, &params);
    }
    if let Some(r) = &mut sig.return_ty {
        ty(r, map, &params);
    }
}

pub fn function(sig: &mut FunctionSig, map: &Renames) {
    let own = sig.type_params.clone();
    let params: Vec<&str> = own.iter().map(String::as_str).collect();
    bounds(&mut sig.type_bounds, map, &params);
    for p in &mut sig.params {
        ty(&mut p.ty, map, &params);
    }
    if let Some(r) = &mut sig.return_ty {
        ty(r, map, &params);
    }
}

pub fn class(info: &mut ClassInfo, map: &Renames) {
    let own: Vec<String> = info.type_params.clone();
    let params: Vec<&str> = own.iter().map(String::as_str).collect();
    bounds(&mut info.type_bounds, map, &params);
    if let Some(parent) = &mut info.parent {
        name(parent, map, &params);
    }
    for t in &mut info.parent_args {
        ty(t, map, &params);
    }
    for i in &mut info.implements {
        name(i, map, &params);
    }
    for t in info.implements_args.iter_mut().flatten() {
        ty(t, map, &params);
    }
    for t in info.field_types.values_mut() {
        ty(t, map, &params);
    }
    for sig in info.methods.values_mut() {
        method(sig, map, &params);
    }
}

pub fn enumeration(info: &mut EnumInfo, map: &Renames) {
    let own: Vec<String> = info.type_params.clone();
    let params: Vec<&str> = own.iter().map(String::as_str).collect();
    for variant in info.variants.values_mut() {
        for field in &mut variant.fields {
            ty(&mut field.ty, map, &params);
        }
    }
    for sig in info.methods.values_mut() {
        method(sig, map, &params);
    }
}

/// What a `type` alias stands for.
pub fn alias(info: &mut AliasInfo, map: &Renames) {
    let params: Vec<&str> = info.type_params.iter().map(String::as_str).collect();
    ty(&mut info.ty, map, &params);
}

/// An interface's parents and its methods' types, `params` being its own
/// type parameters.
pub fn interface(
    extends: Option<&mut Vec<String>>,
    sigs: Option<&mut HashMap<String, MethodSig>>,
    map: &Renames,
    params: &[String],
) {
    let params: Vec<&str> = params.iter().map(String::as_str).collect();
    for parent in extends.into_iter().flatten() {
        name(parent, map, &params);
    }
    for sig in sigs.into_iter().flat_map(|s| s.values_mut()) {
        method(sig, map, &params);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_type_parameter_of_the_same_name_is_not_renamed() {
        let map: Renames = [("T".to_string(), "Other".to_string())].into();
        let mut t = Type::Table {
            key: None,
            value: Box::new(Type::Nullable(Box::new(Type::Named("T".into())))),
        };
        ty(&mut t, &map, &["T"]);
        assert_eq!(
            t,
            Type::Table {
                key: None,
                value: Box::new(Type::Nullable(Box::new(Type::Named("T".into()))))
            }
        );
        ty(&mut t, &map, &[]);
        assert_eq!(
            t,
            Type::Table {
                key: None,
                value: Box::new(Type::Nullable(Box::new(Type::Named("Other".into()))))
            }
        );
    }
}
