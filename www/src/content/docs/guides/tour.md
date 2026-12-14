---
title: A Tour of Saule
description: The whole language in about twenty minutes, one runnable program at a time.
sidebar:
  order: 4
---

This page goes through the language once, front to back, in about twenty
minutes. Every block is a complete program: paste it into a file and
`saule run` it, or into the [Playground](/saule/play/). The comments show what
it prints.

If you already write Lua, [Saule for Lua Programmers](/saule/guides/from-lua/)
is the shorter road.

## 1. Values and types

Four types cover most code: `integer`, `float`, `string` and `boolean`. A
`local` may state its type or take it from the value on the right.

```saule
local name: string = "Ada"
local age: integer = 36
local height: float = 1.68
local known = true                 -- a boolean, inferred

println(name .. " is " .. age)     -- Ada is 36
println("${name} is ${age}")       -- Ada is 36
println("${height:.1f} m")         -- 1.7 m
println(7 / 2)                     -- 3: two integers divide to an integer
println(7.0 / 2.0)                 -- 3.5
println(age as float / 2.0)        -- 18.0
```

Integers and floats do not mix on their own. `age / 2.0` is a compile error;
`age as float / 2.0` says which one was meant. `..` joins strings and takes
numbers as they are; `${…}` puts a value inside a string, and a format after
a `:` (`${height:.1f}`) shapes it. See
[String Interpolation](/saule/language/types/#string-interpolation).

## 2. Functions

Parameters and the return value state their types. A function may return
more than one value, a parameter may have a default, and an argument may be
passed by name.

```saule
fn area(w: float, h: float) -> float
    return w * h
end

fn minmax(a: integer, b: integer) -> (integer, integer)
    if a < b then
        return a, b
    end
    return b, a
end

fn greet(who: string, greeting: string = "Hello") -> string
    return greeting .. ", " .. who
end

println(area(2.0, 3.5))                 -- 7.0

local lo, hi = minmax(9, 4)
println(lo .. " to " .. hi)             -- 4 to 9

println(greet("Ada"))                   -- Hello, Ada
println(greet("Ada", greeting: "Hi"))   -- Hi, Ada

-- A function is a value. `=>` writes a short one.
local double = (x: integer) => x * 2
println(double(21))                     -- 42
```

## 3. Tables

A table is the one container, as in Lua. Written with values only it is an
array, counted from 1. Written with keys it is a map. The type says what is
inside: `integer[]` is an array of integers, and `table<string, integer>` is a
map from a string to an integer.

```saule
local primes: integer[] = {2, 3, 5, 7}
Table.insert(primes, 11)

println(#primes)                   -- 5
println(primes[1])                 -- 2

for i, p in primes do
    print(i .. ":" .. p .. " ")    -- 1:2 2:3 3:5 4:7 5:11
end
println("")

local stock: table<string, integer> = { apples: 3, pears: 0 }
stock["plums"] = 12
stock.figs = 2                     -- the same as stock["figs"] = 2

for fruit, count in stock do
    println(fruit .. " " .. count)
end

-- The standard library works on tables with short functions.
local even: integer[] = Iter.filter(primes, p => p % 2 == 0)
println(#even)                     -- 1
```

`stock["kiwis"]` is an `integer` by its type, and there is no such element.
Saule does not hand back a `nil` and hope: the read fails, on that line,
naming the key. Where a missing element is an ordinary answer, say what to
do about it:

```saule
local stock: table<string, integer> = { apples: 3 }

println(stock["kiwis"] ?? 0)       -- 0: a default
println(stock["kiwis"] == nil)     -- true: is it there?

local found: integer? = stock["kiwis"]    -- or keep the nil, in a type that allows one
if found != nil then
    println(found + 1)
end
```

## 4. Nothing

A value can be `nil` only if its type ends in `?`. The compiler then makes
sure the empty case is dealt with before the value is used.

```saule
class User
    name: string
    email: string?

    fn init(name: string, email: string?)
        self.name = name
        self.email = email
    end
end

fn find(id: integer) -> User?
    if id == 1 then
        return User("Ada", nil)
    end
    return nil
end

local user: User? = find(1)

println(user?.name ?? "nobody")          -- Ada: `?.` reads through a nil
println(find(2)?.name ?? "nobody")       -- nobody
println(#(user?.email ?? ""))            -- 0

if user != nil then
    println(user.name)                   -- in here `user` is a `User`
end
```

`?.` reads a member if there is something to read it from, `??` gives a
default, and a test against `nil` narrows the type inside the `if`. There is
also `!`, which says "this is not nil" and stops the program if it is.

## 5. Classes

A class declares its fields, a constructor called `init`, and its methods.
Calling the class makes an instance. `local` fields are private, `static`
ones belong to the class.

```saule
interface Shape
    fn area() -> float
end

class Rect implements Shape
    w: float
    h: float

    fn init(w: float, h: float)
        self.w = w
        self.h = h
    end

    fn area() -> float
        return self.w * self.h
    end
end

class Square extends Rect
    fn init(side: float)
        self.super(side, side)
    end
end

class Counter
    local count: integer = 0
    static made: integer = 0

    fn init()
        Counter.made += 1
    end

    fn next() -> integer
        self.count += 1
        return self.count
    end
end

local shapes: Shape[] = {Rect(2.0, 3.0), Square(2.0)}
for s in shapes do
    println(s.area())              -- 6.0, then 4.0
end

local c = Counter()
c.next()
println(c.next())                  -- 2
println(Counter.made)              -- 1
```

An interface is a list of methods a class promises to have. A `Shape[]`
holds anything that implements `Shape`.

## 6. Enums and match

An enum is a closed set of cases, and a case can carry data. `match` takes
one apart, and it does not compile unless every case is covered.

```saule
enum Shape
    Circle(radius: float),
    Box(w: float, h: float),
    Dot
end

fn area(s: Shape) -> float
    return match s
        case Shape.Circle(r) then Math.pi * r * r
        case Shape.Box(w, h) then w * h
        case Shape.Dot then 0.0
    end
end

println(area(Shape.Box(2.0, 3.0)))     -- 6.0
println(area(Shape.Dot))               -- 0.0
```

Add a fourth case to `Shape` and `area` stops compiling until it has an arm
for it.

## 7. Generics

A class or function can leave a type open and have it filled in where it is
used.

```saule
class Stack<T>
    local items: T[] = {}

    fn push(v: T)
        Table.insert(self.items, v)
    end

    fn pop() -> T?
        if #self.items == 0 then
            return nil
        end
        return Table.remove(self.items)
    end
end

fn first<T>(xs: T[]) -> T?
    if #xs == 0 then
        return nil
    end
    return xs[1]
end

local words: Stack<string> = Stack()
words.push("a")
println(words.pop() ?? "empty")        -- a
println(words.pop() ?? "empty")        -- empty

println(first({4, 5}) ?? 0)            -- 4
```

## 8. When things go wrong

For a failure that is part of the plan, return a `T?` and let the caller
decide. For the rest there is `throw`.

What is thrown is an `Error`: a class every program has, with a `message`.
A program's own errors extend it, adding fields when there is more to say,
and a `catch` names the class it takes. `catch e: Error` takes any of them.

A failure the program did not throw, such as dividing an integer by zero or
reading an element that is not there, is a `RuntimeError`, which extends
`Error` too.

```saule
class ParseError extends Error
    line: integer

    fn init(what: string, line: integer)
        self.super(what)
        self.line = line
    end
end

fn parse(text: string) -> integer
    if text == "" then
        throw ParseError("nothing to read", 1)
    end
    return 100 / #text
end

try
    println(parse("four"))             -- 25
    println(parse(""))
catch e: ParseError
    println(e.message .. " on line " .. e.line)    -- nothing to read on line 1
catch e: RuntimeError
    println("a bug: " .. e.message)
catch e: Error
    println("anything else: " .. e.message)
finally
    println("done")                    -- done
end

try
    local xs: integer[] = {1, 2, 3}
    println(xs[10] + 1)
catch e: RuntimeError
    println(e.message)                 -- the table has no element at 10
end
```

## 9. Coroutines

A coroutine is a function that can stop in the middle and be picked up
again. A `for` loop runs one to the end.

```saule
local squares = Coroutine.create(fn(co: Yielder<integer>)
    for i: integer = 1, 4 do
        co.yield(i * i)
    end
end)

for v in squares do
    print(v .. " ")                    -- 1 4 9 16
end
println("")
```

## 10. More than one file

A script is one file. A project is a folder with a `saule.config`, a `Main`
class to start from, and as many files as it needs. `saule init` writes the
first two.

```sh
saule init inventory
cd inventory
saule run
```

A file shares what it marks `export`, and another file asks for it by path:

```saule
-- src/items/Item.sau
export class Item
    name: string
    price: float

    fn init(name: string, price: float)
        self.name = name
        self.price = price
    end
end
```

```saule
-- src/main.sau
from "items/Item" import Item

class Main
    static fn main()
        local item: Item = Item("lamp", 19.5)
        println(item.name .. " costs " .. item.price)
    end
end
```

## 11. The tools

One install brings all of it:

| Command | What it does |
|---|---|
| `saule run` | Check and run a file or a project |
| `saule repl` | Start an interactive REPL session |
| `saule check` | Check without running |
| `saule fmt -w <file>` | Format a file in place |
| `saule test` | Run the project's tests |
| `saule build` | Make one executable out of a project |
| `saule install` | Fetch the project's dependencies |
| `saule-lsp` | The language server editors talk to, installed alongside |

The [CLI reference](/saule/reference/cli/) has each of them in full, and
[Editor Support](/saule/reference/editors/) covers VS Code, IntelliJ and
Neovim.

## Where to go next

- **[Language Guide](/saule/language/types/)**: each part of this page again, complete.
- **[Standard Library](/saule/stdlib/prelude-always-in-scope/)**: `String`, `Math`, `Table`, `Iter`, `Io`, `Os`.
- **[Examples](/saule/examples/)**: whole programs to read.
- **[Why Saule](/saule/guides/why-saule/)**: who it is for, and how it differs from Luau and Teal.
