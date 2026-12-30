//! Which module declares each type an import brings in, and what that type
//! is called in the importing file (#143, #163).
//!
//! What a module declares names types as *that* module sees them:
//! `Maker.made() -> table<Thing>` means the `Thing` in scope in `Maker.sau`.
//! Types are compared by name, so a file with another `Thing` in scope took
//! the result for a table of its own. Each type name is therefore looked up
//! in the module that wrote it, which gives its [`Origin`], and then written
//! as the importing file knows that type:
//!
//! * the name an import binds it to: `Picture` after
//!   `from paint import Canvas as Picture`;
//! * its own name, where nothing else here has it;
//! * otherwise a name no program can write, `Thing (b/Maker)`.
//!
//! A type nothing here imports is added to the seed as well, so `o.inner.weight`
//! has a type though the file imports only `Outer`. Only types, and only
//! ones something mentions: nothing becomes callable by a name the file did
//! not import, and a seed grows by what its types use rather than by the
//! whole program.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use saule_ast::{ImportNames, Type, TypeBound};
use saule_semantic::rename::{self, Renames};
use saule_semantic::{ClassInfo, EnumInfo, FunctionSig, MethodSig, ModuleSeed};

use super::seed::{DeclaredImport, DeclaredTypes, SeedIo, declared_types, local_names};

/// Where a declaration is: a Saule module, by its canonical path, or a
/// native package.
#[derive(Clone, Debug, Eq)]
pub(super) enum Place {
    Module(PathBuf),
    Package(String),
}

impl Place {
    /// A `Path` is compared and hashed one component at a time, which was
    /// most of the cost of looking types up. These are canonical, so two
    /// spellings of one do not occur and the text will do.
    fn key(&self) -> (bool, &std::ffi::OsStr) {
        match self {
            Place::Module(abs) => (true, abs.as_os_str()),
            Place::Package(name) => (false, name.as_ref()),
        }
    }
}

impl PartialEq for Place {
    fn eq(&self, other: &Place) -> bool {
        self.key() == other.key()
    }
}

impl std::hash::Hash for Place {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.key().hash(state);
    }
}

/// A declaration, by where it is and its name there.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Origin {
    pub(super) place: Place,
    pub(super) name: String,
}

/// The kinds of thing a seed holds that mention types.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Class,
    Interface,
    Enum,
    Function,
    Variable,
    Alias,
}

impl Kind {
    const ALL: [Kind; 6] = [
        Kind::Class,
        Kind::Interface,
        Kind::Enum,
        Kind::Function,
        Kind::Variable,
        Kind::Alias,
    ];

    fn is_type(self) -> bool {
        matches!(self, Kind::Class | Kind::Interface | Kind::Enum)
    }

    fn holds(self, seed: &ModuleSeed, name: &str) -> bool {
        match self {
            Kind::Class => seed.classes.contains_key(name),
            Kind::Interface => seed.interfaces.contains_key(name),
            Kind::Enum => seed.enums.contains_key(name),
            Kind::Function => seed.functions.contains_key(name),
            Kind::Variable => seed.variables.contains_key(name),
            Kind::Alias => seed.aliases.contains_key(name),
        }
    }
}

/// Where each entry of a seed came from. Every import claims what it added,
/// so an entry nobody has claimed is the newest import's.
#[derive(Default)]
pub(super) struct Owners(HashMap<(Kind, String), Origin>);

impl Owners {
    /// `place`'s `orig` was just offered to `seed` as `local`.
    pub(super) fn claim(&mut self, seed: &ModuleSeed, local: &str, place: &Place, orig: &str) {
        for kind in Kind::ALL {
            if kind.holds(seed, local) {
                self.0
                    .entry((kind, local.to_string()))
                    .or_insert_with(|| Origin {
                        place: place.clone(),
                        name: orig.to_string(),
                    });
            }
        }
    }

    /// What a module re-exports was just merged into `seed` under `names`.
    pub(super) fn pass_on(&mut self, seed: &ModuleSeed, from: Owners, names: &ImportNames) {
        for ((kind, name), origin) in from.0 {
            for local in local_names(names, &name) {
                if kind.holds(seed, &local) {
                    self.0
                        .entry((kind, local))
                        .or_insert_with(|| origin.clone());
                }
            }
        }
    }
}

