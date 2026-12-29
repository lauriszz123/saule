//! Top-level declaration shapes: `fn`, `class`, `interface`, `enum`, `type`, `import`,
//! plus the class-member and enum-variant nodes those use.

use crate::{Expr, Param, Spanned, Stmt, Type};

#[derive(Debug, Clone, PartialEq)]
pub enum Decl {
    Function {
        exported: bool,
        /// `true` when declared with the `local` qualifier inside a block
        /// (`local fn name(...) ... end`). Only meaningful for the
        /// pretty-printer; semantically `local fn` is identical to a
        /// non-exported `fn`.
        is_local: bool,
        name: String,
        /// Generic type parameters declared with `<T, U>` after the name.
        ///
        /// Erased at runtime. Inside the body the typechecker treats each
        /// name as *rigid*: it stands for whatever the caller picked, so
        /// it matches only itself. Widening into `any` is free; narrowing
        /// to a concrete type needs the checked `as`.
        type_params: Vec<String>,
        /// Constraints on those parameters — see [`TypeBound`]. Empty when
        /// every parameter was written bare.
        type_bounds: Vec<TypeBound>,
        params: Vec<Param>,
        return_ty: Option<Type>,
        body: Vec<Spanned<Stmt>>,
    },
    Class {
        exported: bool,
        name: String,
        /// Generic type parameters declared with `<T, U>` after the name.
        ///
        /// Erased at runtime, like a function's. Inside the body each name is
        /// a rigid type standing for whatever the *user of the class* picked.
        type_params: Vec<String>,
        /// Constraints on those parameters — see [`TypeBound`].
        type_bounds: Vec<TypeBound>,
        extends: Option<TypeRef>,
        implements: Vec<TypeRef>,
        members: Vec<Spanned<ClassMember>>,
    },
    Interface {
        exported: bool,
        /// `extern interface`: implemented in another process. Calling one
        /// of its methods is a call over IPC; values of it are proxies.
        is_extern: bool,
        name: String,
        /// Generic type parameters declared with `<T, U>` after the name.
        type_params: Vec<String>,
        /// Constraints on those parameters — see [`TypeBound`].
        type_bounds: Vec<TypeBound>,
        extends: Vec<TypeRef>,
        methods: Vec<MethodSig>,
    },
    Enum {
        exported: bool,
        name: String,
        /// Generic type parameters declared with `<T, U>` after the name.
        ///
        /// A variant's payload may be typed by one (`Ok(value: T)`), which is
        /// what makes `enum Result<T>` worth having: the arm that matches
        /// `Ok` binds a real `T`, substituted for whatever the value's own
        /// type argument turned out to be.
        type_params: Vec<String>,
        /// Constraints on those parameters — see [`TypeBound`].
        type_bounds: Vec<TypeBound>,
        variants: Vec<Spanned<EnumVariant>>,
        methods: Vec<Method>,
    },
    /// `export name: T = expr` — a module-level variable published to
    /// importers, the module-scope counterpart of a class's public field.
    ///
    /// Only the exported spelling reaches this node: an unexported
    /// module-level binding is written `local name = expr` and stays a
    /// [`Stmt::Local`].
    Variable {
        exported: bool,
        name: String,
        /// Byte range of the declared name, for tooling (hover,
        /// go-to-definition) that wants the identifier rather than the
        /// whole statement.
        name_span: std::ops::Range<usize>,
        ty: Option<Type>,
        /// Byte range of the type ascription, when one was written.
        ty_span: Option<std::ops::Range<usize>>,
        value: Option<Spanned<Expr>>,
        /// `export const name: T = expr` — never assigned again, here or by
        /// an importer. See [`crate::Stmt::Local`]'s `is_const`.
        is_const: bool,
    },
    /// `type Name = T`, or `type Name<A, B> = T` — another name for a type.
    ///
    /// Transparent: `Name` and `T` are the same type everywhere, in both
    /// directions. Nothing new is declared and nothing exists at run time;
    /// the checker reads `Name` as `T` (see `saule_semantic`'s alias
    /// registry), so a long function or table type is written once.
    ///
    /// The uses stay as written in the tree — a `Type::Named` or a
    /// `Type::Generic` naming the alias — because the tree is also what the
    /// formatter prints and what an editor shows.
    TypeAlias {
        exported: bool,
        name: String,
        /// Byte range of the declared name, for tooling.
        name_span: std::ops::Range<usize>,
        /// Type parameters declared with `<A, B>` after the name, each
        /// standing for the argument written at a use: `Callback<string>`.
        type_params: Vec<String>,
        ty: Type,
        /// Byte range of the type on the right of the `=`.
        ty_span: std::ops::Range<usize>,
    },
    Import {
        names: ImportNames,
        /// The module path with `.` / `/` separators, e.g. `some.folder.module`
        /// or `entities/Player`. Stored without surrounding quotes either way.
        path: String,
        /// How the path was spelled: `true` for `"some/path"`, `false` for
        /// the unquoted `some.folder.module`. Purely cosmetic — it only
        /// exists so the formatter can preserve the author's style.
        quoted: bool,
        /// `export from path import …`: what this binds is also part of what
        /// this module exports.
        exported: bool,
    },
}

