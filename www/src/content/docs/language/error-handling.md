---
title: "Error Handling"
description: "Saule uses try / catch for failures: an error the program throws on purpose, and a runtime error it did not plan for. For expected, recoverable…"
sidebar:
  order: 11
---

<!-- Generated from LANGUAGE.md by `npm run sync-docs`. Edit that file, not this one. -->

Saule uses `try / catch` for failures: an error the program throws on purpose, and a [runtime error](/saule/language/error-handling/#runtime-errors) it did not plan for. For expected, recoverable failures — missing data, invalid input, parse errors — prefer **nullable return types** (`-> T?`) and let null safety carry the failure through the type system.

### The `Error` Class

What is thrown is an **`Error`**. The class is in every program, with nothing to import:

```
class Error
    message: string

    fn init(message: string)
end
```

`Error("…")` makes one, and it prints as its class and its message:

```saule
local e: Error = Error("the disk is full")
println(e.message)                      -- the disk is full
println(e)                              -- Error: the disk is full
```

A program's own errors are classes that **extend** `Error`. One with nothing to add needs no body. One that carries more declares its fields and hands the message up with `self.super(...)`:

```saule
class NotFound extends Error
end

class Refused extends Error
    code: integer

    fn init(reason: string, code: integer)
        self.super(reason)
        self.code = code
    end
end

local missing: Error = NotFound("no such account")
local refused: Refused = Refused("the account is frozen", 423)

println(missing)                        -- NotFound: no such account
println(refused.message, refused.code)  -- the account is frozen  423
println(refused is Error)               -- true
```

`Error` and `RuntimeError` are the same two classes in every module, so their names cannot be declared again: a module's own `class Error` is refused.

### Throwing Errors

`throw` takes an `Error`, or an instance of a class that extends it:

```saule
class Player
    health: integer = 100

    fn damage(amount: integer)
        if amount < 0 then
            throw Error("Damage cannot be negative")
        end

        self.health = self.health - amount
    end
end

local p: Player = Player()
p.damage(10)
println(p.health)                       -- 90
```

Anything else is refused when the program is compiled — a string, a number, a class that does not extend `Error`, a value that may be `nil`:

```saule
throw "Damage cannot be negative"       -- ERROR: `throw` takes an `Error`, and this is `string`
```

A value typed `any` cannot be placed by the checker, so it is asked when it is thrown: an `any` that turns out not to be an `Error` fails there, as a runtime error.

### Try / Catch

```saule
class Player
    health: integer = 0

    fn init(health: integer)
        self.health = health
    end

    fn damage(amount: integer)
        if amount < 0 then
            throw Error("Damage cannot be negative")
        end

        self.health = self.health - amount
    end
end

try
    local p: Player = Player(100)
    p.damage(-10)
catch e: Error
    println("Caught: " .. e.message)    -- Caught: Damage cannot be negative
end
```

The `catch` clause names the error and the class it takes. A clause for a class takes that class and every class below it, so `catch e: Error` takes any error at all. Inside the catch block, code runs as if the `try` block had returned normally.

### Several `catch` clauses

A `try` may carry more than one clause. They are tried **in source order**, and the first whose class the error is an instance of handles it; an error no clause accepts carries on to the enclosing `try`:

```saule
class ParseError extends Error
    line: integer

    fn init(detail: string, line: integer)
        self.super(detail)
        self.line = line
    end
end

class NotFound extends Error
end

fn risky()
    throw ParseError("unexpected `}`", 3)
end

try
    risky()
catch e: NotFound
    println("missing: " .. e.message)
catch e: ParseError
    println("parse: " .. e.message .. " on line " .. e.line)   -- parse: unexpected `}` on line 3
catch e: Error
    println("something else: " .. e.message)
end
```

Each clause's binding is scoped to its own body, so the clauses are free to reuse a name. The narrow classes go first: `catch e: Error` matches every error, which is why it belongs last — a clause after it can never run, and the compiler says so:

```saule
try
    throw NotFound("boom")
catch e: Error
    println("anything")
catch e: NotFound    -- ERROR: this `catch NotFound` can never run
    println("never")
end
```

A clause can only be for `Error`, a class that extends it, an interface (which an error's class may implement), or `any`. Nothing else is ever thrown, so a `catch e: string` would wait for a value that cannot arrive, and is refused.

### Runtime Errors

A failure the program did not `throw` is a **`RuntimeError`**: an
integer divided by zero, a `!` on `nil`, a read of a table element that is
not there, a built-in function refusing its argument, `error(msg)`, a failed
`assert`, a stack overflow. `RuntimeError` extends `Error`, and its
`message` is the first line of what would otherwise have been printed as the
program ended:

```saule
fn share(total: integer, people: integer) -> integer
    return total / people
end

try
    println(share(10, 0))
catch e: RuntimeError
    println("could not share: " .. e.message)   -- could not share: integer division by zero
end

println("still running")                        -- still running
```

It does not matter how far down the failure happened: in the `try` itself,
in a function it called, in a callback a built-in function ran, or in an
operator overload. The nearest enclosing `try` with a clause that takes a
`RuntimeError` gets it, and a `finally` on the way out still runs.

Because it is an `Error`, `catch e: Error` takes it too. That is the
difference between the two clauses: `catch e: RuntimeError` takes only the
failures the program did not throw, and a clause for one of the program's
own errors never takes one by accident:

```saule
class Refused extends Error
end

try
    local xs: integer[] = {1, 2, 3}
    println(xs[10] + 1)
catch e: Refused
    println("refused: " .. e.message)
catch e: RuntimeError
    println("a runtime error: " .. e.message)   -- a runtime error: the table has no element at 10
end
```

This is what lets a program that runs other code keep going when that code
fails: a request handler, a plugin, one test among many. Wrap the call,
catch `Error`, report it, carry on.

With no clause that takes it, an error ends the program, with its message,
the source line and the stack trace.

### `finally`

A `finally` block runs on **every** way out of the `try`: normal completion, a clause that handled a throw, a throw that no clause handled, and a `return`, `break` or `continue` from inside:

```saule
local path: string = Os.tmpname()

local out: File = Io.open(path, IoMode.Write)!
out.write("port=8080")
out.close()

fn parse(text: string) -> string
    local eq: integer?, _: integer? = String.find(text, "=")
    if eq == nil then
        throw Error("no `=` in `" .. text .. "`")
    end
    return String.sub(text, eq + 1)
end

fn fallback() -> string
    return "80"
end

fn readPort() -> string
    local f: File = Io.open(path, IoMode.Read)!
    try
        return parse(f.read("a") ?? "")
    catch e: Error
        return fallback()
    finally
        f.close()            -- runs on all three paths
    end
end

println(readPort())              -- 8080
Os.remove(path)
```

When nothing handled the throw, the `finally` runs and then the error carries on outward — cleanup does not swallow the failure. A `try` needs at least one of `catch` and `finally`; with neither it protects nothing and runs nothing.

### Nullable returns for expected failures

```saule
class Player
    local name: string

    fn init(name: string)
        self.name = name
    end

    fn getName() -> string
        return self.name
    end
end

class Repo
    local items: table<Player>

    fn init(items: table<Player>)
        self.items = items
    end

    fn findPlayer(id: integer) -> Player?
        if id < 0 or id > #self.items then
            return nil
        end
        return self.items[id]
    end
end

local repo: Repo = Repo({Player("Arthur")})

local name: string = repo.findPlayer(5)?.getName() ?? "Unknown"
println(name)                   -- Unknown
println(repo.findPlayer(1)?.getName() ?? "Unknown")     -- Arthur
```

Reserve `try / catch` for what is not part of the plan — bad data from an external source, a contract another part of the program broke, code the program runs but did not write. For everyday "this lookup might miss", `T?` plus `?.` / `??` keeps the failure mode visible in the type signature.

---
