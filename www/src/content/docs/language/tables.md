---
title: "Tables"
description: "Tables are Saule's only data structure — same model as Lua. A single table holds both an array part (contiguous 1-based integer keys) and a map part…"
sidebar:
  order: 3
---

<!-- Generated from LANGUAGE.md by `npm run sync-docs`. Edit that file, not this one. -->

Tables are Saule's only data structure — same model as Lua. A single table holds both an **array part** (contiguous 1-based integer keys) and a **map part** (everything else: strings, booleans, non-positive integers). The two parts share one value space and one length.

### Table Types

A table type is written in one of two forms:

| Form          | Meaning                                           |
| ------------- | ------------------------------------------------- |
| `table<V>`    | Array: integer keys, `V` values                   |
| `table<K, V>` | Map: `K` keys (`integer` or `string`), `V` values |
| `table`       | Any table — element types unknown                 |

`table<V>` and `table<integer, V>` are the **same type**; the array form just
leaves the implicit integer key unwritten.

```saule
local names: table<string> = {"alice", "bob"}          -- array of string
local same: table<integer, string> = names             -- identical type
local ages: table<string, integer> = {alice: 30}       -- string-keyed map
local nested: table<table<string>> = {names}           -- tables nest
```

### Array Suffixes

`T[]` is sugar for `table<integer, T>` — the integer-keyed array form, written
the way most languages write an array:

```saule
local names: string[] = {"alice", "bob"}
local same: table<integer, string> = names   -- the same type, spelled out
local also: table<string> = names            -- and the same as the array form
```

It is **only** notation. There is no separate array type: `string[]`,
`table<integer, string>` and `table<string>` are one type with three
spellings, so they are mutually assignable, and all three print as
`table<integer, string>` when a message reports a type back.

Each suffix wraps the type once, so they stack:

| Written | Means                                                              |
| ------- | ------------------------------------------------------------------ |
| `T[]`   | `table<integer, T>`                                                |
| `T[][]` | `table<integer, table<integer, T>>`                                |
| `T[,]`  | `table<integer, table<integer, T>>` — a comma is another dimension |
| `T[,,]` | three levels, the same as `T[][][]`                                |

`T[,]` and `T[][]` are the same type. Saule's tables nest rather than being
rectangular, so there is nothing for a comma to mean _other_ than another
level, and no dimension is checked: a `T[,]` can hold rows of different
lengths.

```saule
local grid: integer[][] = {{1, 2}, {3, 4}}
local same: integer[,] = grid               -- identical type
println(grid[2][1])                         -- 3
```

Suffixes apply left to right, which is what makes `?` read correctly beside
one:

```saule
class Dog
    name: string = "rex"
end

local maybeList: Dog[]? = nil               -- a nullable array
local maybeDogs: Dog?[] = {Dog(), nil}      -- an array of nullable Dog

println(maybeList == nil)                   -- true
println(#maybeDogs)                         -- 2
```

There is no `[K]` form for map keys — a string-keyed table stays
`table<string, V>`. A suffix only ever adds an integer-keyed level, because
that is the one case with an implicit key to leave out.

### Element Types Are Invariant

Tables are mutable, so a `table<Dog>` is **not** a `table<Animal>` — in
either direction. Writing through the wider name would put an `Animal` into
a table the narrower name still believes holds only `Dog`s:

```saule
class Animal
    fn speak() -> string
        return "..."
    end
end

class Dog extends Animal
    fn fetch() -> string
        return "ball"
    end
end

local dogs: table<Dog> = {}
local animals: table<Animal> = dogs    -- ERROR: table<Dog> is not table<Animal>
Table.insert(animals, Animal())        -- ...this is why
```

The same applies to key types: `table<string, integer>` and
`table<integer, integer>` are unrelated.

An empty `{}` literal has no element type yet, so it fills any table slot,
and a bare `table` annotation accepts anything.

### Literals

```saule
-- Array part (positional entries — auto-indexed from 1).
local nums: table<integer> = {10, 20, 30}
print(nums[1])     -- 10
print(#nums)       -- 3

-- Map part (named entries).
local p: table = { name: "Arthur", health: 100, alive: true }

-- Mixed: positional first, then named.
local mix: table = { "a", "b", color: "red", 99 }
```

Keys in `{ key: value }` literals can be bare identifiers or quoted strings — both produce a string-keyed map entry. A reserved word may be a key too — `{ type: "click", end: 3 }` — since a key is a string and not a name; it is read back with `t.type`.

#### Computed keys

A key in brackets is an expression, evaluated where it is written:

```saule
local field: string = "name"
local row: table<string, string> = { [field]: "Ada", role: "author" }

-- Any key type the table accepts, not only strings:
local byId: table<integer, string> = { [1 + 1]: "two", [3]: "three" }
```

The brackets are what distinguishes the two meanings: a bare `name:` is sugar
for the string key `"name"`, so a key that should be _computed_ has to say so —
`{ field: "Ada" }` keys by the text `"field"`, `{ [field]: "Ada" }` by what
`field` holds. `["name"]` and `name:` are the same key written two ways, and a
computed key is checked against the table's declared key type exactly as
`t[k] = v` would be.

### Indexed Access

`t[k]` accepts any value as a key:

```saule
local scores: table = {}
scores["arthur"] = 50
scores["merlin"] = 80
scores[1] = "first place"
```

### Lua-style Dotted Access

`t.foo` is equivalent to `t["foo"]` — both read and write, in any combination:

```saule
local cfg: table = {}
cfg.title = "My Game"        -- same as cfg["title"] = "My Game"
cfg["width"] = 1920          -- same as cfg.width = 1920

print(cfg.title)             -- "My Game"
print(cfg["width"])          -- 1920
print(cfg.missing ?? "none") -- none: a name the table does not have
```

This is plain map sugar, so it only applies to **tables**. Class instances and statics keep their strict `obj.field` semantics: writing a previously-undeclared field on an instance is still a compile error.

### Reading an Element That Is Not There

`t[k]` has the table's element type: on a `table<string, integer>` it is an
`integer`, not an `integer?`. So the read has to find an element. A key the
table does not have, or an index past the end, stops the program **at the
read**, naming the key:

```saule
local ages: table<string, integer> = { alice: 30 }
local xs: table<integer> = {1, 2, 3}

local a: integer = ages["alice"]     -- 30
local b: integer = ages["nobody"]    -- ERROR at run time: the table has no element at "nobody"
println(xs[10] + 1)                  -- ERROR at run time: the table has no element at 10
```

That is what keeps the promise the type makes. A variable declared `integer`
never holds `nil`, because the `nil` a missing key would read as is refused
where it would have come in, not wherever it happened to be used later.

A read answers `nil` instead, with no error, wherever a `nil` is an answer:

| Written                          | Meaning                                                                |
| -------------------------------- | ---------------------------------------------------------------------- |
| `t[k] ?? d`                      | The element, or `d` when it is not there                               |
| `t[k] == nil`, `t[k] != nil`     | Whether it is there                                                    |
| `t[k]!`                          | The element; a missing one is the force-unwrap error                   |
| `t[k]?.name`, `t?[k]`            | Safe access through it                                                 |
| `if seen[k] then`, `not seen[k]` | A condition: `nil` counts as `false`                                   |
| `local v: V? = t[k]`             | Kept as a `nil` in a nullable local, field, parameter or return value  |
| `match t[k] case nil then …`     | A `match` with an arm for `nil`                                        |
| `println(t[k])`                  | Passed to a parameter of type `any`, which takes whatever it is handed |

```saule
local ages: table<string, integer> = { alice: 30 }

println(ages["nobody"] ?? 0)         -- 0
println(ages["nobody"] == nil)       -- true

local found: integer? = ages["nobody"]
if found != nil then
    println(found + 1)               -- `found` is an `integer` in here
end
```

`t.name` reads the same way as `t["name"]`. A table declared with nullable
elements, `table<string, integer?>`, says in its type that a read may be
`nil`, so reading one never fails.

One pattern from Lua needs the type written out. A local with no annotation
takes the element type, so the read is the kind that has to find something,
and testing the local for `nil` afterwards is a test that can never pass.
The compiler reports it instead of letting it fail at run time:

```saule
local cache: table<string, integer> = {}

local hit = cache["k"]
if hit == nil then end       -- ERROR: `hit` is never `nil`

local kept: integer? = cache["k"]    -- write the `?`, and the `nil` is kept
if kept == nil then
    println("miss")                  -- miss
end
```

### Length

`#t` returns the array length — the count of contiguous integer keys starting at `1`. Map entries don't contribute to `#`:

```saule
local t: table = {10, 20, 30, name: "tags"}
print(#t)    -- 3
```

### Removing Keys

Assigning `nil` clears a map entry's **value** but does not remove its
**key** — so JSON-style `{"x": null}` round-trips faithfully:

```saule
local user: table<string, any> = {}
user["name"] = "Arthur"
user["draft"] = true

user["draft"] = nil
print(user["draft"] ?? "no value")   -- no value
print(#Table.keys(user))             -- 2: the key is still there
```

A cleared entry reads like a missing one: `user["draft"]` used as its type
fails, and `?? d` or `== nil` answer for it. A `for k, v in t` loop still
visits the key, though, and hands out the `nil` as `v`. So only a table
whose elements are nullable can hold `nil`, as only a `T?` variable can:
`t[k] = nil` on a `table<string, integer>` is a compile error, and so is
storing a value that may be `nil`. Declare a table that will have entries
cleared as `table<string, integer?>`, and the loop's `v` says what it may
be. A `table<string, any>` holds dynamic data, such as the JSON above, and
accepts `nil` as it is.

Use [`Table.removeKey(t, key)`](/saule/stdlib/table/)
when you want to remove the **key itself**, even if its value is already `nil`.
The function returns the previous value, or `nil` if the key was absent.
Continuing the example:

```saule
Table.removeKey(user, "draft")
print(#Table.keys(user))             -- 1: the key is gone
```

Unlike `Table.remove(t, i)`, which removes an array element by position and
shifts later elements down, `Table.removeKey` leaves the array part alone.
`Table.clear(t)` empties both parts.

### Iterating

`for v in t` walks the array part. `for k, v in t` walks both the array and map parts (key/value iteration). See [Loops](/saule/language/loops/) and the [Standard Library](/saule/stdlib/table/) for the full set of helpers (`Table.insert`, `Table.sort`, `Table.concat`, …).

---
