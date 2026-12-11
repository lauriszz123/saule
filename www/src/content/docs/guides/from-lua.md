---
title: Saule for Lua Programmers
description: What carries over from Lua, what is spelled differently, and what Saule refuses that Lua lets through.
sidebar:
  order: 5
---

Saule keeps Lua's shape: `local`, `end`, `..`, tables, closures, coroutines,
`--` comments, `[[ … ]]` strings, arrays that start at 1. If you can read
Lua you can read Saule. This page is the list of what is different.

One thing first, so nobody is surprised later: **Saule does not run Lua
code.** It is its own language with its own compiler and runtime, not a type
layer over Lua. See [Why Saule](/saule/guides/why-saule/) for what that buys
and what it costs.

## The same program, twice

```lua
-- Lua
local Account = {}
Account.__index = Account

function Account.new(owner)
  return setmetatable({ owner = owner, balance = 0 }, Account)
end

function Account:deposit(amount)
  self.balance = self.balance + amount
end

local a = Account.new("Ada")
a:deposit(50)
print(a.owner .. " has " .. a.balance)
```

```saule
-- Saule
class Account
    owner: string
    balance: integer = 0

    fn init(owner: string)
        self.owner = owner
    end

    fn deposit(amount: integer)
        self.balance += amount
    end
end

local a = Account("Ada")
a.deposit(50)
println(a.owner .. " has " .. a.balance)    -- Ada has 50
```

No metatable, no `__index`, no `:` against `.`. And `a.deposit("fifty")`, or
`a.balanse`, is an error before the program starts.

## Spelled differently

| Lua | Saule | |
|---|---|---|
| `function f(a) … end` | `fn f(a: integer) -> integer … end` | Parameters and results are typed |
| `function(x) return x * 2 end` | `x => x * 2` | The long form `fn(x: integer) -> integer … end` works too |
| `local x <const> = 8` | `const x = 8` | Checked before the program runs; fields can be `const` too |
| `~=` | `!=` | |
| `obj:method(x)` | `obj.method(x)` | `self` is always there |
| `a // b` | `a / b` | On two integers `/` already truncates |
| `x = a or default` | `x = a ?? default` | `??` asks about `nil` only, not `false` |
| `print(x)` | `println(x)` | `print` writes no newline |
| `s:upper()`, `#s` | `String.upper(s)`, `#s` | `#` counts characters, not bytes |
| `string.format`, `table.insert`, `math.floor` | `String.format`, `Table.insert`, `Math.floor` | The libraries are capitalised |
| `name .. " has " .. hp`, `string.format("%.2f", p)` | `"${name} has ${hp}"`, `"${p:.2f}"` | Values and formats go in the string; `..` still works |
| `"x" .. tostring(true)` | `"x" .. true` | `..` takes a `boolean` |
| `pairs(t)`, `ipairs(t)` | `for k, v in t`, `for i, v in t` | No iterator function to call |
| `require("mod")` | `from "mod" import Thing` | A file shares what it marks `export` |
| `pcall(f)` | `try … catch e: Error … end` | See [below](#errors) |
| `error("msg")` | `throw Error("msg")`, or `error("msg")` | |
| `setmetatable` + `__add` | `class V implements OpAdd<V, V>` | Operators are interfaces |
| `...` | `...args: integer` | Variadics are typed |
| `f(table.unpack(t))` | `f(...t)` | The spread fills `f`'s own `...` parameter |
| `goto` | | There is none; `continue` and `break` exist |

## What Saule refuses

These all run in Lua and fail later, or never. In Saule they do not compile.

```saule
local count: integer = 10
local ratio: float = 0.5

-- count = "ten"            ERROR: a string is not an integer
-- total = count + 1        ERROR: `total` was never declared; there are no accidental globals
-- local x = count * ratio  ERROR: integer and float do not mix; say which
local x: float = count as float * ratio

-- if count then … end      ERROR: a condition is a boolean; write `count != 0`
if count != 0 then
    println(x)              -- 5.0
end
```

Lua has one number type and converts as it goes. Saule has
[`integer` and `float`](/saule/language/types/#integer-vs-float) and asks
you to say when one becomes the other. Lua treats everything but `nil` and
`false` as true. Saule wants a `boolean`.

## nil

In Lua any variable can be `nil` at any time. In Saule a value can be `nil`
only if its type ends in `?`, and then it has to be dealt with before it is
used:

```saule
fn lookup(id: integer) -> string?
    if id == 1 then
        return "Ada"
    end
    return nil
end

local name: string? = lookup(2)

-- println("Hello, " .. name)       ERROR: `name` may be nil
println("Hello, " .. (name ?? "stranger"))    -- Hello, stranger

if name != nil then
    println(#name)                  -- in here `name` is a `string`
end
```

### Tables and missing keys

This is the difference that matters most to Lua habits. In Lua a missing
key reads as `nil` and the program goes on. In Saule a `table<string,
integer>` holds integers, so a read that finds nothing **fails at the
read**, unless the code says what a missing element should be:

```saule
local stock: table<string, integer> = { apples: 3 }

println(stock["apples"])                -- 3
println(stock["kiwis"] ?? 0)            -- 0
println(stock["kiwis"] == nil)          -- true

-- local n: integer = stock["kiwis"]    stops here: the table has no element at "kiwis"

-- The Lua habit of reading first and testing afterwards needs the `?` written:
local hit: integer? = stock["kiwis"]
if hit == nil then
    println("none in stock")            -- none in stock
end
```

Assigning `nil` to an element clears its value. It does not remove the key,
as it does in Lua.

## Errors

`pcall` becomes `try` / `catch`. Lua lets `error` carry any value; Saule
throws one kind of thing, an `Error`, which is a class every program has. It
holds a `message`, and a program's own errors are classes that extend it. A
`catch` names the class it takes.

Everything Lua would have raised on its own (arithmetic on the wrong thing,
a failed `assert`, `error`) is a `RuntimeError`, which extends `Error` too:

```saule
class Negative extends Error
end

fn risky(d: integer) -> integer
    if d < 0 then
        throw Negative("negative")
    end
    return 100 / d
end

for d in {5, 0, -1} do
    try
        println(risky(d))                       -- 20
    catch e: Negative
        println("thrown: " .. e.message)        -- thrown: negative
    catch e: RuntimeError
        println("failed: " .. e.message)        -- failed: integer division by zero
    end
end
```

`catch e: Error` takes both, like a bare `pcall`. A string or a table
cannot be thrown: `throw "negative"` does not compile.

## What is not there

- **Metatables.** Classes, interfaces and the operator interfaces
  (`OpAdd`, `OpIndex`, `OpToString`, …) cover what they are used for.
- **Implicit globals.** A name is declared before it is used.
- **String methods.** `s:upper()` is `String.upper(s)`.
- **`goto`.**
- **The C API.** Saule is not embedded into a host program the way Lua is.
  It runs programs of its own; native code is reached through
  [packages](/saule/language/project-configuration/).

## What is there instead

- **Classes** with inheritance, interfaces, private and static members.
- **Enums that carry data** and a [`match`](/saule/language/pattern-matching/) the compiler checks for missing cases.
- **Generics**: `table<string, Player>`, `Stack<T>`, `fn first<T>(xs: T[]) -> T?`.
- **Named and default arguments**: `greet("Ada", greeting: "Hi")`.
- **Compound assignment** (`+=`, `..=`) and `continue`.
- **One binary** with the formatter, test runner, package installer and language server in it.

[A Tour of Saule](/saule/guides/tour/) shows each of these in a few lines.
