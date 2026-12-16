//! `Mock.of(Weather)`: a recording stand-in for a class, in tests (#145).
//!
//! A mock has to be a `Weather` everywhere a `Weather` goes, and a call to
//! one of its methods is compiled straight to a vtable slot when the
//! compiler knows the receiver's class. So a mock is an object of a real
//! subclass, which this pass writes into the module before it is analysed:
//!
//! ```text
//! class Weather#Mock extends Weather
//!   fn init()
//!   end
//!   fn refresh(force: any)
//!     Mock.answer(self, "Weather.refresh", {force}, true)
//!   end
//!   fn current() -> any
//!     return Mock.answer(self, "Weather.current", {}, false)
//!   end
//!   …every public instance method, inherited ones included
//! end
//! ```
//!
//! and `Mock.of(Weather)` becomes `Weather#Mock()`. For an interface the
//! class implements it in place of extending it, with every method the
//! interface asks for, those of the interfaces it extends included: a
//! service the program reaches through an `extern interface` is mocked the
//! same way as one of its own classes. The `init` does not run
//! `Weather`'s, so making a mock needs none of what a real one needs. A
//! method records its arguments and answers what the test set with
//! `Mock.stub` or `Mock.on`, or `nil` when it may (the last argument says
//! whether), and otherwise fails the test. `#` cannot be written in a name,
//! so the class cannot meet one of the program's own.

use saule_ast::{
    CallArg, ClassMember, Decl, Expr, Method, Module, Param, Spanned, Stmt, TableEntry, Type,
    TypeRef,
};

/// The class `Mock.of(X)` names, if `e` is that call.
fn mocked_class(e: &Expr) -> Option<&str> {
    let Expr::Call { callee, args, .. } = e else {
        return None;
    };
    let named_mock_of = match &callee.value {
        Expr::Member { obj, name } => {
            name == "of" && matches!(&obj.value, Expr::Ident(m) if m == "Mock")
        }
        Expr::Ident(n) => n == "Mock.of",
        _ => false,
    };
    match args.as_slice() {
        [CallArg::Positional(arg)] if named_mock_of => match &arg.value {
            Expr::Ident(class) => Some(class),
            _ => None,
        },
        _ => None,
    }
}

/// The name of the mock class written for `class`.
pub fn mock_name(class: &str) -> String {
    format!("{class}#Mock")
}

/// Whether the module names its own `Mock`, which then is not this one.
fn declares_mock(module: &Module) -> bool {
    module.stmts.iter().any(|s| match &s.value {
        Stmt::Decl(d) => match &d.value {
            Decl::Class { name, .. } | Decl::Enum { name, .. } | Decl::Interface { name, .. } => {
                name == "Mock"
            }
            Decl::Function { name, .. } => name == "Mock",
            _ => false,
        },
        Stmt::Local { name, .. } => name == "Mock",
        _ => false,
    })
}

/// Every class the module mocks, in the order first asked for.
pub fn mocked_classes(module: &Module) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    if declares_mock(module) {
        return found;
    }
    saule_ast::visit_exprs(module, &mut |e: &Spanned<Expr>| {
        if let Some(class) = mocked_class(&e.value)
            && !found.iter().any(|c| c == class)
        {
            found.push(class.to_string());
        }
    });
    found
}

/// A method a mock has: its name, its parameters, and whether `nil` is a
/// fine answer from it.
type Mocked = (String, Vec<saule_ast::Param>, bool);

/// Whether `nil` is a fine answer from a method returning `ty`.
fn nil_ok(ty: Option<&Type>) -> bool {
    match ty {
        None | Some(Type::Nullable(_)) => true,
        Some(Type::Named(n)) => n == "nil" || n == "any",
        Some(_) => false,
    }
}

/// What `Mock.of(name)` stands in for: a class, extended, or an
/// interface, implemented.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Class,
    Interface,
}

/// The methods a mock of `name` has, each once with whether `nil` is a
/// fine answer for it, and whether `name` is a class or an interface.
/// `None` when it is neither, or is generic.
fn methods_of(name: &str) -> Option<(Vec<Mocked>, Kind)> {
    if let Some(methods) = class_methods(name) {
        return Some((methods, Kind::Class));
    }
    interface_methods(name).map(|m| (m, Kind::Interface))
}

/// Every method `iface` asks for, those of the interfaces it extends
/// included, by name.
fn interface_methods(iface: &str) -> Option<Vec<Mocked>> {
    if !saule_semantic::is_interface(iface) || !saule_semantic::interface_type_params(iface).is_empty() {
        return None;
    }
    let mut names = saule_semantic::interface_required_methods(iface);
    names.sort();
    names.dedup();
    let mut out = Vec::new();
    for method in names {
        let sig = saule_semantic::lookup_interface_method(iface, &method)?;
        out.push((method, sig.params.clone(), nil_ok(sig.return_ty.as_ref())));
    }
    Some(out)
}