/// Write every type `seed` mentions as the importing file knows it, and add
/// the ones it mentions and does not hold. `imported` are the Saule modules
/// the file imports, and `dir` is the folder it is in.
pub(super) fn apply(
    seed: &mut ModuleSeed,
    owners: Owners,
    imported: &[PathBuf],
    dir: &Path,
    io: SeedIo<'_>,
) {
    let mut names = Names::new(&owners, imported, dir, io);
    let mut pending: Vec<Origin> = Vec::new();

    for ((kind, key), origin) in &owners.0 {
        if kind.is_type() {
            seed.foreign_names
                .insert(key.clone(), names.foreign(origin));
        }
        rename_entry(seed, *kind, key, &origin.place, &mut names, &mut pending);
    }

    let mut done: HashSet<Origin> = HashSet::new();
    while let Some(origin) = pending.pop() {
        if !done.insert(origin.clone()) {
            continue;
        }
        let local = names.local(&origin);
        let kind = match &origin.place {
            Place::Module(abs) => {
                let Some(d) = names.declared(abs) else {
                    continue;
                };
                copy_type(seed, &d.types, &origin.name, &local)
            }
            Place::Package(p) => {
                let types = names.package(p);
                copy_type(seed, &types, &origin.name, &local)
            }
        };
        let Some(kind) = kind else { continue };
        seed.foreign_names
            .insert(local.clone(), names.foreign(&origin));
        rename_entry(seed, kind, &local, &origin.place, &mut names, &mut pending);
    }
}

/// Copy the type `name` of `from` into `seed` as `local`.
fn copy_type(seed: &mut ModuleSeed, from: &ModuleSeed, name: &str, local: &str) -> Option<Kind> {
    if let Some(info) = from.classes.get(name) {
        seed.classes.insert(local.to_string(), info.clone());
        return Some(Kind::Class);
    }
    if let Some(info) = from.enums.get(name) {
        seed.enums.insert(local.to_string(), info.clone());
        return Some(Kind::Enum);
    }
    let extends = from.interfaces.get(name)?;
    seed.interfaces.insert(local.to_string(), extends.clone());
    if let Some(sigs) = from.interface_methods.get(name) {
        seed.interface_methods
            .insert(local.to_string(), sigs.clone());
    }
    if let Some(params) = from.interface_type_params.get(name) {
        seed.interface_type_params
            .insert(local.to_string(), params.clone());
    }
    Some(Kind::Interface)
}

/// Rename what one entry of `seed`, declared at `place`, mentions. The
/// types it leads to that no import binds go on `pending`.
fn rename_entry(
    seed: &mut ModuleSeed,
    kind: Kind,
    key: &str,
    place: &Place,
    names: &mut Names<'_>,
    pending: &mut Vec<Origin>,
) {
    let mut found: Vec<String> = Vec::new();
    match kind {
        Kind::Class => {
            if let Some(info) = seed.classes.get_mut(key) {
                class_mentions(info, &mut found);
                let map = names.renames(place, found, pending);
                rename::class(info, &map);
            }
        }
        Kind::Enum => {
            if let Some(info) = seed.enums.get_mut(key) {
                enum_mentions(info, &mut found);
                let map = names.renames(place, found, pending);
                rename::enumeration(info, &map);
            }
        }
        Kind::Interface => {
            let extends = seed.interfaces.get_mut(key);
            let sigs = seed.interface_methods.get_mut(key);
            found.extend(extends.iter().flat_map(|e| e.iter().cloned()));
            for sig in sigs.iter().flat_map(|s| s.values()) {
                method_mentions(sig, &mut found);
            }
            let map = names.renames(place, found, pending);
            let params = seed
                .interface_type_params
                .get(key)
                .map(Vec::as_slice)
                .unwrap_or_default();
            rename::interface(extends, sigs, &map, params);
        }
        Kind::Function => {
            if let Some(sig) = seed.functions.get_mut(key) {
                function_mentions(sig, &mut found);
                let map = names.renames(place, found, pending);
                rename::function(sig, &map);
            }
        }
        Kind::Variable => {
            if let Some(t) = seed.variables.get_mut(key) {
                type_mentions(t, &mut found);
                let map = names.renames(place, found, pending);
                rename::ty(t, &map, &[]);
            }
        }
        // What an alias stands for is written into the importing module's
        // own annotations, so the types it names have to be known there too.
        Kind::Alias => {
            if let Some(alias) = seed.aliases.get_mut(key) {
                type_mentions(&alias.ty, &mut found);
                let map = names.renames(place, found, pending);
                rename::alias(alias, &map);
            }
        }
    }
}

