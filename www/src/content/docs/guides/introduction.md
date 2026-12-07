---
title: Introduction
description: Saule is a statically typed, class-oriented scripting language with Lua's runtime model and a type system that catches mistakes before anything runs.
sidebar:
  order: 1
---

Saule is a statically typed, class-oriented scripting language. It borrows Lua's
simplicity and runtime model — tables, closures,
[coroutines](/saule/language/coroutines/), multiple return values — and puts a
real type system in front of them.

The goal is a language that stays small enough to hold in one's head while
refusing to let a `nil` reach production.

It is for writing **whole programs**: tools, apps and games that run on their
own, with the compiler, formatter, test runner and package installer in one
install. It is not a type layer over Lua and does not run Lua code;
[Why Saule](/saule/guides/why-saule/) says who it is for and how it differs
from Luau and Teal.

## What it looks like

```saule
export class Player
    local name: string
    local health: integer

    static maxHealth: integer = 100

    fn init(name: string, health: integer)
        self.name = name
        self.health = health
    end

    fn damage(amount: integer)
        self.health = self.health - amount

        if self.health <= 0 then
            self.health = 0
            println(self.name .. " has fallen")
        end
    end
end
```

## Why it exists

**Lua's ergonomics, without the runtime surprises.** Lua's single `number` type
is split into [`integer` and `float`](/saule/language/types/#integer-vs-float),
and mixing them is a compile error rather than a silent coercion. Tables are
[generically typed](/saule/language/tables/), so `string[]` cannot quietly
acquire an integer.

**`nil` is opt-in.** A variable cannot hold `nil` unless its type says so with
`?`. The compiler then requires dealing with it — through
[safe access](/saule/language/null-safety/#safe-access), a
[coalescing default](/saule/language/null-safety/#null-coalescing), or an
explicit [force unwrap](/saule/language/null-safety/#force-unwrap) that had to
be typed out on purpose.

**Classes, not table metaprogramming.** Inheritance, interfaces, access
modifiers and static members are language constructs with real declarations
instead of metatable conventions rediscovered in every codebase.

**Exhaustive pattern matching.** [`match`](/saule/language/pattern-matching/)
takes a value apart and binds what it finds — enum variants and their payloads,
`nil`, literals, tuples — and it will not compile if a case is left
unhandled.

## Where to go next

- **[Why Saule](/saule/guides/why-saule/)** — who it is for, and why not Luau or Teal.
- **[Installation](/saule/guides/installation/)** — one command, on macOS, Linux or Windows.
- **[A First Program](/saule/guides/first-program/)** — hello world, then a real project.
- **[A Tour of Saule](/saule/guides/tour/)** — the whole language in twenty minutes.
- **[Saule for Lua Programmers](/saule/guides/from-lua/)** — what carries over and what does not.
- **[Playground](/saule/play/)** — run Saule in the browser, nothing to install.
- **[Language Guide](/saule/language/types/)** — the complete reference, starting with the type system.
- **[Standard Library](/saule/stdlib/prelude-always-in-scope/)** — `String`, `Math`, `Table`, `Io`, `Os`.