/// A reference to a named type in a declaration header — the `Animal` in
/// `class Dog extends Animal`, the `Repository<Player>` in
/// `implements Repository<Player>`.
///
/// A bare name carries an empty `args`, so the common non-generic case reads
/// the same as the `String` it replaced. Kept as its own struct rather than a
/// [`Type`] because these positions accept only a named type: `extends fn()`
/// or `implements table<integer>` are not things to represent.
/// A constraint written on a type parameter: the `Named` in `<T: Named>`.
///
/// Carried beside `type_params` rather than folded into it, because the
/// parameter *names* are read all over the compiler and tooling while the
/// bounds matter in three places — checking the body, checking the call
/// site, and printing the declaration back.
#[derive(Debug, Clone, PartialEq)]
pub struct TypeBound {
    /// The parameter being constrained.
    pub param: String,
    /// The interface or class it must satisfy, with its own type arguments:
    /// `<T: OpAdd<T, T>>`.
    pub bound: TypeRef,
    /// Byte range of the bound, for diagnostics that point at it.
    pub span: std::ops::Range<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TypeRef {
    pub name: String,
    pub args: Vec<Type>,
}

impl TypeRef {
    /// A reference with no type arguments.
    pub fn plain(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            args: Vec::new(),
        }
    }

    /// The [`Type`] this reference denotes: `Named` when bare, `Generic`
    /// when it carries arguments.
    pub fn to_type(&self) -> Type {
        if self.args.is_empty() {
            Type::Named(self.name.clone())
        } else {
            Type::generic(self.name.clone(), self.args.clone())
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ImportNames {
    /// `from "path" import *`
    All,
    /// `from "path" import A, B as C, D`
    List(Vec<(String, Option<String>)>),
    /// `import "path"` or `import path as name`: every export, both bare,
    /// as `from path import *` binds it, and as `name.Export`. The parser
    /// reads `name.Export` as one identifier, so past it the binding is an
    /// ordinary name that happens to hold a dot.
    Namespace(String),
}

impl ImportNames {
    /// Whether this import names what it binds (`from m import A, B as C`).
    /// A name bound that way is the one the module means: it wins over the
    /// same name reaching it through a wildcard or a namespace, whichever
    /// import is written first, as a project's own `Node` must win over a
    /// package's that `import shine` brings in with everything else.
    pub fn by_name(&self) -> bool {
        matches!(self, ImportNames::List(_))
    }

    /// `items` in the order their names are bound: the imports that name
    /// what they bind first, then wildcards and namespaces, each group in
    /// the order written. Where two bind one name the first keeps it, so
    /// this is what makes a named import win (see [`Self::by_name`]).
    pub fn by_precedence<T>(
        items: impl IntoIterator<Item = T>,
        names: impl Fn(&T) -> &ImportNames,
    ) -> Vec<T> {
        let (mut named, rest): (Vec<T>, Vec<T>) =
            items.into_iter().partition(|item| names(item).by_name());
        named.extend(rest);
        named
    }

    /// `(exported, local)` for each name this import binds. A wildcard binds
    /// every one of `exports`, and a namespace binds each twice, bare and
    /// qualified; a list binds what it names, whether or not the module has
    /// it, which is the caller's to report.
    pub fn bind<'a>(&self, exports: impl IntoIterator<Item = &'a str>) -> Vec<(String, String)> {
        match self {
            ImportNames::All => exports
                .into_iter()
                .map(|e| (e.to_string(), e.to_string()))
                .collect(),
            ImportNames::Namespace(ns) => exports
                .into_iter()
                .flat_map(|e| {
                    [
                        (e.to_string(), format!("{ns}.{e}")),
                        (e.to_string(), e.to_string()),
                    ]
                })
                .collect(),
            ImportNames::List(items) => items
                .iter()
                .map(|(orig, alias)| (orig.clone(), alias.clone().unwrap_or_else(|| orig.clone())))
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ClassMember {
    Field {
        is_static: bool,
        is_private: bool,
        /// `const name: T`: set by its default or in the class's own
        /// `init`, and never assigned anywhere else. A `static const` takes
        /// its value where it is declared.
        is_const: bool,
        name: String,
        ty: Type,
        default: Option<Spanned<Expr>>,
    },
    Method(Method),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Method {
    pub is_static: bool,
    pub is_private: bool,
    pub name: String,
    /// Generic type parameters declared with `<T, U>` after the method name.
    pub type_params: Vec<String>,
    /// Constraints on those parameters — see [`TypeBound`].
    pub type_bounds: Vec<TypeBound>,
    pub params: Vec<Param>,
    pub return_ty: Option<Type>,
    pub body: Vec<Spanned<Stmt>>,
    pub span: std::ops::Range<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MethodSig {
    pub name: String,
    /// `async fn` in an `extern interface`: the caller does not wait for it.
    pub is_async: bool,
    /// Generic type parameters declared with `<T, U>` after the method name.
    /// A method's own parameters, distinct from the interface's — in
    /// `interface Seq<T> … fn mapTo<U>(f: fn(T) -> U) -> Seq<U>`, `T` belongs
    /// to the interface and `U` to this one method.
    pub type_params: Vec<String>,
    /// Constraints on those parameters — see [`TypeBound`].
    pub type_bounds: Vec<TypeBound>,
    pub params: Vec<Param>,
    pub return_ty: Option<Type>,
    pub span: std::ops::Range<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EnumVariant {
    /// `North`
    Bare(String),
    /// `Alive = "alive"` — single payload value set at decl time, exposed
    /// via `.value`. Treated as a singleton: every reference to the variant
    /// returns the same value.
    Valued(String, Spanned<Expr>),
    /// `Click(x: integer, y: integer)` — tuple-style payload variant. The
    /// fields' types are recorded for the typechecker; at runtime each call
    /// `Click(10, 20)` constructs a fresh variant instance whose payload is
    /// an array-style table of the positional arguments.
    Tuple { name: String, fields: Vec<Param> },
}