/// What the importing file calls each type its imports lead to.
struct Names<'a> {
    io: SeedIo<'a>,
    /// The importing file's folder, canonical.
    dir: PathBuf,
    /// Every module the imports lead to, nearest first.
    modules: Vec<(PathBuf, Arc<DeclaredTypes>)>,
    /// What each module declares, by its path: [`declared_types`] looks at
    /// the module's tree on every call, and nothing changes while one seed
    /// is built.
    declared: HashMap<OsString, Option<Arc<DeclaredTypes>>>,
    /// The native packages those modules import from.
    package_order: Vec<String>,
    /// Each type an import binds → the name it is known by here.
    bound: HashMap<Origin, String>,
    /// The type names the imports bind.
    taken: HashSet<String>,
    /// Every type of each native package asked about so far.
    packages: HashMap<String, Rc<ModuleSeed>>,
    /// Answers of [`Names::origin`], [`Names::exported`] and
    /// [`Names::nearest`].
    origins: HashMap<(Place, String), Option<Origin>>,
    exports: HashMap<(Place, String), Option<Origin>>,
    nearest: HashMap<String, Option<Origin>>,
    /// How each place is written in a foreign name.
    labels: HashMap<Place, String>,
}

impl<'a> Names<'a> {
    fn new(owners: &Owners, imported: &[PathBuf], dir: &Path, io: SeedIo<'a>) -> Names<'a> {
        let (modules, package_order) = reachable(imported, io);
        let declared = modules
            .iter()
            .map(|(abs, d)| (abs.as_os_str().to_owned(), Some(d.clone())))
            .collect();
        let mut bound: HashMap<Origin, String> = HashMap::new();
        let mut taken = HashSet::new();
        for ((kind, local), origin) in &owners.0 {
            if !kind.is_type() {
                continue;
            }
            taken.insert(local.clone());
            // Of several names, its own, then an alias, then a qualified one.
            let rank = |n: &String| (*n != origin.name, n.contains('.'), n.len(), n.clone());
            match bound.get_mut(origin) {
                Some(best) if rank(local) < rank(best) => *best = local.clone(),
                Some(_) => {}
                None => {
                    bound.insert(origin.clone(), local.clone());
                }
            }
        }
        Names {
            io,
            dir: dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf()),
            modules,
            declared,
            package_order,
            bound,
            taken,
            packages: HashMap::new(),
            origins: HashMap::new(),
            exports: HashMap::new(),
            nearest: HashMap::new(),
            labels: HashMap::new(),
        }
    }

    /// What the module at `abs` declares.
    fn declared(&mut self, abs: &Path) -> Option<Arc<DeclaredTypes>> {
        if let Some(known) = self.declared.get(abs.as_os_str()) {
            return known.clone();
        }
        let found = declared_types(abs, self.io);
        self.declared
            .insert(abs.as_os_str().to_owned(), found.clone());
        found
    }

    /// Each of the `found` names that reads differently here than at
    /// `place`. The types no import binds go on `pending`.
    fn renames(&mut self, place: &Place, found: Vec<String>, pending: &mut Vec<Origin>) -> Renames {
        let mut map = Renames::new();
        let mut seen = HashSet::new();
        for name in found {
            if !seen.insert(name.clone()) {
                continue;
            }
            let Some(origin) = self.origin(place, &name).or_else(|| self.unplaced(&name)) else {
                continue;
            };
            let local = self.local(&origin);
            if !self.bound.contains_key(&origin) {
                pending.push(origin);
            }
            if local != name {
                map.insert(name, local);
            }
        }
        map
    }

    /// The type a name means that the module using it does not bind: one a
    /// return type was inferred from, or an alias was written out to. Found
    /// by name, the nearest first.
    fn unplaced(&mut self, name: &str) -> Option<Origin> {
        if self.taken.contains(name) || saule_semantic::prelude::contains(name) {
            return None;
        }
        self.nearest(name)
    }

