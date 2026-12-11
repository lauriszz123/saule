//! All diagnostic kinds emitted by the typechecker. Each variant carries a
//! `miette` source span so the CLI can render it with the offending snippet
//! underlined.

use miette::Diagnostic;
use thiserror::Error;

#[derive(Debug, Error, Diagnostic)]
pub enum TypeCheckError {
    #[error("cannot assign `nil` to non-nullable type `{ty}`")]
    #[diagnostic(help(
        "mark the type nullable with `?` (e.g. `{ty}?`) or initialize it with a non-nil value"
    ))]
    NilToNonNullable {
        ty: String,
        #[label("`nil` not allowed here")]
        span: miette::SourceSpan,
    },

    #[error("module variable `{name}` is never initialized")]
    #[diagnostic(help(
        "give it a value (`export {name}: {ty} = ...`) or mark the type nullable with `?` — a module variable has no constructor to assign it in"
    ))]
    UninitializedVariable {
        name: String,
        ty: String,
        #[label("declared without a value")]
        span: miette::SourceSpan,
    },

    #[error("cannot assign a nullable value of type `{from}` to non-nullable type `{to}`")]
    #[diagnostic(help(
        "guard with `if x != nil then ... end`, use `??` to provide a fallback, or force-unwrap with `!`"
    ))]
    NullableToNonNullable {
        from: String,
        to: String,
        #[label("this expression may be `nil`")]
        span: miette::SourceSpan,
    },

    #[error("this cast does nothing: the value is already `{found}`")]
    #[diagnostic(help(
        "on an `any` `as` is a checked type test, and on a typed value it converts \
         (`10f as integer`, `n as string`) — casting to the type it already has is \
         neither, so drop the cast"
    ))]
    RedundantCast {
        found: String,
        #[label("already has this type")]
        span: miette::SourceSpan,
    },

    #[error("there is no cast from `{from}` to `{to}`")]
    #[diagnostic(help(
        "`as` converts between `integer` and `float`, renders `integer` / `float` / \
         `boolean` as `string`, and parses a `string` into `integer` / `float`. \
         Anything else has no single obvious answer, so write the conversion you mean"
    ))]
    ImpossibleCast {
        from: String,
        to: String,
        #[label("this conversion is not defined")]
        span: miette::SourceSpan,
    },

    #[error("this test is always false: the value is `{from}`, which is never `{to}`")]
    #[diagnostic(help("{help}"))]
    ImpossibleTypeTest {
        from: String,
        to: String,
        help: String,
        #[label("always false")]
        span: miette::SourceSpan,
    },

    #[error("`nil` is a value, not a type — it cannot stand after `is`")]
    #[diagnostic(help(
        "compare with it instead: `v == nil` or `v != nil`. To ask whether a value is a `T`          or nothing, test against the nullable type: `v is T?`"
    ))]
    IsNil {
        #[label("compare with `== nil`")]
        span: miette::SourceSpan,
    },

    #[error("a value cannot be tested against the type parameter `{name}`")]
    #[diagnostic(help(
        "type parameters are erased: when the program runs nothing records which type          `{name}` stands for, so there is nothing to compare the value with. Test against          a type that exists at run time, or pass the answer in as an argument"
    ))]
    IsTypeParameter {
        name: String,
        #[label("`{name}` is not known when this runs")]
        span: miette::SourceSpan,
    },

    #[error("cannot assign value of type `{found}` to variable of type `{expected}`")]
    #[diagnostic(help("the value's type isn't compatible with the declared type"))]
    AssignmentTypeMismatch {
        expected: String,
        found: String,
        #[label("incompatible type")]
        span: miette::SourceSpan,
    },

    #[error("`{class}.{method}` does not match `{parent}.{method}`: {detail}")]
    #[diagnostic(help(
        "an override has to be usable everywhere the parent's version is — same parameter \
         types, same arity, and a return type the parent's callers can accept. Rename the \
         method if it isn't meant to override."
    ))]
    IncompatibleOverride {
        class: String,
        parent: String,
        method: String,
        detail: String,
        #[label("incompatible override")]
        span: miette::SourceSpan,
    },

    #[error("cannot determine the type of this expression")]
    #[diagnostic(help(
        "every checked position needs a known type — annotate the expression, or bind it to a \
         `local` with an explicit type first. If the value is genuinely dynamic, type it as `any`."
    ))]
    UndeterminedType {
        #[label("type unknown here")]
        span: miette::SourceSpan,
    },

    #[error("cannot access `{member}` on nullable type `{ty}`")]
    #[diagnostic(help(
        "use `?.` for safe access, `!` to force-unwrap, or guard with `if x != nil then ... end`"
    ))]
    NullableMemberAccess {
        ty: String,
        member: String,
        #[label("receiver may be `nil`")]
        span: miette::SourceSpan,
    },

    #[error("default value for parameter `{param}` is incompatible with declared type `{ty}`")]
    #[diagnostic(help("the default expression must produce a value of type `{ty}`"))]
    DefaultParamTypeMismatch {
        param: String,
        ty: String,
        #[label("default here")]
        span: miette::SourceSpan,
    },

    #[error("return value of type `{found}` is incompatible with declared return type `{ty}`")]
    #[diagnostic(help("this function must return a `{ty}`"))]
    WrongReturnType {
        ty: String,
        found: String,
        #[label("returned `{found}` here")]
        span: miette::SourceSpan,
    },

    #[error("cannot access private member `{member}` of class `{class}` from outside the class")]
    #[diagnostic(help("`local` fields and methods are only accessible from within `{class}`"))]
    PrivateMemberAccess {
        class: String,
        member: String,
        #[label("private")]
        span: miette::SourceSpan,
    },

    #[error(
        "table value of type `{found}` is incompatible with declared element type `{expected}`"
    )]
    #[diagnostic(help("every value stored in this table must be a `{expected}`"))]
    TableElementTypeMismatch {
        expected: String,
        found: String,
        #[label("wrong value type")]
        span: miette::SourceSpan,
    },

    #[error("a table of `{elem}` cannot hold `nil`")]
    #[diagnostic(help(
        "to store `nil`, declare the elements nullable: `{elem}?`. To take the entry out instead, use `Table.removeKey(t, key)`"
    ))]
    NilIntoTable {
        elem: String,
        #[label("this may be `nil`")]
        span: miette::SourceSpan,
    },

    /// A statement that only computes a value and drops it: a bare `bar`,
    /// `t.a` or `x + 1`. Only a call, a pipeline or a `match` does anything
    /// as a statement, as in Lua (#114).
    #[error("this statement does nothing")]
    #[diagnostic(help(
        "use the value: assign it (`local v = …`), pass it to a call, or `return` it"
    ))]
    StatementDoesNothing {
        #[label("its value is never used")]
        span: miette::SourceSpan,
    },

    /// `...xs` somewhere other than the last argument of a call with only
    /// positional arguments (#54).
    #[error("`...` can only spread a table into the last argument of a call")]
    #[diagnostic(help(
        "write it last, as in `log(\"warn\", ...parts)`, with no named argument or trailing block beside it"
    ))]
    MisplacedSpread {
        #[label("spread here")]
        span: miette::SourceSpan,
    },

    /// `f(...xs)` where `f` has no `...` parameter to take the elements.
    #[error("`{callee}` has no `...` parameter for `...` to fill")]
    #[diagnostic(help(
        "a spread fills only a `...name: T` parameter; pass the elements one by one, as in `{callee}(xs[1], xs[2])`"
    ))]
    SpreadWithoutVariadic {
        callee: String,
        #[label("spread here")]
        span: miette::SourceSpan,
    },

    /// `f(...xs)` where `xs` is not a list of what `f`'s `...` takes.
    #[error("cannot spread `{found}` into `...{param}: {elem}`")]
    #[diagnostic(help("a spread takes a `{elem}[]`: a table whose elements are each a `{elem}`"))]
    SpreadTypeMismatch {
        param: String,
        elem: String,
        found: String,
        #[label("this is a `{found}`")]
        span: miette::SourceSpan,
    },

    #[error("table key of type `{found}` is incompatible with declared key type `{expected}`")]
    #[diagnostic(help(
        "this table is declared with key type `{expected}` — pass an index of that type"
    ))]
    TableKeyTypeMismatch {
        expected: String,
        found: String,
        #[label("wrong key type")]
        span: miette::SourceSpan,
    },

    #[error("cannot initialise `table<{key}, {value}>` with an array-style literal")]
    #[diagnostic(help(
        "array-style `{{ ... }}` literals can only fill `table<T>` (integer-keyed); start from `{{}}` and assign by key instead"
    ))]
    TableArrayLiteralForMap {
        key: String,
        value: String,
        #[label("array literal not allowed for a map-typed table")]
        span: miette::SourceSpan,
    },

    #[error("cannot iterate over nullable type `{ty}`")]
    #[diagnostic(help(
        "guard with `if x != nil then ... end` (or `if not x then ... end`) before the loop, or force-unwrap with `!`"
    ))]
    NullableIteration {
        ty: String,
        #[label("iterating this may be `nil`")]
        span: miette::SourceSpan,
    },

    #[error("cannot iterate over a `{class}` — it does not implement `Iterable` or `Iterable2`")]
    #[diagnostic(help(
        "add `implements Iterable<T>` (or `Iterable2<K, V>`) to `{class}` and define `fn iter() -> fn(): T?` returning a step closure"
    ))]
    NotIterable {
        class: String,
        #[label("class is not iterable")]
        span: miette::SourceSpan,
    },

    #[error("cannot use `{op}` on a `{class}`")]
    #[diagnostic(help(
        "overload the operator: add `implements {interface}` to `{class}` and define `fn {method}(...)`"
    ))]
    OperatorNotImplemented {
        op: &'static str,
        class: String,
        interface: &'static str,
        method: &'static str,
        #[label("operator not overloaded for this class")]
        span: miette::SourceSpan,
    },

    #[error(
        "`{class}` overloads `{op}`, but `{op}` dispatches on its left operand — which is `{found}`"
    )]
    #[diagnostic(help(
        "put the `{class}` value on the left, or give the left operand's type its own `{op}` overload"
    ))]
    OperatorDispatchesOnLeft {
        op: &'static str,
        class: String,
        found: String,
        #[label("left operand cannot drive this operator")]
        span: miette::SourceSpan,
    },

    #[error("`{class}.{method}` expects `{expected}`, got `{found}`")]
    #[diagnostic(help(
        "`{op}` on a `{class}` calls `{method}`, so the other operand must be `{expected}`"
    ))]
    OperatorOperandTypeMismatch {
        op: &'static str,
        class: String,
        method: &'static str,
        expected: String,
        found: String,
        #[label("wrong operand type for this operator")]
        span: miette::SourceSpan,
    },

    #[error("`for` binding `{name}` declared as `{declared}`, but the iterator yields `{actual}`")]
    #[diagnostic(help(
        "change the binding's type to `{actual}` (or drop the annotation to let it infer)"
    ))]
    ForBindingTypeMismatch {
        name: String,
        declared: String,
        actual: String,
        #[label("incompatible binding type")]
        span: miette::SourceSpan,
    },

    #[error("argument {arg} of `{callee}` expects `{expected}`, got `{found}`")]
    #[diagnostic(help(
        "pass a value of type `{expected}` here — check the signature of `{callee}`"
    ))]
    NativeArgTypeMismatch {
        callee: String,
        arg: usize,
        expected: String,
        found: String,
        #[label("wrong argument type")]
        span: miette::SourceSpan,
    },

    #[error(
        "`{callee}` expects {} argument(s), got {found}",
        crate::error::join_or(expected)
    )]
    #[diagnostic(help("check the signature of `{callee}`"))]
    NativeArityOverload {
        callee: String,
        expected: Vec<usize>,
        found: usize,
        #[label("wrong number of arguments")]
        span: miette::SourceSpan,
    },

    #[error("`{callee}` expects {expected} argument(s), got {found}")]
    #[diagnostic(help("check the signature of `{callee}`"))]
    NativeArity {
        callee: String,
        expected: usize,
        found: usize,
        #[label("wrong number of arguments")]
        span: miette::SourceSpan,
    },

    /// A rule of `extern interface` broken — see `extern_iface.rs`.
    #[error("{message}")]
    #[diagnostic(help("{help}"))]
    ExternInterface {
        message: String,
        help: String,
        #[label("here")]
        span: miette::SourceSpan,
    },

    #[error("`{callee}` takes its arguments by position")]
    #[diagnostic(help(
        "its parameters have no names to bind `{name}:` to — pass the arguments in order"
    ))]
    NativeNamedArg {
        callee: String,
        name: String,
        #[label("named argument")]
        span: miette::SourceSpan,
    },

    #[error("`{callee}` got the parameter `{name}` twice")]
    #[diagnostic(help("give each parameter one argument, by position or by name"))]
    NativeArgGivenTwice {
        callee: String,
        name: String,
        #[label("already given")]
        span: miette::SourceSpan,
    },

    #[error("`{callee}` has no parameter named `{name}`")]
    #[diagnostic(help(
        "remove the named argument or use one of the parameter names declared on `{callee}`"
    ))]
    UnknownNamedArg {
        callee: String,
        name: String,
        #[label("unknown parameter name")]
        span: miette::SourceSpan,
    },

    #[error("`{construct}` condition must be a `boolean`, got `{found}`")]
    #[diagnostic(help(
        "compare with `==`, `!=`, `<`, `>` etc., or use `?? false` / `!= nil` to coerce a nullable to a `boolean`"
    ))]
    NonBooleanCondition {
        construct: &'static str,
        found: String,
        #[label("not a boolean")]
        span: miette::SourceSpan,
    },

    #[error("non-exhaustive `match`: {reason}")]
    #[diagnostic(help(
        "add a wildcard arm `case _ then ...` or cover the remaining cases explicitly"
    ))]
    MatchNonExhaustive {
        reason: String,
        #[label("not all cases covered")]
        span: miette::SourceSpan,
    },

    #[error("`match` arms produce incompatible types: `{expected}` vs `{found}`")]
    #[diagnostic(help("every arm of a `match` expression must evaluate to the same type"))]
    MatchArmTypeMismatch {
        expected: String,
        found: String,
        #[label("arms disagree on result type")]
        span: miette::SourceSpan,
    },

    #[error(
        "`??` fallback of type `{found}` is incompatible with left-hand side base type `{expected}`"
    )]
    #[diagnostic(help(
        "the fallback expression must produce a `{expected}` so the whole `??` expression has a consistent type"
    ))]
    CoalesceFallbackTypeMismatch {
        expected: String,
        found: String,
        #[label("incompatible fallback")]
        span: miette::SourceSpan,
    },

    #[error("comparison between unrelated types `{left}` and `{right}` is always {result}")]
    #[diagnostic(help(
        "these types can never be equal — did you mean to compare against `nil` instead?"
    ))]
    DisjointEquality {
        left: String,
        right: String,
        result: &'static str,
        #[label("types can never match")]
        span: miette::SourceSpan,
    },

    #[error("operator `{op}` cannot be applied to type `{found}` (expected {expected})")]
    #[diagnostic(help("change the operand so it has a compatible type"))]
    BinaryOperandTypeMismatch {
        op: &'static str,
        expected: &'static str,
        found: String,
        #[label("incompatible operand")]
        span: miette::SourceSpan,
    },

    #[error("operator `{op}` cannot be applied to a nullable `{found}`")]
    #[diagnostic(help(
        "check for nil first (`if x != nil then`), supply a fallback with `??`, or force-unwrap with `!`"
    ))]
    NullableOperand {
        op: &'static str,
        found: String,
        #[label("this may be `nil`")]
        span: miette::SourceSpan,
    },

    /// `"${t}"` where `t` is a table: what `..` refuses, `${…}` refuses.
    #[error("a `{found}` cannot be put in a string")]
    #[diagnostic(help(
        "`${{…}}` shows a `string`, an `integer`, a `float`, a `boolean`, or a class that implements `OpToString`; turn this into one of those first"
    ))]
    CannotInterpolate {
        found: String,
        #[label("this is a `{found}`")]
        span: miette::SourceSpan,
    },

    #[error("`${{…}}` cannot show a nullable `{found}`")]
    #[diagnostic(help(
        "check for nil first (`if x != nil then`), or give a fallback: `${{name ?? \"none\"}}`"
    ))]
    NullableInterpolation {
        found: String,
        #[label("this may be `nil`")]
        span: miette::SourceSpan,
    },

    #[error("`{spec}` is not a format")]
    #[diagnostic(help(
        "a format is `String.format`'s without the `%`: optional flags (`-`, `+`, `0`, space, `#`), a width, a `.` and a precision, then a letter: `d`, `i`, `x`, `X`, `o` or `c` for an `integer`, `f`, `e` or `g` for a number, `s` for anything; as in `${{price:.2f}}`, `${{n:05d}}`, `${{name:-10s}}`"
    ))]
    BadFormatSpec {
        spec: String,
        #[label("not a format")]
        span: miette::SourceSpan,
    },

    #[error("the format `{spec}` takes {expected}, not a `{found}`")]
    #[diagnostic(help("{help}"))]
    FormatTypeMismatch {
        spec: String,
        expected: &'static str,
        found: String,
        help: String,
        #[label("this is a `{found}`")]
        span: miette::SourceSpan,
    },

    /// `local v = t[k]` and then `v == nil`. The read is of the element
    /// type, so a key `t` does not have is an error at the read and `v` is
    /// never `nil`: the test is of something that cannot happen, written by
    /// someone who meant to ask whether the element is there.
    #[error("`{name}` is never `nil`: `{name} = t[k]` fails when the table has no such element")]
    #[diagnostic(help(
        "to ask whether the element is there, keep the `nil` by declaring the type nullable (`local {name}: T? = t[k]`), or test the read itself (`if t[k] == nil then`)"
    ))]
    NilTestOfCheckedRead {
        name: String,
        #[label("this is never `nil`")]
        span: miette::SourceSpan,
    },

    #[error("pattern of type `{found}` cannot match scrutinee of type `{expected}`")]
    #[diagnostic(help("change the pattern to match the scrutinee's type"))]
    MatchPatternTypeMismatch {
        expected: String,
        found: String,
        #[label("incompatible pattern")]
        span: miette::SourceSpan,
    },

    #[error("enum `{enum_name}` has no variant `{variant}`")]
    #[diagnostic(help("check the spelling of the variant or add it to the enum"))]
    MatchUnknownVariant {
        enum_name: String,
        variant: String,
        #[label("unknown variant")]
        span: miette::SourceSpan,
    },

    #[error("variant `{variant}` expects {expected} field(s), got {found}")]
    #[diagnostic(help("supply a sub-pattern for every payload field of the variant"))]
    MatchVariantArityMismatch {
        variant: String,
        expected: usize,
        found: usize,
        #[label("wrong number of sub-patterns")]
        span: miette::SourceSpan,
    },

    #[error("`match` scrutinee is a function value, not a result")]
    #[diagnostic(help(
        "you probably forgot to call it — write `expr()` instead of `expr` to match on the return value"
    ))]
    MatchOnFunction {
        #[label("this is a function reference, not its result")]
        span: miette::SourceSpan,
    },

    #[error("`{name}` is a constant, not a function")]
    #[diagnostic(help("drop the parentheses — write `{name}` to read its value"))]
    CallOfConstant {
        name: String,
        #[label("not callable")]
        span: miette::SourceSpan,
    },

    #[error("`throw` takes an `Error`, and this is `{ty}`")]
    #[diagnostic(help("throw `Error(\"...\")`, or an instance of a class that extends `Error`"))]
    ThrowNotAnError {
        ty: String,
        #[label("not an `Error`")]
        span: miette::SourceSpan,
    },

    #[error("`catch` takes an `Error`, and `{ty}` is not one")]
    #[diagnostic(help(
        "only an `Error` is ever thrown: catch `Error`, a class that extends it, or `any`"
    ))]
    CatchNotAnError {
        ty: String,
        #[label("nothing thrown is a `{ty}`")]
        span: miette::SourceSpan,
    },

    #[error("this `catch {ty}` can never run")]
    #[diagnostic(help(
        "an earlier `catch {earlier}` already handles it — clauses are tried in source order, so put the narrower type first"
    ))]
    UnreachableCatch {
        ty: String,
        earlier: String,
        #[label("already handled above")]
        span: miette::SourceSpan,
    },

    #[error("operator `{op}` is not promised by the bound `{bound}`")]
    #[diagnostic(help(
        "a type parameter can only be operated on through its bound — bound it by the operator's own interface (`{interface}`) if the operator is what you need"
    ))]
    OperatorNotInBound {
        op: &'static str,
        bound: String,
        interface: &'static str,
        #[label("not promised here")]
        span: miette::SourceSpan,
    },

    #[error("no member `{member}` on the unbounded type parameter `{param}`")]
    #[diagnostic(help(
        "a bare `<{param}>` says only \"some type the caller picks\", so nothing can be read off it — bound it with the interface it must satisfy (`<{param}: SomeInterface>`) and its methods become available here"
    ))]
    MemberOnUnboundedTypeParam {
        param: String,
        member: String,
        #[label("not known to exist")]
        span: miette::SourceSpan,
    },

    #[error("`{found}` does not satisfy the bound `{bound}` on `{param}`")]
    #[diagnostic(help(
        "`{param}` is declared `<{param}: {bound}>`, so the type filling it has to implement `{bound}`"
    ))]
    BoundNotSatisfied {
        param: String,
        bound: String,
        found: String,
        #[label("does not implement `{bound}`")]
        span: miette::SourceSpan,
    },

    #[error("`{name}` is not an interface or class, so it cannot bound `{param}`")]
    #[diagnostic(help(
        "a bound names an interface the type must implement, or a class it must be — `<{param}: Named>`"
    ))]
    BadTypeBound {
        param: String,
        name: String,
        #[label("not a bound")]
        span: miette::SourceSpan,
    },

    #[error("`{param}` is bounded but is not one of this declaration's type parameters")]
    #[diagnostic(help("declare it in the `<...>` list, or remove the bound"))]
    BoundOnUnknownParam {
        param: String,
        #[label("no such type parameter")]
        span: miette::SourceSpan,
    },

    #[error("`self.super` must be used to call a parent method from an instance method")]
    #[diagnostic(help(
        "inside a method that is not `static`, write `self.super.name(...)` to run the parent's \
         `name`; a field is read as `self.field`"
    ))]
    InvalidSuperReceiver {
        #[label("invalid parent method receiver")]
        span: miette::SourceSpan,
    },

    #[error("no parent instance method `{member}`")]
    #[diagnostic(help(
        "`self.super` reaches only the instance methods a parent class declares; a method this \
         class adds is called as `self.{member}(...)`, and a static one through its class"
    ))]
    UnknownSuperMethod {
        member: String,
        #[label("no ancestor declares this instance method")]
        span: miette::SourceSpan,
    },

    #[error("no member `{member}` on `{receiver}`")]
    #[diagnostic(help(
        "check the spelling, or add `{member}` as a field / method to `{receiver}`"
    ))]
    UnknownMember {
        receiver: String,
        member: String,
        #[label("unknown member")]
        span: miette::SourceSpan,
    },

    #[error("cannot assign field `{member}` on value of type `{receiver}`")]
    #[diagnostic(help(
        "only class instances and class statics support `obj.{member} = ...`; for tables use `t[\"{member}\"] = ...`"
    ))]
    InvalidFieldAssign {
        receiver: String,
        member: String,
        #[label("not a class or instance")]
        span: miette::SourceSpan,
    },

    #[error("cannot assign to constant field `{class}.{field}`")]
    #[diagnostic(help(
        "a `const` field is set by its default or by `self.{field} = ...` in `{class}`'s own `init`, and never after; if it needs to change, declare it without `const`"
    ))]
    AssignToConstField {
        class: String,
        field: String,
        /// Why this write is not the one allowed: outside `init`, inside a
        /// function written in `init`, on another object, or in a subclass.
        reason: String,
        #[label("{reason}")]
        span: miette::SourceSpan,
    },

    #[error("`{class}.{field}` redeclares the constant field `{parent}.{field}` without `const`")]
    #[diagnostic(help(
        "a redeclared field is the same field, so it stays constant: write `const {field}: ...`, or give `{class}`'s field another name"
    ))]
    ConstFieldRedeclared {
        class: String,
        parent: String,
        field: String,
        #[label("`{parent}` declares `{field}` as `const`")]
        span: miette::SourceSpan,
    },

    #[error("cannot assign to static constant `{class}.{field}`")]
    #[diagnostic(help(
        "a `static const` keeps the value it was declared with; if `{field}` needs to change, declare it without `const`"
    ))]
    AssignToStaticConst {
        class: String,
        field: String,
        #[label("`{class}.{field}` is a constant")]
        span: miette::SourceSpan,
    },

    #[error("enum `{enum_name}` has no variant `{variant}`")]
    #[diagnostic(help("check the spelling of the variant or add it to the enum"))]
    UnknownEnumVariant {
        enum_name: String,
        variant: String,
        #[label("unknown variant")]
        span: miette::SourceSpan,
    },

    #[error("class `{name}` cannot extend `{parent}` — no class with that name is in scope")]
    #[diagnostic(help("define `class {parent}` first, or import it from another module"))]
    UnknownParentClass {
        name: String,
        parent: String,
        #[label("unknown parent class")]
        span: miette::SourceSpan,
    },

    /// An operation no value of this type supports, in the runtime's words.
    /// See [`crate::receivers`].
    #[error("{message}")]
    InvalidOperation {
        message: String,
        label: &'static str,
        #[label("{label}")]
        span: miette::SourceSpan,
    },

    #[error("class `{name}` is missing method{plural}: {list}")]
    #[diagnostic(help("define them on the class, or remove the interface from `implements`"))]
    MissingInterfaceMethods {
        name: String,
        plural: &'static str,
        list: String,
        #[label("declared here")]
        span: miette::SourceSpan,
    },

    #[error("class `{name}` cannot implement `{iface}` — no interface with that name is in scope")]
    #[diagnostic(help(
        "define `interface {iface}` first, import it, or remove it from the `implements` list"
    ))]
    UnknownInterface {
        name: String,
        iface: String,
        #[label("unknown interface")]
        span: miette::SourceSpan,
    },

    #[error("`{callee}` expects {expected} type argument(s), got {found}")]
    #[diagnostic(help(
        "the `<...>` at a call site supplies one type per type parameter the function declares — write them all, or none and let them be inferred from the arguments"
    ))]
    TypeArgArity {
        callee: String,
        expected: usize,
        found: usize,
        #[label("wrong number of type arguments")]
        span: miette::SourceSpan,
    },

    #[error("`{name}` expects {expected} type argument(s), got {found}")]
    #[diagnostic(help(
        "`{name}` is declared with {expected} type parameter(s) — supply one type for each, or name it bare to leave the instantiation unspecified"
    ))]
    GenericArity {
        name: String,
        expected: usize,
        found: usize,
        #[label("wrong number of type arguments")]
        span: miette::SourceSpan,
    },

    #[error("`{name}` is not generic, but was given {found} type argument(s)")]
    #[diagnostic(help("drop the `<...>` — `{name}` declares no type parameters"))]
    NotGeneric {
        name: String,
        found: usize,
        #[label("unexpected type arguments")]
        span: miette::SourceSpan,
    },

    #[error("`{callee}` expects {expected} argument(s), got {found}")]
    #[diagnostic(help(
        "check the signature of `{callee}` — pass exactly the right number of arguments (or rely on declared defaults)"
    ))]
    FunctionArity {
        callee: String,
        expected: usize,
        found: usize,
        #[label("wrong number of arguments")]
        span: miette::SourceSpan,
    },

    #[error("enum variant `{enum_name}.{variant}` expects {expected} field(s), got {found}")]
    #[diagnostic(help("construct the variant with exactly the declared positional fields"))]
    EnumVariantArity {
        enum_name: String,
        variant: String,
        expected: usize,
        found: usize,
        #[label("wrong number of fields")]
        span: miette::SourceSpan,
    },

    #[error("cannot mix `integer` and `float` in arithmetic — type mismatch")]
    #[diagnostic(help(
        "Saule never auto-promotes numeric types; cast one operand with `as integer` or `as float` to make the kinds match"
    ))]
    NumericMix {
        #[label("incompatible numeric kinds")]
        span: miette::SourceSpan,
    },

    #[error("`nil` is not a valid type annotation — it is only a value")]
    #[diagnostic(help(
        "to allow `nil`, mark the surrounding type as nullable (e.g. `string?`); `nil` may only appear as a value or as the unit return type (`-> nil`)"
    ))]
    NilTypeAnnotation {
        #[label("`nil` cannot be used as a binding type")]
        span: miette::SourceSpan,
    },

    #[error("unknown type `{name}`")]
    #[diagnostic(help(
        "check the spelling, or import it — a type declared in another module is only in scope \
         once that module is imported (`import {name} from some.module`)"
    ))]
    UnknownType {
        name: String,
        #[label("no type by this name is in scope")]
        span: miette::SourceSpan,
    },

    #[error("`number` is not a type — Saule has `integer` and `float`")]
    #[diagnostic(help(
        "pick the one you mean: `integer` for whole numbers, `float` for decimals. The two never \
         convert implicitly, so a value that could be either has to be narrowed with `as integer` \
         / `as float`, or converted with `int(...)` / `float(...)`."
    ))]
    NumberNotAType {
        #[label("no such type")]
        span: miette::SourceSpan,
    },

    #[error("`function` is not a type — write the signature the value must have")]
    #[diagnostic(help(
        "use the `fn(...) -> T` form, e.g. `fn(string) -> nil` for a callback taking a string and returning nothing; an optional callback is `(fn(string) -> nil)?`"
    ))]
    BareFunctionType {
        #[label("a function type needs its parameter and return types")]
        span: miette::SourceSpan,
    },

    #[error("pipeline stage `{stage}` expects `{expected}` as first argument, got `{found}`")]
    #[diagnostic(help(
        "the value flowing through `when(...):{stage}(...)` must match the function's first parameter — adjust the upstream stage or call `{stage}` directly"
    ))]
    PipeStageTypeMismatch {
        stage: String,
        expected: String,
        found: String,
        #[label("piped value has the wrong type for this stage")]
        span: miette::SourceSpan,
    },

    #[error(
        "pipeline stage `{stage}` takes {expected} argument(s) (one of them is the piped value), got {found}"
    )]
    #[diagnostic(help(
        "the upstream value counts as the first argument; pass the rest in the parentheses, e.g. `:fn(a, b)`"
    ))]
    PipeStageArity {
        stage: String,
        expected: usize,
        found: usize,
        #[label("wrong number of arguments in this pipeline stage")]
        span: miette::SourceSpan,
    },

    #[error(
        "pipeline stage `{stage}` is not a known function — `when` chains only call free functions"
    )]
    #[diagnostic(help(
        "declare `fn {stage}(first: T, …) -> U` at the top level (or import it), then re-run; class methods and locally-bound lambdas are not currently pipeable"
    ))]
    UnknownPipeStage {
        stage: String,
        #[label("no top-level function with this name")]
        span: miette::SourceSpan,
    },
}

/// Render an overloaded native's accepted argument counts as `0, 1, or 2`
/// — the wording the runtime's own arity errors use.
pub(crate) fn join_or(counts: &[usize]) -> String {
    match counts {
        [] => String::new(),
        [n] => n.to_string(),
        [a, b] => format!("{a} or {b}"),
        [rest @ .., last] => {
            let head: Vec<String> = rest.iter().map(usize::to_string).collect();
            format!("{}, or {last}", head.join(", "))
        }
    }
}
