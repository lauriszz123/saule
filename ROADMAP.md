# Roadmap

What Saule is missing and roughly in what order it is likely to arrive. It
is a list of intentions, not of promises: nothing here has a date, and the
order changes when someone turns up wanting to work on something. Each item
links to an issue when there is one; that is where to say you want it, or
that you are doing it.

For what has already changed, see [CHANGELOG.md](./CHANGELOG.md). For what
can be relied on today, see [STABILITY.md](./STABILITY.md).

## The language

Things a program wants to write and cannot yet. Each of these was checked
against the current compiler.

| Missing | Today |
|---|---|
| **Calling a parent's method**, `self.super.describe()` ([#45](https://github.com/lauriszz123/saule/issues/45)) | Only the parent's `init` can be called. The checker accepts a method call and the compiler then refuses it |
| **String interpolation**, something like `"hp: {self.health}"` ([#46](https://github.com/lauriszz123/saule/issues/46)) | `..` and `String.format` |
| **Multi-line string literals** ([#47](https://github.com/lauriszz123/saule/issues/47)) | `\n` in a one-line literal |
| **Constants**: a `local` or field that cannot be reassigned ([#48](https://github.com/lauriszz123/saule/issues/48)) | Nothing stops the write |
| **Removing a key from a map** ([#49](https://github.com/lauriszz123/saule/issues/49)) | `t[k] = nil` clears the value and keeps the key; there is no `Table.removeKey` |
| **Storing `nil` in a table of non-nullable elements** is accepted ([#50](https://github.com/lauriszz123/saule/issues/50)) | `t[k] = nil` on a `table<string, integer>` compiles, and a `for k, v in t` then hands out the `nil` as an `integer` |
| **Default methods in interfaces, abstract classes** | An interface is signatures only |
| **Forwarding variadic arguments**, `f(...args)` ([#54](https://github.com/lauriszz123/saule/issues/54)) | The arguments arrive as a table and cannot be spread into another call |
| **A thrown value crossing a built-in function** | A `throw` inside a callback given to `Table.sort` or `Iter.map` reaches the outer `try` as a `RuntimeError`, not as the error thrown |

## The tools

| Missing | Today |
|---|---|
| **A REPL** ([#53](https://github.com/lauriszz123/saule/issues/53)) | The [playground](https://lauriszz123.github.io/saule/play/), or a scratch file |
| **Running a program from standard input**, `saule run -` ([#51](https://github.com/lauriszz123/saule/issues/51)) | A file has to exist |
| **Embedding**: hosting Saule inside a Rust or C program | Saule only runs programs of its own |
| **A package index** | A package is a Git repository, found by knowing its name |
| **A debugger** | `println`, and the stack trace of an uncaught error |

## The runtime

- **Speed.** The VM is level with PUC Lua 5.4 over the benchmark suite and
  behind it on coroutines and some of the larger programs. There is no JIT
  and none is planned before the language settles.
- **Standard library.** Networking, JSON, time and dates, and processes are
  thin or live in separate packages. Which of them belong in the core is an
  open question.

## Before 1.0

- A written compatibility promise, and tests that hold releases to it
  (the "backwards-compatibility gates" [STABILITY.md](./STABILITY.md)
  mentions).
- The gaps in the first table closed or explicitly declined.
- A language specification that is separate from the guide.

## Not planned

- **Running Lua code.** Saule is its own language; see
  [Why Saule](https://lauriszz123.github.io/saule/guides/why-saule/).
- **Metatables.** Classes, interfaces and the operator interfaces cover
  what they are used for.
- **Implicit conversions** between `integer` and `float`, or to `boolean`.

## Taking something on

Open an issue, or comment on the one that exists, before starting anything
large: [CONTRIBUTING.md](./CONTRIBUTING.md) has the rest. Issues labelled
[`good first issue`](https://github.com/lauriszz123/saule/labels/good%20first%20issue)
are small and have a known shape.