    /// What the importing file calls the type at `origin`.
    fn local(&mut self, origin: &Origin) -> String {
        if let Some(local) = self.bound.get(origin) {
            return local.clone();
        }
        // Of several unimported types with one name, the nearest has it.
        if !self.taken.contains(&origin.name) && self.nearest(&origin.name).as_ref() == Some(origin)
        {
            return origin.name.clone();
        }
        self.foreign(origin)
    }

    /// The name for the type at `origin` where its own is another type's.
    fn foreign(&mut self, origin: &Origin) -> String {
        let label = match self.labels.get(&origin.place) {
            Some(label) => label.clone(),
            None => {
                let label = self.label(&origin.place);
                self.labels.insert(origin.place.clone(), label.clone());
                label
            }
        };
        saule_semantic::foreign_name(&origin.name, &label)
    }

    /// A place as a message names it: a module's path in the project, or
    /// from the importing file's folder, without `.sau`.
    fn label(&self, place: &Place) -> String {
        let abs = match place {
            Place::Package(name) => return name.clone(),
            Place::Module(abs) => abs,
        };
        let mut shown = crate::project::pretty_path(abs);
        if Path::new(&shown).is_absolute()
            && let Ok(rel) = abs.strip_prefix(&self.dir)
        {
            let parts: Vec<_> = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect();
            shown = parts.join("/");
        }
        for ext in [".sau", ".saule"] {
            if let Some(stem) = shown.strip_suffix(ext) {
                return stem.to_string();
            }
        }
        shown
    }

    /// The type `name` means in the module or package at `place`.
    fn origin(&mut self, place: &Place, name: &str) -> Option<Origin> {
        let key = (place.clone(), name.to_string());
        if let Some(known) = self.origins.get(&key) {
            return known.clone();
        }
        let found = match place {
            Place::Package(_) => self.exported(place, name),
            Place::Module(abs) => self.declared(abs).and_then(|d| {
                if holds_type(&d.types, name) {
                    return Some(Origin {
                        place: place.clone(),
                        name: name.to_string(),
                    });
                }
                self.through(d.imports.iter(), name)
            }),
        };
        self.origins.insert(key, found.clone());
        found
    }

    /// The type importers of `place` get for `name`: its own, or one it
    /// passes on.
    fn exported(&mut self, place: &Place, name: &str) -> Option<Origin> {
        let key = (place.clone(), name.to_string());
        if let Some(known) = self.exports.get(&key) {
            return known.clone();
        }
        // Written first, so that modules re-exporting each other end here.
        self.exports.insert(key.clone(), None);
        let own = |yes: bool| {
            yes.then(|| Origin {
                place: place.clone(),
                name: name.to_string(),
            })
        };
        let found = match place {
            Place::Package(p) => own(holds_type(&self.package(p), name)),
            Place::Module(abs) => self.declared(abs).and_then(|d| {
                own(d.exported.contains(name) && holds_type(&d.types, name))
                    .or_else(|| self.through(d.imports.iter().filter(|i| i.exported), name))
            }),
        };
        self.exports.insert(key, found.clone());
        found
    }

    /// The type `imports` bind `name` to, the first to bind it winning.
    fn through<'d>(
        &mut self,
        imports: impl Iterator<Item = &'d DeclaredImport>,
        name: &str,
    ) -> Option<Origin> {
        for import in ImportNames::by_precedence(imports, |i| &i.names) {
            let found = match &import.names {
                ImportNames::All => self.exported(&import.to, name),
                ImportNames::Namespace(ns) => {
                    let bare = name
                        .strip_prefix(ns.as_str())
                        .and_then(|n| n.strip_prefix('.'))
                        .unwrap_or(name);
                    self.exported(&import.to, bare)
                }
                ImportNames::List(items) => items
                    .iter()
                    .find(|(orig, alias)| alias.as_ref().unwrap_or(orig) == name)
                    .and_then(|(orig, _)| self.exported(&import.to, orig)),
            };
            if found.is_some() {
                return found;
            }
        }
        None
    }

    /// The nearest type called `name` the imports lead to: among their
    /// modules, then among the native packages those import from.
    fn nearest(&mut self, name: &str) -> Option<Origin> {
        if let Some(known) = self.nearest.get(name) {
            return known.clone();
        }
        let mut place = self
            .modules
            .iter()
            .find(|(_, d)| holds_type(&d.types, name))
            .map(|(abs, _)| Place::Module(abs.clone()));
        if place.is_none() {
            place = self
                .package_order
                .clone()
                .into_iter()
                .find(|p| holds_type(&self.package(p), name))
                .map(Place::Package);
        }
        let found = place.map(|place| Origin {
            place,
            name: name.to_string(),
        });
        self.nearest.insert(name.to_string(), found.clone());
        found
    }

    /// Every type of the native package `name`.
    fn package(&mut self, name: &str) -> Rc<ModuleSeed> {
        if let Some(types) = self.packages.get(name) {
            return types.clone();
        }
        let types = Rc::new(super::seed::package_types(name));
        self.packages.insert(name.to_string(), types.clone());
        types
    }
}