/// The public instance methods of `class` and its ancestors, nearest
/// first, each once, with whether `nil` is a fine answer for it. `None`
/// when the class is not known or is generic.
fn class_methods(class: &str) -> Option<Vec<Mocked>> {
    saule_semantic::with_classes(|registry| {
        let first = registry.get(class)?;
        if !first.type_params.is_empty() {
            return None;
        }
        let mut out: Vec<Mocked> = Vec::new();
        let mut at = Some(class.to_string());
        while let Some(name) = at {
            let info = registry.get(&name)?;
            let mut own: Vec<_> = info.methods.iter().collect();
            own.sort_by(|a, b| a.0.cmp(b.0));
            for (method, sig) in own {
                if sig.is_static
                    || sig.is_private
                    || method == "init"
                    || out.iter().any(|m| &m.0 == method)
                {
                    continue;
                }
                out.push((method.clone(), sig.params.clone(), nil_ok(sig.return_ty.as_ref())));
            }
            at = info.parent.clone();
        }
        Some(out)
    })
}

fn node<T>(value: T) -> Spanned<T> {
    Spanned::new(value, 0..0)
}

fn ident(name: &str) -> Spanned<Expr> {
    node(Expr::Ident(name.to_string()))
}

/// `Mock.answer(self, "Class.method", {args…}, nil_ok)`.
fn answer(class: &str, method: &str, params: &[Param], nil_ok: bool) -> Spanned<Expr> {
    let args = params
        .iter()
        .map(|p| TableEntry::Positional(ident(&p.name)))
        .collect();
    node(Expr::Call {
        callee: Box::new(node(Expr::Member {
            obj: Box::new(ident("Mock")),
            name: "answer".to_string(),
        })),
        args: vec![
            CallArg::Positional(node(Expr::Self_)),
            CallArg::Positional(node(Expr::Str(format!("{class}.{method}")))),
            CallArg::Positional(node(Expr::Table(args))),
            CallArg::Positional(node(Expr::Bool(nil_ok))),
        ],
        type_args: None,
    })
}

fn method(
    name: &str,
    params: Vec<Param>,
    returns: bool,
    body: Vec<Spanned<Stmt>>,
) -> Spanned<ClassMember> {
    node(ClassMember::Method(Method {
        is_static: false,
        is_private: false,
        name: name.to_string(),
        type_params: Vec::new(),
        type_bounds: Vec::new(),
        params,
        return_ty: returns.then(|| Type::Named("any".to_string())),
        body,
        span: 0..0,
    }))
}

/// The mock class for `class`, or `None` when it cannot have one.
fn mock_class(class: &str) -> Option<Spanned<Stmt>> {
    let mut members = vec![method("init", Vec::new(), false, Vec::new())];
    let (methods, kind) = methods_of(class)?;
    for (name, params, nil_ok) in methods {
        // Every parameter takes anything, and one with a default may be
        // left out, `nil` then: what a test passes is recorded, not checked.
        let params: Vec<Param> = params
            .into_iter()
            .map(|p| {
                let any = Type::Named("any".to_string());
                Param {
                    ty: if p.default.is_some() {
                        Type::Nullable(Box::new(any))
                    } else {
                        any
                    },
                    default: p.default.as_ref().map(|_| node(Expr::Nil)),
                    ..p
                }
            })
            .collect();
        let call = answer(class, &name, &params, nil_ok);
        members.push(method(
            &name,
            params,
            true,
            vec![node(Stmt::Return(vec![call]))],
        ));
    }
    Some(node(Stmt::Decl(node(Decl::Class {
        exported: false,
        name: mock_name(class),
        type_params: Vec::new(),
        type_bounds: Vec::new(),
        extends: (kind == Kind::Class).then(|| TypeRef::plain(class)),
        implements: if kind == Kind::Interface {
            vec![TypeRef::plain(class)]
        } else {
            Vec::new()
        },
        members,
    }))))
}

/// Write the mock classes `module` asks for and point each `Mock.of(X)` at
/// its own. Answers whether anything changed, after which the module must
/// be numbered and analysed again. A class or interface that cannot be
/// mocked — not known, or generic — is left as `Mock.of(X)`, which then
/// fails when it runs, saying why.
pub fn expand(module: &mut Module) -> bool {
    let classes: Vec<String> = mocked_classes(module)
        .into_iter()
        .filter(|c| methods_of(c).is_some())
        .collect();
    if classes.is_empty() {
        return false;
    }
    let decls: Vec<Spanned<Stmt>> = classes.iter().filter_map(|c| mock_class(c)).collect();
    saule_ast::visit_exprs_mut(module, |e: &mut Spanned<Expr>| {
        if let Some(class) = mocked_class(&e.value)
            && classes.iter().any(|c| c == class)
        {
            let span = e.span.clone();
            e.value = Expr::Call {
                callee: Box::new(Spanned::new(Expr::Ident(mock_name(class)), span)),
                args: Vec::new(),
                type_args: None,
            };
        }
    });
    // After the imports, so the classes they extend are in scope, and before
    // anything that could use them.
    let at = module
        .stmts
        .iter()
        .position(|s| !matches!(&s.value, Stmt::Decl(d) if matches!(d.value, Decl::Import { .. })))
        .unwrap_or(module.stmts.len());
    module.stmts.splice(at..at, decls);
    saule_ast::assign_ids(module);
    true
}
