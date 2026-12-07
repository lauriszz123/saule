---
title: Why Saule
description: Who Saule is for, what it is not, and how it differs from Luau and Teal.
sidebar:
  order: 2
---

**Saule is for writing whole programs in a language that reads like Lua and
is checked before it runs.**

That sentence has three parts, and each one is a choice.

- **Whole programs.** Tools, apps, games, servers: something you start from
  a terminal and that is yours from `main` down. Saule is a language and a
  runtime of its own, with a compiler, a formatter, a test runner, a package
  installer and a language server in one install.
- **Reads like Lua.** `local`, `fn … end`, `..`, tables, closures,
  coroutines. A small language you can keep in your head, not a big one with
  a small one inside it.
- **Checked before it runs.** Types on every function, `integer` apart from
  `float`, no `nil` where the type does not say `?`, classes and enums the
  compiler knows the shape of, a `match` that will not compile with a case
  missing.

## Who it is for

People who like how Lua reads and have outgrown what it lets through: the
typo in a field name that surfaces a week later, the `nil` that travels
three functions before it breaks something, the class system each project
builds again out of metatables.

If you have wanted Lua with real classes and a compiler that says no, and
you are starting a program rather than extending one, Saule is meant for
you.

## Who it is not for

**Saule does not run Lua code.** It is not a superset of Lua, it does not
load Lua modules, and it has no C API for embedding it in another program.

So if your code has to live inside a host that speaks Lua, such as a game
engine, Neovim, Redis, OpenResty or a Roblox experience, Saule is the wrong
tool, and the two below are the right ones.

## Why not Luau or Teal?

They answer a different question. Luau and Teal ask *how do I add types to
Lua code where Lua already runs?* Saule asks *what would a typed language
look like if it kept Lua's feel and nothing else had to stay compatible?*

| | Luau | Teal | Saule |
|---|---|---|---|
| What it is | A typed language grown from Lua 5.1, with its own VM | A typed dialect that compiles to Lua | A separate language with its own compiler and VM |
| Runs existing Lua | Most Lua 5.1 code | Uses Lua modules through declarations | No |
| Where it runs | Embedded in a host: Roblox, and engines that adopt it | Anywhere a Lua VM runs | On its own, as a program |
| Types | Gradual: optional, and inferred where left out | Checked where written; `any` is the way out | Required on functions and fields; `any` is rare and has to be cast back |
| `nil` | Optional types, in strict mode | Not tracked: any value may be `nil` | Only a `T?` can be `nil`, and it must be handled |
| Numbers | One `number` | `integer` and `number`, as Lua 5.4 | `integer` and `float`, never mixed without a cast |
| Objects | Tables and metatables, typed | Records over tables and metatables | Classes, interfaces, enums with data |
| Tooling | From the host | From the Lua ecosystem | Formatter, tests, packages and LSP in the one binary |

**Choose Luau** when the host is Roblox or another program that embeds it,
or when you have Lua 5.1 code to bring along and want types added gradually.

**Choose Teal** when the program must run on stock Lua or LuaJIT and use
LuaRocks libraries, and you want the compiler to check what you annotate.

**Choose Saule** when nothing ties you to a Lua runtime and you want the
checks to be the default, not something added on: no untyped corner to fall
back into, no metatable underneath the class, one tool to install.

## What it costs

Being a separate language is not free, and it is better to hear it here.

- **No Lua ecosystem.** LuaRocks libraries do not load. Saule has its own
  [packages](https://github.com/lauriszz123?tab=repositories&q=saule-), and
  there are far fewer of them.
- **It is young.** The language still changes between releases. Read
  [the stability notes](https://github.com/lauriszz123/saule/blob/main/STABILITY.md)
  before building something that cannot easily be updated.
- **It is not embeddable.** There is no way yet to host Saule inside a C or
  Rust program as a scripting layer.
- **Speed is Lua's, not LuaJIT's.** Programs run on a bytecode VM that is
  level with PUC Lua 5.4 over the benchmark suite: faster on some programs,
  slower on others. There is no JIT.

## See for yourself

- **[A Tour of Saule](/saule/guides/tour/)**: the language in twenty minutes.
- **[Saule for Lua Programmers](/saule/guides/from-lua/)**: what changes, side by side.
- **[Playground](/saule/play/)**: run it in the browser, nothing to install.
