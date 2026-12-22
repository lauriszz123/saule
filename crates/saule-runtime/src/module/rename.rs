//! The types an import brings in, under the names the importing file has
//! for them (#143).
//!
//! What a module declares names types as *that* module sees them:
//! `Graphics.getCanvas() -> Canvas` means `paint`'s `Canvas`. Types are
//! compared by name, so `from paint import Canvas as Picture` makes
//! `paint`'s `Canvas` read `Picture` in everything that import brings in,
//! and a `Canvas` another import binds stays another class.
//!
//! A type the import does not bind keeps its name, as before: it is found
//! by name among the modules the imports reach (`seed_reachable_types`).

use std::collections::{HashMap, HashSet};

use saule_ast::Type;
use saule_semantic::{ClassInfo, EnumInfo, FunctionSig, MethodSig, ModuleSeed};

/// The names one import put in a seed.
#[derive(Default)]
pub(super) struct Keys {
    classes: Vec<String>,
    interfaces: Vec<String>,
    enums: Vec<String>,
    functions: Vec<String>,
    variables: Vec<String>,
}

/// The names a seed has, to tell afterwards what an import added.
pub(super) struct Before([HashSet<String>; 5]);

impl Before {
    pub(super) fn of(seed: &ModuleSeed) -> Before {
        fn names<V>(m: &HashMap<String, V>) -> HashSet<String> {
            m.keys().cloned().collect()
        }
        Before([
            names(&seed.classes),
            names(&seed.interfaces),
            names(&seed.enums),
            names(&seed.functions),
            names(&seed.variables),
        ])
    }

    /// The names `seed` has now that it did not have then.
    pub(super) fn added(&self, seed: &ModuleSeed) -> Keys {
        fn new<V>(b: &HashSet<String>, a: &HashMap<String, V>) -> Vec<String> {
            a.keys().filter(|k| !b.contains(*k)).cloned().collect()
        }
        let [classes, interfaces, enums, functions, variables] = &self.0;
        Keys {
            classes: new(classes, &seed.classes),
            interfaces: new(interfaces, &seed.interfaces),
            enums: new(enums, &seed.enums),
            functions: new(functions, &seed.functions),
            variables: new(variables, &seed.variables),
        }
    }
}

/// Each name `names` gives another name → the names it gives it. A
/// wildcard or a namespace import binds every name as itself too, so it
/// renames nothing.
pub(super) fn bound(names: &saule_ast::ImportNames) -> HashMap<String, Vec<String>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    if let saule_ast::ImportNames::List(items) = names {
        for (orig, alias) in items {
            out.entry(orig.clone())
                .or_default()
                .push(alias.clone().unwrap_or_else(|| orig.clone()));
        }
    }
    out
}

/// One import, as [`apply`] renames what it brought in.
pub(super) struct Brought {
    /// Each name the import lists → the names it binds it to.
    pub bound: HashMap<String, Vec<String>>,
    /// What this import added to the seed.
    pub keys: Keys,
}

/// Rename what each import in `brought` added to `seed`, as the top of
/// this file says.
pub(super) fn apply(seed: &mut ModuleSeed, brought: Vec<Brought>) {
    for b in brought {
        let map = renames(&b);
        if !map.is_empty() {
            rename_keys(seed, &b.keys, &map);
        }
    }
}

/// Each name the import binds under other names only → the first of them.
fn renames(b: &Brought) -> Renames {
    let mut map = Renames::new();
    for (orig, locals) in &b.bound {
        if !locals.contains(orig)
            && let Some(local) = locals.first()
        {
            map.insert(orig.clone(), local.clone());
        }
    }
    map
}

fn rename_keys(seed: &mut ModuleSeed, keys: &Keys, map: &Renames) {
    for k in &keys.classes {
        if let Some(info) = seed.classes.get_mut(k) {
            class(info, map);
        }
    }
    for k in &keys.enums {
        if let Some(info) = seed.enums.get_mut(k) {
            enumeration(info, map);
        }
    }
    for k in &keys.interfaces {
        let params = seed
            .interface_type_params
            .get(k)
            .cloned()
            .unwrap_or_default();
        interface(
            seed.interfaces.get_mut(k),
            seed.interface_methods.get_mut(k),
            map,
            &params,
        );
    }
    for k in &keys.functions {
        if let Some(sig) = seed.functions.get_mut(k) {
            function(sig, map);
        }
    }
    for k in &keys.variables {
        if let Some(t) = seed.variables.get_mut(k) {
            ty(t, map, &[]);
        }
    }
}

/// A type's name in the module that declared it → its name here.
pub(super) type Renames = HashMap<String, String>;

fn name(n: &mut String, map: &Renames, params: &[&str]) {
    if params.contains(&n.as_str()) {
        return;
    }
    if let Some(to) = map.get(n.as_str()) {
        *n = to.clone();
    }
}

pub(super) fn ty(t: &mut Type, map: &Renames, params: &[&str]) {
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
pub(super) fn method(sig: &mut MethodSig, map: &Renames, outer: &[&str]) {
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

pub(super) fn function(sig: &mut FunctionSig, map: &Renames) {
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

pub(super) fn class(info: &mut ClassInfo, map: &Renames) {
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

pub(super) fn enumeration(info: &mut EnumInfo, map: &Renames) {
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

/// An interface's parents and its methods' types, `params` being its own
/// type parameters.
pub(super) fn interface(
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