fn holds_type(types: &ModuleSeed, name: &str) -> bool {
    types.classes.contains_key(name)
        || types.enums.contains_key(name)
        || types.interfaces.contains_key(name)
}

/// Every module `imported` leads to, nearest first (breadth first, imports
/// in the order written), and the native packages they import from.
fn reachable(
    imported: &[PathBuf],
    io: SeedIo<'_>,
) -> (Vec<(PathBuf, Arc<DeclaredTypes>)>, Vec<String>) {
    let mut queue: VecDeque<PathBuf> = imported.iter().cloned().collect();
    let mut seen: HashSet<PathBuf> = imported.iter().cloned().collect();
    let mut modules = Vec::new();
    let mut packages: Vec<String> = Vec::new();

    while let Some(abs) = queue.pop_front() {
        let Some(declared) = declared_types(&abs, io) else {
            continue;
        };
        for import in &declared.imports {
            match &import.to {
                Place::Module(next) => {
                    if seen.insert(next.clone()) {
                        queue.push_back(next.clone());
                    }
                }
                Place::Package(name) => {
                    if !packages.contains(name) {
                        packages.push(name.clone());
                    }
                }
            }
        }
        modules.push((abs, declared));
    }
    (modules, packages)
}

fn class_mentions(info: &ClassInfo, out: &mut Vec<String>) {
    bound_mentions(&info.type_bounds, out);
    out.extend(info.parent.iter().cloned());
    out.extend(info.implements.iter().cloned());
    for ty in info
        .parent_args
        .iter()
        .chain(info.implements_args.iter().flatten())
    {
        type_mentions(ty, out);
    }
    for ty in info.field_types.values() {
        type_mentions(ty, out);
    }
    for sig in info.methods.values() {
        method_mentions(sig, out);
    }
}

fn enum_mentions(info: &EnumInfo, out: &mut Vec<String>) {
    for variant in info.variants.values() {
        for field in &variant.fields {
            type_mentions(&field.ty, out);
        }
    }
    for sig in info.methods.values() {
        method_mentions(sig, out);
    }
}

fn method_mentions(sig: &MethodSig, out: &mut Vec<String>) {
    bound_mentions(&sig.type_bounds, out);
    for param in &sig.params {
        type_mentions(&param.ty, out);
    }
    if let Some(ty) = &sig.return_ty {
        type_mentions(ty, out);
    }
}

fn function_mentions(sig: &FunctionSig, out: &mut Vec<String>) {
    bound_mentions(&sig.type_bounds, out);
    for param in &sig.params {
        type_mentions(&param.ty, out);
    }
    if let Some(ty) = &sig.return_ty {
        type_mentions(ty, out);
    }
}

fn bound_mentions(bounds: &[TypeBound], out: &mut Vec<String>) {
    for b in bounds {
        out.push(b.bound.name.clone());
        b.bound.args.iter().for_each(|t| type_mentions(t, out));
    }
}

fn type_mentions(ty: &Type, out: &mut Vec<String>) {
    match ty {
        Type::Named(name) => out.push(name.clone()),
        Type::Nullable(inner) => type_mentions(inner, out),
        Type::Table { key, value } => {
            if let Some(key) = key {
                type_mentions(key, out);
            }
            type_mentions(value, out);
        }
        Type::Tuple(items) => items.iter().for_each(|t| type_mentions(t, out)),
        Type::Function { params, ret } => {
            params.iter().for_each(|t| type_mentions(t, out));
            type_mentions(ret, out);
        }
        Type::Generic(g) => {
            out.push(g.name.clone());
            g.args.iter().for_each(|t| type_mentions(t, out));
        }
    }
}
