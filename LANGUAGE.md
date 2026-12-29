<img src="brand/png/saule-logo-512.png" alt="Saule" width="128" align="right">

# The Saule Language

The language guide: every feature, with examples. Saule is a statically typed,
class-oriented language inspired by Lua's simplicity and runtime model,
designed to be minimal to write but powerful to use. It is structured around
files, classes, interfaces, and scripts.

Read it in order as a tutorial, or jump to a section. It is also published, a
page per section, at
[lauriszz123.github.io/saule](https://lauriszz123.github.io/saule/).

> 📚 Looking for the **standard library**? See **[DOCS.md](./DOCS.md)**.
>
> 🚀 New here? Start with the **[README](./README.md)** — install, a taste of
> the language, and the commands.

<!--
  Code fences here say `luau`, not `saule`. GitHub highlights a fence only when
  Linguist knows the language, and it has no entry for Saule — so a fence
  tagged `saule` renders as flat grey text. Luau is the closest one it knows:
  Lua's syntax plus `:` type annotations, `->` return types, `?` nullability
  and `<T>` generics, which covers nearly all of Saule's surface. Keywords we
  don't share (`fn`, `class`, `match`, `enum`) simply stay uncoloured.

  The website is unaffected: `npm run sync-docs` rewrites these fences back to
  `saule`, so the docs pages are highlighted by the real grammar in
  `grammar/saule.tmLanguage.json`.
-->

---

## Table of Contents

- [Types](#types)
- [Variables](#variables)
- [Tables](#tables)
- [Functions](#functions)
- [Lambdas and Closures](#lambdas-and-closures)
- [Classes](#classes)
- [Interfaces](#interfaces)
- [Enums](#enums)
- [Pattern Matching](#pattern-matching)
- [Null Safety](#null-safety)
- [Error Handling](#error-handling)
- [Loops](#loops)
- [Coroutines](#coroutines)
- [Imports and File Structure](#imports-and-file-structure)
- [Project Configuration](#project-configuration)
- [Testing](#testing)
- [Quick Reference](#quick-reference)
- [Grammar](#grammar)
- [Standard Library →](./DOCS.md)

---

## Types

Saule has 10 primitive types, inherited from Lua's type system but statically declared. Lua's single `number` type is split into two distinct types in Saule, and Lua's single `string` type is likewise split into text and bytes:

| Type            | Description                                                                                                                                           |
| --------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------- |
| `integer`       | Whole numbers, no decimal component. 64-bit signed; [overflow wraps](#integer-overflow)                                                               |
| `float`         | Decimal numbers, 64-bit precision                                                                                                                     |
| `byte`          | An `integer` restricted to `0..=255`. Widens to `integer` for free; narrowing needs a checked [`as byte`](#the-byte-type)                             |
| `string`        | Immutable text, always valid UTF-8. Measured and indexed in **codepoints**                                                                            |
| `bytes`         | Immutable buffer of arbitrary bytes, no encoding promised. Measured and indexed in **bytes** — see [`bytes` vs `string`](#bytes-vs-string)            |
| `boolean`       | `true` or `false`                                                                                                                                     |
| `nil`           | Absence of value                                                                                                                                      |
| `fn(A, B) -> R` | First-class function values, typed by [signature](#function-types)                                                                                    |
| `table<T>`      | The only data structure, typed generically. Also written `T[]` — see [Array Suffixes](#array-suffixes)                                                |
| `any`           | A value of unknown type. Anything may be assigned **to** an `any`; getting a value back **out** requires a checked [`as` cast](#escaping-any-with-as) |

Parameters and fields must declare their type; on a local or a return type the annotation is optional and inferred from what was written. A variable cannot be `nil` unless its type is marked nullable with `?`.

### Integer vs Float

Use `integer` for whole values like counts, indices, and health. Use `float` for precision values like position, speed, and ratios:

```luau
local health: integer = 100
local speed: float = 3.14
local index: integer = 1
local ratio: float = 0.75
```

Mixing `integer` and `float` directly is a **compile error**:

```luau
local health: integer = 100
local dmg: float = 10.5
local result = health - dmg    -- ERROR: cannot mix integer and float
```

Saule never auto-promotes — the checker catches this at compile time, so a hidden `int / int` truncating into a `float` slot is impossible.

### Float Literals

Because the two types never mix implicitly, a whole number that belongs in a
`float` has to _say_ it is one. There are three ways to write it:

```luau
local ratio: float = 0.75
local half: float = .5         -- the integer part may be omitted
local speed: float = 10f       -- `f` / `F` suffix: this is 10.0
local scale: float = 1.0       -- the same thing, written out
local exact: float = 2.5f      -- allowed, though the `.5` already decided it
local budget: float = 1e9      -- exponent: this is 1000000000.0
```

The suffix earns its keep in expressions, where `10f` is considerably easier to
read than `10 as float`:

```luau
local speed: float = 3.5
println(speed * 2f)            -- 7.0
```

A trailing dot is **not** a float: `1.` lexes as `1` followed by `.`, which is
what keeps `1..2` (concatenation) and `1.foo` (member access) unambiguous.
Write `1.0` or `1f` instead.

#### Exponents

`e` (or `E`) followed by an optional sign and at least one digit multiplies the
literal by that power of ten:

```luau
local budget: float = 1e9         -- 1000000000.0
local milli: float = 1.5e3        -- 1500.0
local tiny: float = 2e-7          -- 0.0000002
local avogadro: float = 6.022E+23
local half: float = .5e2          -- 50.0, leading dot and exponent together
```

An exponent always makes a **float**, with or without a fractional part in the
mantissa. `1e9` is `1000000000.0`, not the `integer` `1000000000` — the
notation is for real numbers, and letting the _value_ decide the type would
mean `1e9` and `1.0e9` were different types. Lua 5.3 draws the line in the
same place, as Saule already does for `/` and `^`.

The digits after `e` are required, and that is what keeps the near misses
readable: `1e` is the number `1` followed by the name `e`, and `1end` is still
`1` then `end`. A hex literal has no exponent form — `0x1e9` is one
hexadecimal integer, since `e` is a hex digit there.

### Base Prefixes

Integers can be written in hex or binary, with `_` allowed anywhere as a digit
separator:

```luau
local mask: integer = 0xFF        -- 255
local flags: integer = 0b1010     -- 10
local colour: integer = 0xFF_80_00
local glyph: integer = 0xE5CD     -- a font codepoint
```

Both forms produce ordinary `integer` values — there is no separate type. A
prefix with no digits (`0x`) or an invalid digit for the base (`0xGG`, `0b102`)
is a lex error. The `_` separator belongs to these two forms only: in decimal,
`1_000` is the number `1` followed by an identifier.

### String Literals

Strings are written with either `"` or `'`, exactly as in Lua. The two are the
same type and the same syntax — only the quote that opened a literal closes it,
so each style lets the other appear unescaped:

```luau
local plain: string = "hello"
local same: string = 'hello'

local quoted: string = 'he said "hi"'
local possessive: string = "it's fine"
```

These escapes are recognised, and both quote escapes work in either style, so
moving a literal between them never invalidates one:

| Escape    | Meaning                                                               |
| --------- | --------------------------------------------------------------------- |
| `\n`      | Newline                                                               |
| `\t`      | Tab                                                                   |
| `\r`      | Carriage return                                                       |
| `\0`      | NUL                                                                   |
| `\\`      | Backslash                                                             |
| `\"`      | Double quote                                                          |
| `\'`      | Single quote                                                          |
| `\$`      | Dollar sign: `\${` is text, not a [value](#string-interpolation)      |
| `\xHH`    | The codepoint with that two-digit hex value: `\x41` is `A`            |
| `\u{...}` | The codepoint with that one-to-six-digit hex value: `\u{1F600}` is 😀 |

Anything else after a backslash is a lex error. A literal newline inside a
string is allowed and is kept as-is.

Both numeric escapes name a **codepoint**, not a byte. A `string` is always
valid UTF-8, so `"\x80"` is U+0080 — two bytes once encoded — and not a lone
`0x80`, which is not text at all. `Bytes.of(0x80)` is how that byte is written,
and the distinction is the same one [`bytes` vs `string`](#bytes-vs-string)
draws everywhere else. `\u` rejects a value that is not a character: a
surrogate half (`D800`–`DFFF`) or anything past `10FFFF` is an error rather
than a silent U+FFFD.

`saule fmt` keeps an escape wherever the character would otherwise be
invisible in source — a control character, a zero-width or bidi character —
and unescapes the ones that are perfectly readable, so `"\x41"` comes back as
`"A"`.

`saule fmt` leaves the choice alone. It reads the delimiter back out of the
source, so formatting never rewrites `'hello'` into `"hello"` — in a string
literal, a pattern, a table key or an import path.

#### Multi-line Strings

Text of several lines — help text, a template, SQL, shader source, test
input — is written between `[[` and `]]`, as in Lua:

```luau
local help: string = [[
usage: tool [options] <file>
  -o <path>   write the result to <path>
  -v          say what is being done
]]
```

It is an ordinary `string`, and the text between the brackets is taken as
written:

- **No escapes.** `[[C:\new\table]]` is those twelve characters, backslashes
  and all, and a `"` or a `'` needs nothing either.
- **A line break straight after `[[` is dropped**, so the text can start on
  the next line, as above. `help` starts with `usage`, and ends with the line
  break before `]]`.
- **Every line break is a `\n`**, whether the file was saved with `\n` or
  `\r\n`, so a checkout on Windows holds the same string.

The text ends at the first `]]`. To hold one, put the same number of `=`
between both pairs of brackets: `[==[ … ]==]` ends only at `]==]`.

```luau
local nested: string = [==[a table of tables: t[i[1]]]==]
```

Block comments take levels the same way: `--[[ … ]]` ends at the first `]]`,
and `--[==[ … ]==]` only at `]==]`, so code holding a `]]` can be commented
out whole.

`saule fmt` prints the literal exactly as it was written, indentation inside
included. As a key or an index, put a space after the `[`, since `[[[`
would open a string: `t[ [[key]] ]`.

### String Interpolation

`${…}` inside a `"…"` or `'…'` string puts a value there:

```luau
local name: string = "Ada"
local hp: integer = 42
println("${name} has ${hp} HP")          -- Ada has 42 HP
println('${name} is ${hp >= 40} ready')  -- Ada is true ready
```

What is inside is any expression, written as it would be anywhere else:
`${self.name}`, `${items[i]!}`, `${a + b}`, `${String.upper(s)}`,
`${nick ?? "none"}`. It is evaluated when the string is, once, left to right.

**What may go in** is what `..` takes: a `string`, an `integer`, a `float`, a
`boolean`, or a class that implements [`OpToString`](#operator-overloading),
which shows through its `toString`. Anything else is a compile error: a table,
an enum or a function has no single way to be shown, so turn it into text
first. A name that may be `nil` is refused as it is by `..`; test it first, or
give a fallback with `??`.

**A format** goes after a `:`. It is [`String.format`](./DOCS.md#string)'s
specifier without the `%`, and gives the same text:

```luau
local price: float = 3.14159
println("${price:.2f}")       -- 3.14
println("[${hp:05d}]")        -- [00042]
println("[${name:-6s}|]")     -- [Ada   |]
println("${255:x}")           -- ff
```

Flags (`-`, `+`, `0`, a space, `#`), a width, and `.` with a precision come
before one letter: `d`, `i`, `x`, `X`, `o` or `c` for an `integer`; `f`, `e`
or `g` for an `integer` or a `float`; `s` for anything `${…}` takes. The
format is checked against the value's type when the program is checked, so
`${ratio:d}` on a `float` is a compile error, not a surprise at run time:
write `${(ratio as integer):d}`, or `${ratio:.0f}`.

A `:` inside brackets belongs to the expression, so `${f(name: x)}` and
`${t["a:b"]}` need nothing special. Only one outside every bracket starts a
format.

**A literal `${`** is written `\${`. A `$` not followed by `{` is just a
`$`, and a `[[ … ]]` string never interpolates: it is taken as written, `${`
included.

```luau
println("costs $5")           -- costs $5
println("\${name}")           -- ${name}
```

`saule fmt` prints an interpolated string exactly as it was written. A
string with `${…}` cannot be a `match` pattern or an `import` path, which are
fixed before the program runs.

### Integer Division

`/` on two integers is **integer division** (Lua / C semantics) — the result is the truncated quotient, never a float:

```luau
local q: integer = 7 / 2     -- 3 (truncated, not 3.5)
local r: integer = 7 % 2     -- 1
```

For the real-number quotient, convert one operand first:

```luau
local q: float = (7 as float) / 2.0    -- 3.5
```

Because mixing kinds is a compile error, `7 / 2.0` won't silently produce `3.5` — the checker rejects it and forces an explicit `7 as float` (or `2.0 as integer`) so the intent is visible at the call site.

Dividing by zero is a runtime error for both `/` and `%`, not a `nan` or an `inf`:

```luau
local q: integer = 7 / 0     -- ERROR: division by zero
```

### Integer Overflow

`integer` is a signed 64-bit value, spanning `-9223372036854775808` to `9223372036854775807`. Arithmetic that leaves that range **wraps around** rather than trapping — the same rule Lua 5.4 uses:

```luau
local big: integer = 9223372036854775807
println(big + 1)             -- -9223372036854775808, not an error
```

This is the one place Saule does not catch a numeric mistake. It is a deliberate trade — a check on every add costs more than it saves for a language used at this scale — but it means a counter or an accumulator that could plausibly reach 2⁶³ needs its own bound. Use `float` when a value's magnitude is genuinely unbounded and precision matters more than exactness.

### Exponentiation

`^` raises a number to a power. It binds tighter than every other arithmetic operator — tighter than unary minus, too — and is right-associative:

```luau
local squared: integer = 5 ^ 2      -- 25
local tower: integer = 2 ^ 3 ^ 2    -- 512, i.e. 2 ^ (3 ^ 2)
local neg: integer = -2 ^ 2         -- -4, i.e. -(2 ^ 2)
local root: float = 2.0 ^ 0.5       -- 1.4142135623730951
```

Like `/`, `^` follows the type of its operands rather than promoting: `integer ^ integer` stays an `integer`. A negative exponent has no integer answer, so it is an error — convert first to get one:

```luau
local half: float = 2.0 ^ -1.0      -- 0.5
local bad: integer = 2 ^ -1         -- ERROR: negative exponent on integers
```

### Bitwise Operators

Six operators work on the bits of an `integer`, spelled as in Lua 5.3:

| Operator | Meaning                       |
| -------- | ----------------------------- |
| `a & b`  | and                           |
| `a \| b` | or                            |
| `a ~ b`  | xor                           |
| `~a`     | complement (one's complement) |
| `a << b` | left shift                    |
| `a >> b` | right shift                   |

`~` carries xor because `^` is already exponentiation — the same trade Lua 5.3 made. It is unary complement in prefix position and binary xor in infix position, told apart by where it appears, exactly as `-` already is.

```luau
local flags: integer = 0b1100 | 0b0011   -- 15
local common: integer = 0b1100 & 0b1010  -- 8
local toggled: integer = 0b1100 ~ 0b1010 -- 6
local inverted: integer = ~0             -- -1
local doubled: integer = 1 << 4          -- 16
local halved: integer = 255 >> 4         -- 15
```

**Integers only.** Unlike Lua 5.3, a `float` is rejected rather than converted when it happens to have no fractional part — Saule never mixes the two numeric kinds implicitly, and this is not the place to start:

```luau
local f: float = 6.0
local bad: integer = f & 1               -- ERROR: `&` expects `integer`
local ok: integer = (f as integer) & 1   -- 0
```

**Shifts fill with zeros in both directions**, which is Lua's rule and means `>>` is a _logical_ shift, not an arithmetic one — the sign bit is not replicated. A negative shift count shifts the other way, and shifting by 64 or more shifts every bit out:

```luau
local logical: integer = -1 >> 63        -- 1, not -1
local flipped: integer = 16 >> -2        -- 64 — negative count reverses
local gone: integer = 1 << 64            -- 0
```

**Precedence follows Lua**: `|` is loosest, then `~`, then `&`, then the shifts, and all of them bind looser than `..`, `+` and `*` but tighter than any comparison. So the mask-test idiom needs no parentheses:

```luau
local flags: integer = 0b0110

if flags & 0b0100 != 0 then              -- (flags & 0b0100) != 0
    println("bit set")                   -- bit set
end
```

**Compound assignment** exists for four of the five: `&=`, `|=`, `<<=`, `>>=`.

```luau
local bits: integer = 0b0001
bits |= 0b0100                           -- 5
bits <<= 2                               -- 20
```

There is deliberately no `~=`. That spelling is how Lua writes "not equal", which Saule spells `!=`; reading it as xor-assignment would turn a habitual `if a ~= b then` into a silent mutation, so `~=` is left as a syntax error instead. Write `a = a ~ b`.

Classes can overload all six through `OpBAnd`, `OpBOr`, `OpBXor`, `OpShl`, `OpShr` and `OpBNot` — see [Operator Overloading](#operator-overloading).

### `nil` Is a Value, Not a Binding Type

`nil` exists only as the **value** that inhabits a nullable slot. Writing `: nil` as a binding type is rejected so the meaning of the type system stays "every variable has a real type, and `?` says whether it can be empty":

```luau
local nothing: nil = nil       -- ERROR: `nil` is not a valid binding type
local pending: string? = nil   -- ok — `string?` means "string or nil"
```

`nil` is still legal as a **value** (`return nil`, `x = nil`, `match v case nil then …`) and as the conventional `-> nil` return type meaning "this function returns nothing".

### Function types

A function value's type is its **signature**: the types it is called with and the type it hands back. There is no bare `function` type — a slot that holds a callable has to say which calls are legal against it.

```luau
fn advance(dt: float) -> nil
  println("tick " .. dt)
end

local onTick: fn(float) -> nil = advance

local compare: fn(integer, integer) -> boolean = (a, b) => a < b

onTick(0.5)                  -- tick 0.5
println(compare(1, 2))       -- true
```

The parts are the same ones a declaration writes: a parenthesised parameter-type list, then `->` and the return type. `-> nil` is the "returns nothing" spelling. Nullability wraps the whole type, so an optional callback needs parentheses — `(fn(string) -> nil)?`, not `fn(string) -> nil?`, which is a callback returning a nullable `nil`.

```luau
class TextField
  -- Optional callbacks: absent until the caller supplies one.
  onSubmitted: (fn(string) -> nil)?
  onChanged: (fn(string) -> nil)?
end
```

The payoff is that anonymous functions assigned into such a slot are checked against it — arity, parameter types, and return type — instead of being accepted on the grounds that they are _some_ function:

```luau
class TextField
  onChanged: fn(string) -> nil = text => println(text)
end

local field: TextField = TextField()

-- The slot's type is the contract, so this is rejected:
--   field.onChanged = fn(count: integer)   -- ERROR: expected fn(string) -> nil
--     println(count)
--   end
```

It also means the parameters of a lambda written into a typed slot don't need annotations. The signature supplies them, and the body is checked with the real types:

```luau
class TextField
  onChanged: fn(string) -> nil = text => println(text)
end

local field: TextField = TextField()

-- `text` is a `string`, taken from the slot's own type.
field.onChanged = text => println(String.upper(text))
field.onChanged("saule")                        -- SAULE
```

An earlier version of the language accepted a bare `function` annotation. It carried no arity and no parameter types, so every lambda fit every slot and the mistake surfaced at the call — or, for a callback stored now and invoked later, not at all. Widen deliberately with `any` if a slot really does accept anything.

### Type aliases

`type Name = T` gives a type one more name. It is for the types that are long to write and get written often — a callback's signature, a nested table — so that they are spelled once and read by name everywhere else:

```luau
type Handler = fn(string) -> nil
type Scores = table<string, integer>
type Board = table<table<string?>>

fn each(names: table<string>, handler: Handler)
  for name in names do
    handler(name)
  end
end

local scores: Scores = {ann: 3, bob: 5}
each({"ann", "bob"}, fn(name: string) -> nil
  println(name .. " " .. (scores[name] ?? 0))
end)
```

An alias is **transparent**: `Handler` and `fn(string) -> nil` are the same type in both directions, everywhere. Nothing new is declared — no conversion, no cast, and nothing at all when the program runs. Two aliases of one type are that one type:

```luau
type Metres = float
type Seconds = float

local distance: Metres = 3.0
local time: Seconds = distance      -- fine: both are `float`
local plain: float = time
```

That is the difference from a class. To make `Metres` and `Seconds` _refuse_ each other, wrap the value in a class; an alias only names.

An alias can stand anywhere a type can: an annotation, a parameter, a field, a result, between `<` and `>`, after `as` and `is`, in a `catch`.

**Parameters.** An alias takes type parameters of its own, and each use supplies them:

```luau
type Pair<A, B> = table<A, B>
type Maybe<T> = T?
type Check<T> = fn(T) -> boolean

fn find<T>(items: table<T>, want: Check<T>) -> Maybe<T>
  for item in items do
    if want(item) then
      return item
    end
  end
  return nil
end

local ages: Pair<string, integer> = {ann: 31}
local long: Maybe<string> = find({"sun", "moon"}, fn(w: string) -> boolean
  return #w > 3
end)
println(long)                       -- moon
```

A use gives exactly as many types as the alias declares. The parameters take no bounds: an alias declares nothing an argument could fail to be, so a bound belongs on the function or class the alias is used in.

**Built from each other, in any order.** Like functions and classes, a module's aliases are all in scope from its first line:

```luau
type Board = table<Row>             -- `Row` is declared below
type Row = table<Cell>
type Cell = string?
```

What an alias cannot do is contain itself. It is replaced by the type on its right wherever it is written, so `type Json = table<string, Json>` would never finish being written out. A type that refers to itself has to be a `class` or an `enum`, which exist at run time and can point at themselves.

**Across files.** `export type` publishes an alias like any other declaration, and it is imported the same way — by name, renamed with `as`, through a wildcard, or passed on by a re-export:

```luau
-- events.sau
export class Event
  name: string = ""
end

type Handler = fn(Event) -> nil     -- private to this file
export type Listener = Handler

export class Bus
  fn on(name: string, handler: Handler) -> nil
  end
end
```

```luau
-- main.sau
from events import Bus, Event, Listener

local greet: Listener = fn(e: Event) -> nil
  println("got " .. e.name)
end
Bus().on("tap", greet)
```

An alias is written out _in the module that declares it_. `Bus.on` takes a `Handler`, a name only `events.sau` knows; `main.sau` is checked against what it stands for, and may have a `Handler` of its own that means something else.

The rules, briefly:

- Aliases are declared at the **top level** of a module, not inside a function or a block.
- A module's classes, interfaces, enums and aliases share one set of names; an alias cannot take the name of another of them, nor of a built-in type.
- An alias is **not a value**. `type Position = Point` lets `Position` annotate, but `Position()` does not construct — `Point()` does.
- Inside `class Map<Key, Value>`, `Key` is the class's type parameter, whatever alias shares its name.
- Types and values are different kinds of name: a local or a parameter may be called the same as an alias.

### Casting

`as` converts between them, explicitly:

```luau
local health: integer = 100
local dmg: float = 10.5

local result: integer = health - (dmg as integer)   -- dmg truncated to 10
local precise: float = (health as float) - dmg      -- health promoted to 100.0
```

The pairs `as` converts, and nothing else:

| Cast                                                 | Result                | Rule                                                                                         |
| ---------------------------------------------------- | --------------------- | -------------------------------------------------------------------------------------------- |
| `float as integer`                                   | `integer`             | truncates toward zero, no rounding                                                           |
| `integer as float`                                   | `float`               | always safe, no precision loss                                                               |
| `integer` / `float` / `byte` / `boolean` `as string` | `string`              | the text `tostring` gives                                                                    |
| `string as integer` / `as float`                     | `integer?` / `float?` | parses; `nil` when the text is not a number                                                  |
| `integer` / `float` `as byte`                        | `byte?`               | range-checks `0..=255`; `nil` outside it, never a wrap or a clamp. A `float` truncates first |
| `byte as integer` / `as float`                       | `integer` / `float`   | always safe — a `byte` already is an `integer`                                               |

Two rules keep a cast from ever being decoration:

- **A cast to the type the value already has is an error**, not a no-op.
  `n as integer` on an `integer` does nothing, so the compiler says so.
- **A pair not in the table is an error too.** There is no `integer as
boolean`: which of `0` and `""` counts as false is a convention, not a
  fact, so the language requires the one that is meant to be written out.

A cast off a nullable value converts the payload and passes `nil` through,
so `maybeFloat as integer` is `integer?` — nil in, nil out.

### Escaping `any` with `as`

The same keyword does a second job, and which one it is depends on what is
on the left. On a value whose type is known it converts, as above. On an
`any` there is nothing to convert _from_, so it **tests** instead.

`any` is the one type the checker cannot see through, so it is the one type
that needs a way out. `x as T` there is a **checked** cast: it tests the
value at runtime and evaluates to `T?` — the value when it really is a `T`,
and `nil` when it isn't.

```luau
fn describe(y: any) -> string
    local n = y as integer
    if n != nil then
        return "int " .. n
    end
    return "str " .. (y as string ?? "?")
end
```

Because the result is nullable, the failure case cannot be ignored — combine
it with `??` for a fallback or `!` to turn it back into a throw:

```luau
local value: any = 42

local n: integer = value as integer ?? 0     -- default on mismatch
local m: integer = (value as integer)!       -- fails loudly on mismatch

println(n)                                   -- 42
println(m)                                   -- 42
```

This is what makes `any` **sound**: a value annotated `integer` really is an
integer at runtime, because the only path from `any` to `integer` goes
through a test.

- `as` binds tighter than every binary operator, so `y as integer ?? 0`
  reads as `(y as integer) ?? 0`.
- Class casts respect inheritance — a `Dog` satisfies `as Animal`.
- `table<T>` is checked **elementwise**, so the element type is honest. That
  is O(n); an empty table satisfies any element type.
- The two readings never blur into each other. A `3.9` that arrives inside
  an `any` is **not** an integer, and `x as integer` says `nil` rather than
  silently truncating it — the truncation is what happens on casting a
  value the checker already knows is a `float`.
- Every cast is explicit — Saule **never** converts on its own.

```luau
local x: float = 7.9
print(x as integer)          -- 7, not 8: truncation, not rounding

local boxed: any = 7.9
print(boxed as integer ?? -1)   -- -1: a float is not an integer
```

### Testing a type with `is`

`v is T` asks what a value is when the program runs, and answers a `boolean`:

```luau
fn describe(v: any) -> string
  if v is integer then
    return "integer " .. (v + 1)
  elseif v is string then
    return "string of " .. #v
  elseif v is table<integer> then
    return #v .. " integers"
  end
  return "something else"
end

println(describe(41))               -- integer 42
println(describe("sun"))            -- string of 3
println(describe({1, 2, 3}))        -- 3 integers
```

Where the test held, the value **is** that type. The checker narrows a local inside the branch the test guards, so `v + 1` above is integer arithmetic and `#v` is a string's length — no cast, no `!`.

It is the same test the checked `as` makes ([above](#escaping-any-with-as)), kept as its answer instead of as the value. Use `as` to get a `T?` back in one expression; use `is` to branch.

**Classes follow the hierarchy.** An instance is its own class, every class above it, and every interface any of them implements:

```luau
interface Named
  fn name() -> string
end

class Entity
  id: integer = 0
end

class Person extends Entity implements Named
  fn name() -> string
    return "Ann"
  end
end

local person: Entity = Person()

println(person is Person)           -- true
println(person is Entity)           -- true: its parent class
println(person is Named)            -- true: an interface it implements

if person is Person then
  println(person.name())            -- `person` is a `Person` here
end
```

A test against a wider type takes nothing away: a `Person` that `is Entity` is still a `Person` inside the branch.

**`is not`** is the negation, and narrows the other way round — past a guard, the value has the type:

```luau
fn length(v: any) -> integer
  if v is not string then
    return -1
  end
  return #v                         -- a string from here on
end
```

`not` on its own binds tighter than `is`, as it does than `==`: `not v is string` is `(not v) is string`. Write `v is not string`, or `not (v is string)`.

What can stand after `is`:

| Test                                                  | True when                                                                                 |
| ----------------------------------------------------- | ----------------------------------------------------------------------------------------- |
| `v is integer`, `float`, `string`, `boolean`, `bytes` | the value is exactly that; `1` is not a `float` and `"1"` is not an `integer`             |
| `v is table`                                          | it is any table                                                                           |
| `v is table<T>`, `table<K, V>`                        | every entry fits — checked **elementwise**, so it is O(n); an empty table fits any        |
| `v is SomeClass`                                      | it is an instance of that class or of a subclass                                          |
| `v is SomeInterface`                                  | its class, or one above it, implements the interface                                      |
| `v is SomeEnum`                                       | it is a variant of that enum                                                              |
| `v is fn(A) -> R`                                     | it can be called; the signature is the checker's to hold and is not recorded on the value |
| `v is T?`                                             | it is a `T`, or nil                                                                       |
| `v is any`                                            | always                                                                                    |

And what cannot:

- **`nil`.** It is a value, not a type: compare with `v == nil`, or test `v is T?` for "a `T` or nothing".
- **A type parameter.** `v is T` inside `fn f<T>` has nothing to test against — type parameters are erased.
- **A test that can only say no.** `count is string` with `count: integer` is a mistake, not a question, and the compiler says so. Two classes are told apart this way only when neither is an ancestor of the other.

`is` sits with the comparisons: looser than arithmetic, `..` and `??`, tighter than `==`, `and` and `or`. So `a + b is integer` tests the sum, and `v is string and #v > 0` is two conditions — the second already sees `v` as a string.

For the _name_ of a value's type as text — in a message, or to ask whether two values are the same kind of thing — there is [`typeof(v)`](./DOCS.md#prelude-always-in-scope).

### `bytes` vs `string`

A `string` is text. It is always valid UTF-8, `String.len` counts codepoints,
and `String.sub` slices on codepoint boundaries. That is what application code
wants, and it is why `String.char(0x80)` gives the two-byte UTF-8 encoding
of U+0080 rather than the single byte `0x80`.

A `bytes` is everything else: an image, a digest, a compressed blob, a frame off
a socket. It promises no encoding, `#b` counts bytes, and `Bytes.sub` slices on
byte boundaries.

Lua makes one type do both jobs — a Lua string is a counted byte array, with the
`utf8` library layered on top. That is why `#s` in Lua is a byte count and
`s:sub(1, 1)` can cut a character in half. Saule splits them so the typechecker
can keep them apart:

```luau
local text: string = "saulė"
local raw: bytes = Bytes.fromString(text)

println(String.len(text))   -- 5 codepoints
println(#raw)               -- 6 bytes

-- Neither of these compiles, which is the point of keeping them apart:
--   local oops: string = raw    -- ERROR: cannot assign `bytes` to `string`
--   println(String.len(raw))    -- ERROR: expects `string`, got `bytes`
```

Nothing converts between them implicitly, and `as` is not a way across
either — there is no `bytes as string`, for the same reason there is no
`integer as boolean`: the interesting case (a buffer that is not UTF-8) has no
answer a cast could give. The conversion is a function call, and its type says
so. `Bytes.fromString` always succeeds, since every Saule string is already
valid UTF-8; `Bytes.toString` returns `string?`, because not every buffer is
text and substituting replacement characters would hide that.

`bytes` also stays out of two places a `string` is welcome: `..` does not accept
one (concatenation builds text, so use `Bytes.concat`, and `print` shows
`<bytes len=N>`), and it cannot be a table key — key by `Bytes.toHex(b)`
instead. Equality is by contents, and a `bytes` is never equal to a `string`.

Files follow the same split: `f.read()` hands back a `string` and
`f.readBytes()` a `bytes`, with `f.write` / `f.writeBytes` to match. See
[`Bytes`](./DOCS.md#bytes) for the full module.

### The `byte` type

`byte` is an `integer` restricted to `0..=255` — the type of one element of a
`bytes`. It is the same value at run time; what the type adds is that nothing
out of range can ever be in one.

The two directions are deliberately not symmetric:

```luau
local b: byte = 200                  -- a literal in range: no cast needed
local n: integer = b                 -- widening is free; a byte *is* an integer

fn readLength() -> integer
    return 300
end

local computed: integer = readLength()
local narrowed: byte? = computed as byte   -- checked: nil when out of range
local oops: byte = computed          -- ERROR: needs `as byte`
```

Widening costs nothing because a `byte` already is an `integer`. Narrowing is
the direction that can fail, so it goes through `as byte`, which yields
`byte?` — `nil` for anything outside the range, rather than a wrap or a clamp
that would silently corrupt the value. A `float` truncates toward zero first
and then has to fit.

A literal needs no cast because its range is visible where it is written, so
`local b: byte = 200` is fine and `local b: byte = 300` is a compile error at
the literal. A _computed_ integer always needs the cast: nothing at the type
level can know what it holds.

**Arithmetic widens to `integer`.** `200 + 100` is 300, which is not a byte, so
a result that stayed `byte` would be a lie:

```luau
local b: byte = 0x7f

local sum: integer = b + 100         -- integer, not byte
local masked: integer = b & 0x0f     -- bit patterns work; a byte has them

println(sum)                         -- 227
println(masked)                      -- 15
```

That makes the overflow visible in the type instead of hidden in a wrap, and
narrowing back is the `as byte` that checks.

Where it shows up: `Bytes.byte(b, i)` returns `byte?`, so a byte read out of a
buffer needs no re-checking, and `Bytes.of(...byte)` takes them — so
`Bytes.of(0x89, 0x50)` is checked where it is written, and `Bytes.of(300)` is
a compile error rather than a runtime one. `Bytes.toArray` / `Bytes.fromArray` convert
between a `bytes` and a `byte[]` when a loop over elements is what is wanted —
two functions rather than an implicit conversion, because the representations
cost very differently: a `bytes` is one byte per byte, a `byte[]` a boxed
value per byte. Reach for `bytes` to hold or move bytes, `byte[]` only to work
through them one at a time.

### Reserved: `userdata` and `thread`

Lua has these and Saule keeps the names reserved, but **neither is implemented yet**. The typechecker will accept `local h: userdata` as an annotation and then nothing in the language can produce a value to satisfy it — there is no literal, no constructor, and no standard-library function returning either. Don't reach for them:

- `userdata` — raw memory for native integrations. Native packages currently exchange values through `table` and the native SDK's own types instead.
- `thread` — in Lua this is the type of a coroutine. Saule's coroutines are typed instead, as `Coroutine<T>` — see [Coroutines](#coroutines). The name stays reserved for operating-system threads, which Saule does not have.

They are listed here so the omission is visible rather than surprising.

---

## Variables

Saule follows Lua's scoping model with one deliberate departure: `local` makes a binding **lexically scoped** (visible only inside the block / function / file where it was declared), and there are no implicit globals — assigning to a name that was never declared is an error, not a new binding. To publish a name beyond its file, declare it with `export`. The type annotation is optional in either form — when omitted, the type is inferred from the initializer.

### Local (Recommended)

`local` is the workhorse — same lifetime as the surrounding block, no leak into the rest of the program:

```luau
local name: string = "Arthur"
local health: integer = 100
local speed: float = 1.5
local alive: boolean = true
```

### Module Variables

`export name: T = value` declares a variable at module scope — the file-level counterpart of a class's public field. It is visible to every function in the file and importable by name from other modules:

```luau
-- config.sau
export appName: string = "MyGame"
export version = 1                  -- inferred integer

export fn showHeader()
    print(appName .. " v" .. version)   -- visible file-wide
end
```

```luau
-- main.sau
from "config" import appName, showHeader

class Main
    static fn main()
        showHeader()                -- MyGame v1
        println(appName)            -- MyGame
    end
end
```

Module variables are mutable, and every write is checked against the declared type:

```luau
export version: integer = 1

version = version + 1        -- ok
version = "two"              -- ERROR: `string` into `integer`
```

Use them sparingly — mutable state reachable from anywhere is the usual source of "where did this value come from?" bugs. A name with no `export` stays private to its file; write those as ordinary `local`s.

There is no implicit-global form. Assigning to a name that was never declared is an error, so a misspelled target is reported instead of silently creating a second variable:

```luau
apName = "MyGame"            -- ERROR: cannot assign to undeclared variable
```

### Constants

`const` declares a name that is never assigned again. It takes its value where it is declared, and every later write is a compile error, wherever it is written: a function declared above it, a closure that captured it, a `+=`:

```luau
const MAX_PLAYERS: integer = 8
const GREETING = "hello"            -- inferred string

MAX_PLAYERS = 9                     -- ERROR: cannot assign to constant `MAX_PLAYERS`
GREETING ..= "!"                    -- ERROR: the same
const LIMIT: integer                -- ERROR: constant `LIMIT` has no value
```

Only the binding is fixed, not the value it holds — a table or an instance behind a constant can still change, as with `const` in JavaScript or `final` in Java:

```luau
const players: table<string> = {}
Table.insert(players, "ana")        -- ok: the table changes, the name does not
players = {}                        -- ERROR
```

A constant is scoped like a `local`, so a `local`, a parameter or a loop variable of the same name in an inner scope is a new binding that shadows it. At the top of a file, where each name is one module slot, a constant's name cannot be declared a second time. `export const` publishes one, and it stays constant in every module that imports it:

```luau
-- limits.sau
export const MAX: integer = 8
```

```luau
-- main.sau
from "limits" import MAX
MAX = 0                             -- ERROR: cannot assign to constant `MAX`
```

Each `const` declares one name; `const a, b = 1, 2` is two lines. Fields can be constant too — see [Constant Fields](#constant-fields).

In the REPL, a constant stays constant in every later turn; declaring the name again in a later turn replaces it, as it replaces any earlier declaration there.

### Inferred Type

When the right-hand side is unambiguous, drop the `: T`:

```luau
local name = "Arthur"        -- inferred string
local health = 100           -- inferred integer
local speed = 1.5            -- inferred float
local alive = true           -- inferred boolean
```

The explicit form is preferred for public APIs (function bodies, module-level constants, anything someone else will read); inferred bindings are fine for short-lived intermediates.

### Multiple Bindings

Declare and assign several names in one statement. Types can be mixed (each name carries its own optional annotation):

```luau
fn divmod(a: integer, b: integer) -> (integer, integer)
    return a / b, a % b
end

local x: integer, y: integer = 10, 20
local name, age = "Arthur", 36          -- both inferred
local q, r = divmod(17, 5)              -- unpack multi-return

println(x + y)                          -- 30
println(name .. " is " .. age)          -- Arthur is 36
println(q .. " remainder " .. r)        -- 3 remainder 2
```

### Nullable Without Initializer

A `local` declaration with no initializer is implicitly `nil`, so the type must be nullable:

```luau
local pending: string? = nil    -- ok
local pending: string?          -- ok, same thing
local pending: string           -- ERROR: `string` is never nil
```

The same applies to any name a multiple binding leaves without a value, and to a module variable:

```luau
local host: string, port: integer = "localhost"   -- ERROR: `port` is nil
```

```luau
export appName: string                            -- ERROR: never initialized
```

### Reassignment

`local` introduces the binding once; subsequent writes use plain `name = expr` (no `local`):

```luau
local hp: integer = 100
hp = hp - 25                    -- reassign the local
local hp: integer = 0           -- allowed: a second `local` shadows the first
print(hp)                       -- 0, the later binding
```

> Class **fields** are a separate thing — they live on instances or the class itself, not in the surrounding scope. They use `name: T = expr` for public and `local name: T = expr` for private. See [Classes → Access Modifiers](#access-modifiers).

### Compound Assignment

`target op= value` reads the target, applies `op`, and writes the result back.
There is one form per arithmetic operator, plus `..=` for concatenation and
`&=` `|=` `<<=` `>>=` for the bitwise ones:

```luau
local hp: integer = 100
hp -= 25                        -- same as `hp = hp - 25`
hp *= 2
hp %= 7

local scale: float = 1.0
scale /= 4.0

local label: string = "level "
label ..= "3"                   -- "level 3"

local charge: integer = 2
charge ^= 10                    -- 1024

local flags: integer = 0b0001
flags |= 0b0100                 -- 5
flags <<= 2                     -- 20
```

Bitwise xor is the one operator with no compound form: `~=` is how Lua spells
"not equal", so reading it as `a = a ~ b` would turn a habitual comparison into
a silent mutation. It is a syntax error instead — write `a = a ~ b`.

The right-hand side is a **full expression**, so it is combined before the
operator applies — `p *= 3 + 4` multiplies by 7, not by 3:

```luau
local p: integer = 2
p *= 3 + 4                      -- 14
```

Any assignable target works — locals, module variables, table elements,
instance fields, and statics:

```luau
local scores: table<integer> = {10, 20}
scores[2] += 5                  -- 25

class Counter
  n: integer
  static total: integer = 0

  fn init()
    self.n = 0
  end

  fn bump()
    self.n += 1
    Counter.total += 1
  end
end
```

The target is evaluated **exactly once**, so a side-effecting subscript or
receiver runs a single time — `queue[next()] += 1` calls `next()` once, not
twice.

Typing follows `target = target op value` exactly: the operator's own operand
rules apply, and the _result_ has to fit the target's declared type. Both of
these are compile errors:

```luau
local n: integer = 1
n /= 2.0                        -- ERROR: cannot mix integer and float
```

```luau
local n: integer = 1
n ..= "x"                       -- ERROR: `..` yields a string, `n` is an integer
```

Compound assignment is a **statement**, not an expression — `local x = (y += 1)`
does not parse. It also routes through operator overloads, so a class that
implements `OpAdd` supports `+=` with no extra work:

```luau
class Vec implements OpAdd<Vec, Vec>
    x: integer = 0
    y: integer = 0

    fn init(x: integer, y: integer)
        self.x = x
        self.y = y
    end

    fn add(other: Vec) -> Vec
        return Vec(self.x + other.x, self.y + other.y)
    end
end

local v: Vec = Vec(1, 2)
v += Vec(10, 20)                -- calls Vec.add
println(v.x .. "," .. v.y)      -- 11,22
```

There is deliberately no compound form for the comparison or logical operators:
`and=` / `or=` would have to answer whether the right-hand side is evaluated
when the operator short-circuits.

---

## Tables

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

```luau
local names: table<string> = {"alice", "bob"}          -- array of string
local same: table<integer, string> = names             -- identical type
local ages: table<string, integer> = {alice: 30}       -- string-keyed map
local nested: table<table<string>> = {names}           -- tables nest
```

### Array Suffixes

`T[]` is sugar for `table<integer, T>` — the integer-keyed array form, written
the way most languages write an array:

```luau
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

```luau
local grid: integer[][] = {{1, 2}, {3, 4}}
local same: integer[,] = grid               -- identical type
println(grid[2][1])                         -- 3
```

Suffixes apply left to right, which is what makes `?` read correctly beside
one:

```luau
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

```luau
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

```luau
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

```luau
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

```luau
local scores: table = {}
scores["arthur"] = 50
scores["merlin"] = 80
scores[1] = "first place"
```

### Lua-style Dotted Access

`t.foo` is equivalent to `t["foo"]` — both read and write, in any combination:

```luau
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

```luau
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

```luau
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

```luau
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

```luau
local t: table = {10, 20, 30, name: "tags"}
print(#t)    -- 3
```

### Removing Keys

Assigning `nil` clears a map entry's **value** but does not remove its
**key** — so JSON-style `{"x": null}` round-trips faithfully:

```luau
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

Use [`Table.removeKey(t, key)`](./DOCS.md#table)
when you want to remove the **key itself**, even if its value is already `nil`.
The function returns the previous value, or `nil` if the key was absent.
Continuing the example:

```luau
Table.removeKey(user, "draft")
print(#Table.keys(user))             -- 1: the key is gone
```

Unlike `Table.remove(t, i)`, which removes an array element by position and
shifts later elements down, `Table.removeKey` leaves the array part alone.
`Table.clear(t)` empties both parts.

### Iterating

`for v in t` walks the array part. `for k, v in t` walks both the array and map parts (key/value iteration). See [Loops](#loops) and the [Standard Library](./DOCS.md#table) for the full set of helpers (`Table.insert`, `Table.sort`, `Table.concat`, …).

---

## Functions

Functions are declared with `fn`, take typed parameters, and state what they return. Parameters may carry defaults, be passed by name, or be variadic.

### Basic Functions

```luau
fn add(a: integer, b: integer) -> integer
    return a + b
end

fn average(a: float, b: float) -> float
    return (a + b) / 2.0
end

fn greet(name: string) -> nil
    print("Hello, " .. name)
end
```

### Default Parameters

```luau
class Player
    name: string = ""
    health: integer = 0
    score: integer = 0

    fn init(name: string, health: integer, score: integer)
        self.name = name
        self.health = health
        self.score = score
    end
end

fn createPlayer(name: string, health: integer = 100, score: integer = 0) -> Player
    return Player(name, health, score)
end

local a: Player = createPlayer("Arthur")         -- health=100, score=0
local b: Player = createPlayer("Arthur", 50)     -- health=50

println(a.health)                                -- 100
println(b.health)                                -- 50, score=0
```

### Named Parameters

```luau
fn setupGame(width: integer, height: integer, title: string, fullscreen: boolean = false) -> nil
    -- ...
end

setupGame(width: 1920, height: 1080, title: "My Game", fullscreen: true)
```

### Multiple Return Values

```luau
fn minMax(items: table<integer>) -> (integer, integer)
    local min: integer = items[1]
    local max: integer = items[1]
    for val: integer in items do
        if val < min then min = val end
        if val > max then max = val end
    end
    return min, max
end

local min: integer, max: integer = minMax({3, 1, 7, 2, 9})
```

### Variadic Functions

```luau
fn sum(...values: integer) -> integer
    local total: integer = 0

    for v: integer in values do
        total = total + v
    end

    return total
end

print(sum(1, 2, 3, 4, 5))    -- 15
```

In the body, `values` is a `table<integer>` of what the call passed after the
fixed parameters, empty when it passed nothing. Each of those arguments is
checked as an `integer`: `sum(1, "2")` is a compile error.

#### Spreading a Table into a Call

`...xs` as the last argument of a call passes each element of `xs` as its own
argument. It is how a wrapper hands on what it was given:

```luau
fn log(level: string, ...parts: string)
    println("[" .. level .. "] " .. Table.concat(parts, " "))
end

fn warn(...parts: string)
    log("warn", ...parts)            -- [warn] disk almost full
end

warn("disk", "almost", "full")

local words: table<string> = {"a", "b"}
log("debug", "first", ...words)      -- [debug] first a b
```

A spread fills the callee's own `...` parameter and nothing else, so it comes
last, after every fixed argument, with no named argument or trailing block
beside it. Its table holds elements of the type that parameter takes, and may
not be `nil`. It works for every callee with a `...` parameter: a function, a
method, a `static fn`, a constructor's `init`, and the built-ins such as
`String.format` and `Math.max`.

How many elements a table holds is known only when the program runs, so a
spread cannot fill fixed parameters. `add(...pair)` against `fn add(a:
integer, b: integer)` is a compile error; pass `add(pair[1], pair[2])`. A
function *value* does not say in its type that it takes a `...`, so a spread
into one is refused too.

### Generic Functions

```luau
fn filter<T>(items: table<T>, predicate: fn(T) -> boolean) -> table<T>
    local result: table<T> = {}

    for item: T in items do
        if predicate(item) then
            result[#result + 1] = item
        end
    end

    return result
end

local nums: table<integer> = {1, 2, 3, 4, 5, 6}
local evens: table<integer> = filter<integer>(nums, x => x % 2 == 0)
```

Inside the body a type parameter is **rigid**: `T` stands for whatever the caller picked, so it matches only itself. Widening into `any` is free, but narrowing to a concrete type is a downcast and goes through the checked `as` — the same escape `any` uses:

```luau
fn onlyInts<T>(items: table<T>) -> table<integer>
    local result: table<integer> = {}

    for item: T in items do
        local n: integer = item          -- rejected: a `T` is not an `integer`
        local n: integer? = item as integer   -- checked at runtime, may be nil

        if n != nil then
            result[#result + 1] = n!
        end
    end

    return result
end
```

Two type parameters are independent for the same reason: nothing proves a `T` is a `U`. That holds across functions too — a `T` declared by the function being _called_ is not the `T` declared by the one being written, however alike they read.

Classes, interfaces and enums take type parameters the same way — see [Generic Classes](#generic-classes), [Generic Interfaces](#generic-interfaces) and [Generic Enums](#generic-enums).

### Bounds

A bare `<T>` says only "some type the caller picks", so there is nothing a body can _do_ with a `T` but move it around. A **bound** says what the parameter has:

```luau
interface Named
    fn name() -> string
end

fn describe<T: Named>(x: T) -> string
    return "<" .. x.name() .. ">"      -- `Named` promises `name`
end
```

The bound is checked in both directions, which is the whole point of writing one:

- **Inside the body**, a `T` has exactly the members its bound declares — `x.name()` above resolves against `Named`, and a typo or a method the interface does not declare is a compile error.
- **At every call site**, the type filling `T` has to satisfy the bound. `describe(5)` is rejected because `integer` has no `name`.

Without a bound, neither half is possible, so reading a member off an unconstrained parameter is refused outright:

```luau
fn show<T>(x: T) -> string
    return x.name()    -- ERROR: no member `name` on the unbounded type parameter `T`
end
```

A bound names an **interface** the type must implement or a **class** it must be, with its own type arguments where it has them. Operator interfaces are the ones that pay off most, because they are what makes arithmetic on a type parameter possible at all:

```luau
fn total<T: OpAdd<T, T>>(a: T, b: T) -> T
    return a + b                        -- `OpAdd<T, R>` puts the result last
end

fn larger<T: OpCompare<T>>(a: T, b: T) -> T
    if a > b then
        return a
    end
    return b
end
```

Classes, interfaces and enums take bounds on their own parameters too, and a method's bound nests inside its class's:

```luau
interface Named
    fn name() -> string
end

class Person implements Named
    local who: string
    fn init(who: string)
        self.who = who
    end
    fn name() -> string
        return self.who
    end
end

class Registry<T: Named>
    items: table<T> = {}

    fn names() -> string
        return String.join(", ", Iter.map(self.items, i => i.name()))
    end
end

local people: Registry<Person> = Registry<Person>()   -- ok: `Person` is `Named`
local wrong: Registry<integer> = Registry<integer>()  -- ERROR: `integer` does not satisfy `Named`
```

Two rules worth knowing. A parameter may be handed to another bounded parameter when its own bound implies the target's — all the caller knows about a `T` is its bound, so that is what has to be enough. And a bound is still _rigid_: `<T: Named>` does not make a `T` interchangeable with `Named`, it makes a `T` usable as one.

### Piping with `when(...):`

The `when(...)` keyword starts a **colon-based pipeline** ("Saule style"). It wraps a value, and every subsequent `:func(args)` calls `func` with the upstream value threaded in as the **first argument**:

```luau
fn pipe(s: string) -> string
    return s .. "world"
end

local result: string = when("Hello, "):pipe()
-- equivalent to:  pipe("Hello, ")
println(result)                 -- Hello, world
```

Each stage feeds its result into the next, so a chain reads top-to-bottom even though every step is an ordinary free-function call:

```luau
fn filter<T>(items: table<T>, keep: fn(T) -> boolean) -> table<T>
    return Iter.filter(items, keep)
end

fn map<T>(items: table<T>, f: fn(T) -> T) -> table<T>
    return Iter.map(items, f)
end

fn length_of<T>(items: table<T>) -> integer
    return #items
end

local size: integer = when({1, 2, 3, 4, 5, 6, 7, 8, 9, 10})
    :filter<integer>(x => x % 2 == 0)
    :map(x => x * x)
    :length_of()

println(size)                   -- 5
```

That's exactly the same as `length_of(map(filter<integer>({...}, x => x % 2 == 0), x => x * x))` — just easier to read.

#### Static type checking along the chain

The type of the upstream value must match the **first parameter** of the next stage, otherwise the typechecker rejects the chain at compile time:

```luau
fn to_str(n: integer) -> string
    return tostring(n)
end

fn square(n: integer) -> integer
    return n * n
end

local err = when(5):to_str():square()   -- ERROR: stage `square` expects `integer`, got `string`
```

Rules:

- The chain needs **at least one** `:stage()` after `when(...)` — a bare `when(x)` is a parse error so the keyword's purpose stays unambiguous.
- Stage targets are resolved as **free functions** in scope (locals, module variables, top-level `fn`). Class methods and lambdas aren't pipeable today.
- The piped value always becomes argument `#1`; declared defaults and the variadic tail still apply to the remaining parameters as usual.

---

## Lambdas and Closures

### Arrow Lambda

Single expression, most common form:

```luau
local double: fn(integer) -> integer = x => x * 2
local square: fn(integer) -> integer = x => x * x
local greet: fn(string) -> nil       = name => print("Hi " .. name)
local half: fn(float) -> float       = x => x / 2.0
```

A single parameter needs no parentheses. Wrap them when there are none, when
there are several, or when a parameter carries a type — and an explicit return
type may follow the list:

```luau
local now: fn() -> integer                  = () => 0
local add: fn(integer, integer) -> integer  = (a, b) => a + b
local scale: fn(float) -> float             = (x: float) -> float => x * 2.0
local pack: fn(integer) -> table<integer>   = (n: integer) -> table<integer> => {n}
```

### Full Lambda

Multi-line anonymous function:

```luau
local double: fn(integer) -> integer = fn(x)
    return x * 2
end
```

### Parameter Types Are Inferred

Lambda parameters may omit `: T`. The type comes from the function type the
lambda is being assigned to, so `x` below is a real `integer` inside the body
— using it as anything else is a compile error, not a silent `any`:

```luau
local double: fn(integer) -> integer = fn(x)
    return String.len(x)   -- ERROR: argument 1 of `String.len` expects `string`, got `integer`
end
```

The inferred type is a real one, not a silent `any` — passing `x` where a
`string` is wanted is rejected before the program runs. Not every misuse is
caught, though: `#x` and `x.field` on that same `integer` are **runtime**
errors rather than compile-time ones.

This works in all three lambda forms, and an explicit annotation still wins:

```luau
local add: fn(integer, integer) -> integer = (a, b) => a + b
local negate: fn(integer) -> integer       = x => -x
local shout: fn(string) -> string          = fn(s: string) return s .. "!" end
```

Top-level `fn` declarations are different — their parameters **must** be
typed. A declaration's signature is the contract its callers read, and there
is no target to infer it from.

### Functions as Parameters

```luau
fn map(items: table<integer>, transform: fn(integer) -> integer) -> table<integer>
    local result: table<integer> = {}
    for i: integer, val: integer in items do
        result[i] = transform(val)
    end
    return result
end

local nums: table<integer> = {1, 2, 3}
local doubled: table<integer> = map(nums, x => x * 2)
println(Table.concat(doubled, ","))     -- 2,4,6
```

### Functions as Return Values

```luau
fn multiplier(factor: integer) -> fn(integer) -> integer
    return x => x * factor
end

local triple: fn(integer) -> integer = multiplier(3)
print(triple(5))    -- 15
```

### Closures

Lambdas capture their surrounding scope:

```luau
fn makeCounter(start: integer = 0) -> fn() -> integer
    local count: integer = start

    return fn()
        count = count + 1
        return count
    end
end

local counter: fn() -> integer = makeCounter()
print(counter())    -- 1
print(counter())    -- 2
print(counter())    -- 3
```

### Trailing Blocks

When the last argument to a call is a function, it can be written after the
closing parenthesis as a `do ... end` block:

```luau
-- Stand-ins for whatever a UI library provides.
fn text(s: string)
    println(s)
end

fn button(label: string)
    println("[" .. label .. "]")
end

fn view(spacing: integer, body: fn() -> nil) -> nil
    println("open " .. spacing)
    body()
    println("close")
end

view(spacing: 10) do
    text("Hello")
    button("OK")
end
```

That is sugar, nothing more — it produces the same call as writing the lambda
out in full:

```luau
-- Stand-ins for whatever a UI library provides.
fn text(s: string)
    println(s)
end

fn button(label: string)
    println("[" .. label .. "]")
end

fn view(spacing: integer, body: fn() -> nil) -> nil
    body()
end

view(spacing: 10, fn()
    text("Hello")
    button("OK")
end)
```

Braces stay reserved for tables. A trailing block is code, so it is delimited
the way every other block in Saule is: a keyword opens it and `end` closes it.
`do` is the same keyword that introduces a loop body, and it means the same
thing here — a block of statements follows.

A plain name called with only a string, or with nothing, may leave out the
parentheses in front of its block. It is how tests are written:

```saule
describe "addition" do
    before do
        println("ready")
    end

    test "one and two make three" do
        expect(1 + 2).toBe(3)
    end
end
```

`test "x" do … end` is `test("x") do … end`, and `before do … end` is
`before() do … end`. Only a name may be called this way, never `a.b "x"`, and
only with `do` after it, so a loop header (`while running do`) is still a loop.

#### Parameters

A trailing block takes parameters and a return type in parentheses after `do`,
with the same rules as any other lambda — types are optional and inferred from
the callee's signature:

```luau
fn mapEach(items: table<integer>, transform: fn(integer) -> integer) -> table<integer>
    local out: table<integer> = {}
    for i, v in items do
        out[i] = transform(v)
    end
    return out
end

local doubled: table<integer> = mapEach({1, 2, 3}) do (n) -> integer
    return n * 2
end
```

`n` is a real `integer` inside the block, not an `any` — using it as anything
else is a compile error.

#### Which Parameter It Fills

A trailing block binds to the callee's **last function-typed parameter that no
other argument claimed**, wherever the arguments before it landed. This is also
what lets it follow named arguments, even though a normal positional argument
cannot:

```luau
-- Stand-ins for whatever a UI library provides.
fn text(s: string)
    println(s)
end

fn button(label: string)
    println("[" .. label .. "]")
end

fn view(spacing: integer, body: fn() -> nil) -> nil
    body()
end

view(spacing: 10) do    -- `spacing` is named, so the block fills `body`
    text("Hello")
end
```

Binding to the callback slot — rather than to the next unfilled one — is what
makes the form work with defaults in between:

```luau
-- Stand-ins for whatever a UI library provides.
fn text(s: string)
    println(s)
end

fn button(label: string)
    println("[" .. label .. "]")
end

fn panel(title: string, spacing: integer = 0, body: fn() -> nil) -> nil
    body()
end

panel(title: "Stats") do    -- block fills `body`; `spacing` takes its default
    text("Hello")
end

panel("Stats", 2) do        -- block still fills `body`; `spacing` is 2
    text("Hello")
end
```

The callback does not have to come last. A parameter that cannot hold a
function is skipped over, so a trailing `enabled: boolean` doesn't get in the
way:

```luau
fn showToast(message: string)
    println(message)
end

fn menuItem(label: string, onSelected: fn() -> nil, enabled: boolean = true) -> nil
    onSelected()
end

menuItem("Open") do         -- block fills `onSelected`; `enabled` defaults
    showToast("Open")
end
```

Only _free_ slots are candidates. If something else already filled the callback
parameter, the block falls through to the last parameter and the result is the type
error that was asked for rather than a silently misplaced argument — which is also
how supplying the callback _and_ a trailing block reads as a duplicate-argument
error:

```luau
fn showToast(message: string)
    println(message)
end

fn menuItem(label: string, onSelected: fn() -> nil, enabled: boolean = true) -> nil
    onSelected()
end

menuItem("Open", () => nil) do    -- ERROR: a function where `enabled` wants a boolean
    showToast("Open")
end
```

#### Blocks and Loop Headers

`while` and `for` end their header with `do`, so a `do` there always belongs to
the loop, never to a call in the condition:

```luau
class Queue
    left: integer = 2

    fn pop() -> boolean
        self.left = self.left - 1
        return self.left >= 0
    end
end

local queue: Queue = Queue()

while queue.pop() do    -- the loop's `do`, not a trailing block on `pop()`
    println("one item")
end
```

Parenthesise the call to put a trailing block inside a loop header:

```luau
local ticks: integer = 0

fn frame(body: fn() -> boolean) -> boolean
    ticks = ticks + 1
    return ticks < 3 and body()
end

-- Parenthesising re-enables the trailing block inside a loop header.
while (frame() do return true end) do
    println("frame " .. ticks)
end
```

Only a call can carry a trailing block. `view do ... end` is an error — write
`view() do ... end`.

A trailing block runs its statements; it does not collect the values on its
lines. A view held in a local is added the way the library adds one, such as
`show(bar)` in uikit, and `bar` alone on a line is an error, `this statement
does nothing`, rather than a view silently left out.

#### Why Blocks and Not Tables

A trailing block holds statements, so ordinary control flow works inside it.
That is the practical reason to reach for one instead of passing a table of
values:

```luau
class Player
    name: string = ""
    fn init(name: string)
        self.name = name
    end
end

fn row(label: string)
    println(label)
end

fn text(s: string)
    println(s)
end

fn panel(title: string, body: fn() -> nil) -> nil
    body()
end

local players: table<Player> = {Player("ada"), Player("alan")}
local debug: boolean = true
local fps: integer = 60

panel(title: "Stats") do
    for _, p in players do
        row(p.name)
    end
    if debug then
        text("fps: " .. fps)
    end
end
```

---

## Classes

### Declaring a Class

Each class lives in its own `.sau` file. Fields are declared at the top, followed by an `fn init` method (the constructor) and the rest of the methods.

```luau
export class Player
    local name: string
    local health: integer
    local speed: float

    static maxHealth: integer = 100

    fn init(name: string, health: integer, speed: float)
        self.name = name
        self.health = health
        self.speed = speed
    end

    fn greet()
        print("Hi, I am " .. self.name)
    end

    fn damage(amount: integer)
        self.health = self.health - amount
    end

    fn isAlive() -> boolean
        return self.health > 0
    end

    local fn secret()
        print("This is private")
    end

    static fn getMaxHealth() -> integer
        return maxHealth
    end
end
```

`fn init` is the **only** constructor — there is no `constructor` keyword.

### Instantiation

Call the class as if it were a function:

```luau
class Player
    name: string = ""
    health: integer = 0
    score: integer = 0

    fn init(name: string, health: integer, score: integer)
        self.name = name
        self.health = health
        self.score = score
    end

    fn greet()
        println("Hi, I am " .. self.name)
    end
end

local p: Player = Player("Arthur", 100, 5)

p.greet()                       -- Hi, I am Arthur
```

### Implicit `self`

Inside a method body, `self` is always in scope if it is a non `static` and in an **instance method** (and `init`), so `self` is the instance.

In addition, every class member — static fields, static methods, instance methods — is reachable by its **bare name** from inside any method of the same class. Local variables and parameters can shadow them, which is the wanted behaviour.

```luau
class Counter
    local count: integer = 0

    static local cap: integer = 10

    fn tick()
        if self.count >= cap then
            return
        end

        self.count = self.count + 1
        self.report()
    end

    fn report()
        print("Count is " .. self.count)
    end
end
```

### Access Modifiers

| Syntax                          | Access                       |
| ------------------------------- | ---------------------------- |
| `name: string`                  | public field                 |
| `local name: string`            | private field                |
| `fn method()`                   | public method                |
| `local fn method()`             | private method               |
| `static field: T = value`       | class-level, shared, public  |
| `static local field: T = value` | class-level, shared, private |

### Field Initialization

The rule for [locals](#nullable-without-initializer) holds for fields too: a non-nullable field is never allowed to start out `nil`. Every field must therefore get its value from one of three places — a default in the declaration, an assignment in `init`, or a `?` on its type:

```luau
class Player
    local name: string = "anon"     -- ok: default
    local level: integer            -- ok: `init` assigns it
    local clan: string?             -- ok: nullable, starts nil

    fn init(level: integer)
        self.level = level
    end
end
```

Leave all three off and the field is reported at compile time:

```luau
class Player
    local level: integer            -- ERROR: never initialized
end
```

That covers a class with no `init` at all (there is nowhere to assign the field) as well as an `init` that forgets one.

Static fields are stricter — nothing runs before the first read of a static, so `init` is not an option and the value has to be in the declaration:

```luau
class Board
    static local scores: table<integer> = {}    -- ok
    static local pending: table<integer>?       -- ok, starts nil
    static local totals: table<integer>         -- ERROR: never initialized
end
```

### Constant Fields

A field declared `const` is set by its default or by `self.field = ...` in its own class's `init`, and never after. `init` may set it on any path, and more than once; everywhere else a write is a compile error:

```luau
class Player
    const id: integer
    const tags: table<string> = {}
    static const maxHealth: integer = 100

    fn init(id: integer)
        self.id = id                -- ok: in `init`
    end

    fn rename(id: integer)
        self.id = id                -- ERROR: cannot assign to constant field `Player.id`
        Table.insert(self.tags, "renamed")  -- ok: only the field is constant
    end
end

local p = Player(1)
p.id = 2                            -- ERROR
Player.maxHealth = 50               -- ERROR: cannot assign to static constant
```

`const` combines with `static` and `local` in any order. A `static const` has no `init` to set it, so its value is in its declaration. Inside `init` the one write allowed is to `self`'s own field, directly — not from a lambda written there, which can run after the object is built, not on another object of the class, and not from a subclass's `init`, which runs after its parent's has set the field. A subclass may redeclare an inherited `const` field with a new default, but only as `const`: a redeclared field is the same field.

### Static Members

Static fields and methods belong to the class itself, not to instances. They are accessed via the class name from the outside, or by bare name (or `self.name` in a `static fn`) from inside:

```luau
class Player
    static maxHealth: integer = 100

    static fn getMaxHealth() -> integer
        return Player.maxHealth
    end
end

println(Player.maxHealth)       -- 100
println(Player.getMaxHealth())  -- 100
```

Static fields are shared across all instances. Modifying them affects the class globally:

```luau
class Player
    static maxHealth: integer = 100
end

Player.maxHealth = 200
println(Player.maxHealth)       -- 200
```

Only the word `static` makes a field shared. Every other field, public or
`local`, with a default or without, belongs to each instance: its default
runs at construction, and it is writable like any other field. Whether the
class has an `init` changes nothing about that.

```luau
class Counter
    n: integer = 0                  -- one per instance
    local built: integer = 0        -- private, and still one per instance
    static local total: integer = 0 -- one, shared by every Counter
end

local a: Counter = Counter()
local b: Counter = Counter()
a.n = 5                             -- ok; `b.n` is still 0
```

A class used as a small module keeps its shared state in `static local`
fields, reachable by bare name from its static methods:

```luau
class Person
    name: string = ""

    fn init(name: string)
        self.name = name
    end

    fn introduce()
        println("I am " .. self.name)
    end
end

class Main
    static local lauris: Person = Person("Laurynas")

    static fn main()
        lauris.introduce()     -- `lauris` resolves via the class
    end
end

Main.main()                    -- I am Laurynas
```

Before 26.34, a class with **no** `fn init` promoted its private defaulted
fields to statics. Code that relied on that sharing needs `static local`.

### Inheritance

Use `extends` to inherit from another class. Call the parent's `init` with `self.super(...)` from inside `init`:

```luau
export class Entity
    name: string

    fn init(name: string)
        self.name = name
    end

    fn getName() -> string
        return self.name
    end
end

export class Player extends Entity
    local health: integer
    local speed: float

    fn init(name: string, health: integer, speed: float)
        self.super(name)

        self.health = health
        self.speed = speed
    end

    fn greet()
        print("Hi, I am " .. self.getName())
    end
end
```

Rules:

- A class can only extend **one** parent
- Private members from the parent are **not accessible** in the child
- Public and static members are inherited

### Overriding

Redeclaring an inherited method overrides it. The override has to be usable
everywhere the parent's version was, because a caller holding the parent type
cannot know which one it will get. The checker enforces:

- **Same parameter count and types.** Widening or renaming the shape of the
  call is a compile error.
- **A return type the parent's callers accept.** Narrowing is fine — an
  override may return a _subclass_ of what the parent declared. Returning
  something unrelated is a compile error.
- **Instance stays instance, static stays static.**

```luau
class Base
    fn get() -> integer
        return 1
    end
end

class Derived extends Base
    fn get() -> string        -- ERROR: the parent returns `integer`
        return "oops"
    end
end
```

`fn init` is exempt — constructors aren't dispatched through a parent
reference, so a subclass constructor may take whatever parameters it needs
and forward what the parent wants via `self.super(...)`.

Inside an instance method, use `self.super.method(...)` to call the nearest
ancestor's implementation of `method` on the same instance. This bypasses the
current override. Private ancestor methods are not accessible this way.

If a method wasn't meant to override anything, give it a different name.

### Generic Classes

A class takes type parameters after its name, and they are in scope for every field, method signature and body inside it:

```luau
class Box<T>
    value: T

    fn init(value: T)
        self.value = value
    end

    fn get() -> T
        return self.value
    end
end

local ints: Box<integer> = Box(5)
local n: integer = ints.get()       -- `T` is `integer` here

local words: Box<string> = Box("hi")
local s: string = words.get()       -- and `string` here
```

The argument is **inferred from the constructor** when it is not written, so `local b = Box(5)` gives a `Box<integer>` and `b.get() + 1` type-checks. Several parameters bind independently, each from the position it appears in:

```luau
class Pair<A, B>
    left: A
    right: B

    fn init(left: A, right: B)
        self.left = left
        self.right = right
    end

    fn first() -> A
        return self.left
    end
end

local p = Pair(7, "seven")          -- Pair<integer, string>
local n: integer = p.first()
```

Type arguments are **invariant**, the same rule [table elements](#element-types-are-invariant) follow and for the same reason: a `Box<string>` accepted into a `Box<integer>` slot would be an alias through which the wrong type could be written back.

```luau
class Box<T>
    local value: T
    fn init(value: T)
        self.value = value
    end
end

local b: Box<integer> = Box("no")   -- ERROR: Box<string> is not Box<integer>
```

```luau
class Box<T>
    local value: T
    fn init(value: T)
        self.value = value
    end
end

local c: Box<integer, string> = Box(1)  -- ERROR: `Box` expects 1 type argument
```

Naming the class **without** its arguments means "some instantiation, unknown which", and is accepted against any of them:

```luau
class Box<T>
    local value: T

    fn init(value: T)
        self.value = value
    end

    fn get() -> T
        return self.value
    end
end

local any: Box = Box(1)             -- ok
local back: Box<integer> = any      -- ok
println(back.get())                 -- 1
```

Like a function's, a class's type parameters are erased at runtime — they constrain the program, they don't reach it.

---

## Interfaces

Interfaces define a contract — method signatures only, no fields, no bodies.

### Declaring an Interface

```luau
interface Greetable
    fn greet() -> nil
end

interface Damageable
    fn damage(amount: integer) -> nil
    fn isAlive() -> boolean
end
```

### Implementing an Interface

A class can implement multiple interfaces:

```luau
class Entity
    local name: string

    fn init(name: string)
        self.name = name
    end

    fn getName() -> string
        return self.name
    end
end

interface Greetable
    fn greet() -> nil
end

interface Damageable
    fn damage(amount: integer) -> nil
    fn isAlive() -> boolean
end

class Player extends Entity implements Greetable, Damageable
    local health: integer

    fn init(name: string, health: integer)
        self.super(name)

        self.health = health
    end

    fn greet()
        println("Hi, I am " .. self.getName())
    end

    fn damage(amount: integer)
        self.health = self.health - amount
    end

    fn isAlive() -> boolean
        return self.health > 0
    end
end

local p: Player = Player("Arthur", 30)
p.greet()                       -- Hi, I am Arthur
p.damage(30)
println(p.isAlive())            -- false
```

### Interface Composition

Interfaces can extend other interfaces:

```luau
interface Damageable
    fn isAlive() -> boolean
    fn damage(amount: integer) -> nil
end

interface Combatant extends Damageable
    fn attack(target: Damageable) -> nil
end

-- A class implementing `Combatant` owes every method of both.
class Knight implements Combatant
    fn isAlive() -> boolean
        return true
    end

    fn damage(amount: integer)
        println("took " .. amount)
    end

    fn attack(target: Damageable)
        target.damage(5)
    end
end

Knight().attack(Knight())       -- took 5
```

### Interfaces as Types

This is the main power — use interfaces as parameter and variable types:

```luau
interface Damageable
    fn isAlive() -> boolean
    fn damage(amount: integer) -> nil
end

class Player implements Damageable
    name: string = ""
    health: integer = 0

    fn init(name: string, health: integer)
        self.name = name
        self.health = health
    end

    fn isAlive() -> boolean
        return self.health > 0
    end

    fn damage(amount: integer)
        self.health = self.health - amount
    end
end

fn processEntity(target: Damageable, amount: integer) -> nil
    if target.isAlive() then
        target.damage(amount)
    end
end

local p: Player = Player("Arthur", 100)
processEntity(p, 30)    -- works, Player implements Damageable
```

### Generic Interfaces

```luau
class Player
    name: string = ""

    fn init(name: string)
        self.name = name
    end

    fn getName() -> string
        return self.name
    end
end

interface Repository<T>
    fn save(item: T) -> nil
    fn findById(id: integer) -> T
    fn delete(id: integer) -> nil
end

class PlayerRepository implements Repository<Player>
    local items: table<Player>

    fn init()
        self.items = {}
    end

    fn save(item: Player)
        self.items[#self.items + 1] = item
    end

    fn findById(id: integer) -> Player
        return self.items[id]
    end

    fn delete(id: integer)
        self.items[id] = nil
    end
end
```

The argument is real, not decoration: `Repository<Player>` substitutes `Player` for `T` throughout, so the implementing class must declare `save(item: Player)` and `findById(id: integer) -> Player`. An interface used as a type carries its argument too — a `Repository<Player>` slot accepts nothing a `Repository<Item>` would fill.

### Custom Iterable

Any class implementing `Iterable<T>` works inside a `for-in` loop automatically. The contract is a single method `iter()` that returns a **step closure**: each call returns the next element, or `nil` to signal the end. The loop stops on the first `nil`.

```luau
class Player
    name: string = ""
    health: integer = 0

    fn init(name: string, health: integer)
        self.name = name
        self.health = health
    end

    fn getName() -> string
        return self.name
    end
end

class PlayerQueue implements Iterable<Player>
    local items: table<Player>

    fn init()
        self.items = {}
    end

    fn push(p: Player)
        self.items[#self.items + 1] = p
    end

    fn iter() -> fn() -> Player?
        local cursor: integer = 1

        return fn()
            if cursor > #self.items then
                return nil
            end

            local p: Player = self.items[cursor]
            cursor = cursor + 1
            return p
        end
    end
end

local queue: PlayerQueue = PlayerQueue()
queue.push(Player("Arthur", 100))
queue.push(Player("Merlin", 80))

for player: Player in queue do
    println(player.getName())   -- Arthur, then Merlin
end
```

For iteration that yields **pairs** (key + value, index + value, etc.), implement `Iterable2<K, V>` whose `iter()` returns a closure with two return values:

```luau
class Player
    name: string = ""
    health: integer = 0

    fn init(name: string, health: integer)
        self.name = name
        self.health = health
    end

    fn getName() -> string
        return self.name
    end

    fn isAlive() -> boolean
        return self.health > 0
    end

    fn damage(amount: integer)
        self.health = self.health - amount
    end
end

local playerMap: table<string, Player> = {}
playerMap["p1"] = Player("Arthur", 100)

for key: string, value: Player in playerMap do
    println(key .. " = " .. value.getName())   -- p1 = Arthur
end
```

The loop also accepts raw step closures and plain `table` values directly — `Iterable` is just the contract that makes user-defined classes look the same.

### Operator Overloading

`Iterable` isn't the only built-in contract. A family of `Op*` interfaces lets a class define what the operators mean for its own instances — Saule's answer to Lua's `__add`, `__sub`, `__concat`, … metamethods, with one interface per operator so a class opts into exactly what it can support.

| Interface        | Operator                  | Method                            |
| ---------------- | ------------------------- | --------------------------------- |
| `OpAdd<T, R>`    | `a + b`                   | `fn add(other: T) -> R`           |
| `OpSub<T, R>`    | `a - b`                   | `fn sub(other: T) -> R`           |
| `OpMul<T, R>`    | `a * b`                   | `fn mul(other: T) -> R`           |
| `OpDiv<T, R>`    | `a / b`                   | `fn div(other: T) -> R`           |
| `OpMod<T, R>`    | `a % b`                   | `fn mod(other: T) -> R`           |
| `OpPow<T, R>`    | `a ^ b`                   | `fn pow(other: T) -> R`           |
| `OpBAnd<T, R>`   | `a & b`                   | `fn band(other: T) -> R`          |
| `OpBOr<T, R>`    | `a \| b`                  | `fn bor(other: T) -> R`           |
| `OpBXor<T, R>`   | `a ~ b`                   | `fn bxor(other: T) -> R`          |
| `OpShl<T, R>`    | `a << b`                  | `fn shl(other: T) -> R`           |
| `OpShr<T, R>`    | `a >> b`                  | `fn shr(other: T) -> R`           |
| `OpNeg<R>`       | `-a`                      | `fn neg() -> R`                   |
| `OpBNot<R>`      | `~a`                      | `fn bnot() -> R`                  |
| `OpLen`          | `#a`                      | `fn len() -> integer`             |
| `OpConcat<T, R>` | `a .. b`                  | `fn concat(other: T) -> R`        |
| `OpEq<T>`        | `a == b`, `a != b`        | `fn equals(other: T) -> boolean`  |
| `OpCompare<T>`   | `<`, `<=`, `>`, `>=`      | `fn compare(other: T) -> integer` |
| `OpToString`     | `tostring(a)`, `print(a)` | `fn toString() -> string`         |

Four more are **behaviour** contracts rather than operators — no symbol triggers them:

| Interface          | Fires on         | Method                                 |
| ------------------ | ---------------- | -------------------------------------- |
| `OpIndex<K, V>`    | `a[k]`           | `fn index(key: K) -> V`                |
| `OpNewIndex<K, V>` | `a[k] = v`       | `fn newIndex(key: K, value: V) -> nil` |
| `Assignable<T>`    | `local a: C = t` | `static fn of(value: T) -> C`          |

They are always in scope — no import needed, like `Iterable`.

```luau
export class Vec2 implements OpAdd<Vec2, Vec2>, OpMul<Vec2, Vec2>, OpEq<Vec2>, OpToString
    local x: float
    local y: float

    fn init(x: float, y: float)
        self.x = x
        self.y = y
    end

    fn add(other: Vec2) -> Vec2
        return Vec2(self.x + other.x, self.y + other.y)
    end

    fn mul(other: Vec2) -> Vec2
        return Vec2(self.x * other.x, self.y * other.y)
    end

    fn equals(other: Vec2) -> boolean
        return self.x == other.x and self.y == other.y
    end

    fn toString() -> string
        return "(" .. self.x .. ", " .. self.y .. ")"
    end
end

local a: Vec2 = Vec2(1.0, 2.0)
local b: Vec2 = Vec2(3.0, 4.0)

local sum: Vec2 = a + b       -- (4.0, 6.0)
print(sum)                    -- toString() runs here
print(a == Vec2(1.0, 2.0))    -- true — equals(), not identity
```

The result type comes from the method's own return type, so `a + b` above is a `Vec2` and can fill a `Vec2` slot with no cast.

#### Dispatch Rules

**The `implements` clause is the opt-in.** Defining `fn add(...)` without listing `OpAdd` leaves `+` a compile error — the operator is part of a class's public contract, not something a method name enables by accident.

**Arithmetic and `..` dispatch on the left operand.** `vec - 2` looks for `Vec2.sub`; `2 - vec` is an error rather than silently computing `vec - 2`. Put the class on the left, or give the other type its own overload.

**`==` and the ordering operators are symmetric** — either side may carry the overload — and always produce a `boolean`.

**One `compare` covers all four ordering operators.** It returns an `integer`: negative when `self` sorts first, zero when the two are equivalent, positive when `self` sorts last.

```luau
export class Version implements OpCompare<Version>
    local major: integer
    local minor: integer

    fn init(major: integer, minor: integer)
        self.major = major
        self.minor = minor
    end

    fn compare(other: Version) -> integer
        if self.major != other.major then
            return self.major - other.major
        end

        return self.minor - other.minor
    end
end

local old: Version = Version(1, 9)
local new: Version = Version(2, 0)

print(old < new)     -- true
print(new >= old)    -- true
```

**`nil` never reaches an overload.** `v == nil` stays the nullability check it looks like rather than calling `equals(other: Vec2)` with nothing in hand — the same restriction Lua puts on `__eq`.

**`OpToString` also drives `..`.** A class with `OpToString` but no `OpConcat` can sit on either side of `..` and renders itself into the resulting string; `OpConcat` takes over when `..` should build something other than a string.

**`OpConcat` takes `..` over completely.** Because `..` is right-associative and dispatches left, writing `"path = " .. somePath` puts the class on the left of a string and calls its `concat`, which is a type error when `concat` expects its own type. Reach for `tostring(somePath)` in that case. This only affects classes that implement `OpConcat` — one with just `OpToString` interpolates the way one would expect.

**Overloads are inherited.** A subclass gets its parent's operators, and can override any of them by redefining the method.

### Wrapper Types

Two more contracts cover what Lua does with `__index` and `__newindex`, plus
one for building an object straight from a value — all in a form the
typechecker can still see through.

#### `OpIndex` / `OpNewIndex` — full control of get and set

Saule's `__index` / `__newindex`, with one deliberate difference from Lua's:
they are **not** miss handlers over a stored key space. A class instance has
no keys of its own, so the method _is_ the lookup and runs on every access.

```luau
class Settings implements OpIndex<string, string>, OpNewIndex<string, string>
    local data: table<string, string>
    fn init() self.data = {} end
    fn index(key: string) -> string
        return self.data[key] ?? "(unset)"
    end
    fn newIndex(key: string, value: string) -> nil
        self.data[key] = String.lower(value)   -- normalise on every write
    end
end

local s: Settings = Settings()
s["theme"] = "SOLARIZED"
println(s["theme"])       -- solarized
println(s["missing"])     -- (unset)
```

The element type comes from `index`'s own return type, and the key is checked
against its parameter — so `s[42]` is a compile error.

**`obj.name` is deliberately not routed here.** Field and method names are
resolved statically, and sending their misses to a hook would give up
"unknown member" diagnostics for the whole class. Dynamic access is
`obj[key]`; a fixed surface is declared as ordinary methods.

A hook that indexes `self` re-enters itself. Lua answers that with `rawget` /
`rawset`; Saule caps the depth and reports it, so the mistake is a diagnostic
naming the class rather than a hang.

#### `Assignable<T>` — build from an assigned value

```luau
class Text implements Assignable<string>, OpToString
    local raw: string
    fn init(raw: string)  self.raw = raw end

    static fn of(s: string) -> Text return Text(s) end

    -- Everything this type exposes, it declares. `string` has no methods,
    -- so each one calls the `String` class explicitly.
    fn upper() -> string  return String.upper(self.raw) end
    fn length() -> integer return String.len(self.raw) end
    fn toString() -> string return self.raw end
end

local greeting: Text = "hello, world"   -- runs Text.of
println(greeting)                        -- hello, world  (OpToString)
println(greeting.upper())                -- HELLO, WORLD
```

The method is **static** — there is no instance yet to call it on — and it
is named `of`, which is the one name the compiler looks for: a class that
declares `Assignable<T>` without it converts nothing.

The annotation picks the target, so this is _target-typed_: there is never a
question of which class a bare value should become, only whether the one
asked for accepts it.

**Conversion applies at exactly two kinds of site**: an annotated `local` or
module variable, and a user function's or method's parameters. Everywhere
else the ordinary rule stands:

```luau
class Text implements Assignable<string>
    local raw: string
    fn init(raw: string)  self.raw = raw end
    static fn of(s: string) -> Text return Text(s) end
end

local all: table<Text> = {"a"}   -- ERROR: table elements do not convert
```

```luau
class Text implements Assignable<string>
    local raw: string
    fn init(raw: string)  self.raw = raw end
    static fn of(s: string) -> Text return Text(s) end
end

local t: Text = "a"              -- ok, this site converts
t = "b"                          -- ERROR: only the declaration converts
```

That boundary is soundness rather than an unfinished edge. The compiler
converts at those sites and only those, so relaxing the checker anywhere else
would typecheck a value that never gets built — leaving a raw `string` inside
a `table<Text>` for the first `Text` member call to trip over.

The [`bank`](https://github.com/lauriszz123/saule-examples/tree/main/bank) example is a program built on these: a
`Money` class that a whole number converts into, and a `Bank` that is indexed
by an account's name.

---

## Enums

### Simple Enum

```luau
enum Direction
    North
    South
    East
    West
end

local d: Direction = Direction.North
```

### Valued Enum

```luau
enum Status
    Alive = "alive"
    Dead = "dead"
    Unknown = "unknown"

    fn describe() -> string
        return "Status is: " .. self.value
    end
end

local s: Status = Status.Alive
print(s.describe())    -- "Status is: alive"
```

### Enums as Types

```luau
enum Direction
    North
    South
end

class Walker
    y: integer = 0

    fn move(dir: Direction) -> nil
        if dir == Direction.North then
            self.y = self.y + 1
        end
    end
end

local w: Walker = Walker()
w.move(Direction.North)
println(w.y)                    -- 1
```

### Generic Enums

An enum takes type parameters the same way, and a variant's payload may be typed by one. This is what makes a `Result` worth writing: the arm that matches `Ok` binds a real `T`, not an `any` that has to be cast:

```luau
enum Result<T>
    Ok(value: T),
    Err(message: string)
end

local r: Result<integer> = Result.Ok(5)

local n: integer = match r
    case Result.Ok(v) then v + 1    -- `v` is an `integer`
    case Result.Err(m) then 0
end
```

The instantiation comes from the construction where the payload pins it down, and from the annotation where it doesn't — `Result.Err("boom")` says nothing about `T`, so it fits any `Result`:

```luau
enum Result<T>
    Ok(value: T)
    Err(message: string)
end

local inferred = Result.Ok("hi")            -- Result<string>
local failed: Result<integer> = Result.Err("boom")

println(match inferred case Result.Ok(v) then v case Result.Err(m) then m end)   -- hi
```

Exhaustiveness is unaffected: type arguments say what the payloads hold, never which variants exist.

---

## Pattern Matching

`match` selects one of several branches by structurally inspecting a value. Unlike a C-style `switch`, every arm is independent (no fall-through), patterns can **bind** parts of the value, and the typechecker requires the arms to be **exhaustive** — so a forgotten enum variant or unhandled `nil` is a compile error, not a production incident.

`match` is also an **expression**: every arm produces a value of the same type, and the whole `match` evaluates to that value.

### Basic Match

```luau
enum Status
    Ok
    Warn
    Error
end

local status: Status = Status.Warn

local label: string = match status
    case Status.Ok then "fine"
    case Status.Warn then "watch out"
    case Status.Error then "oops"
end

println(label)                  -- watch out
```

Each arm is `case <pattern> then <expression-or-block>`. The block runs until the next `case` or the closing `end`.

### Matching Enum Payloads

When a variant carries data, the pattern binds those fields into locals visible inside the arm:

```luau
enum Event
    Click(x: integer, y: integer),
    Key(code: string),
    Quit
end

fn describe(e: Event) -> string
    return match e
        case Event.Click(x, y) then "click at " .. x .. "," .. y
        case Event.Key(code) then "key: " .. code
        case Event.Quit then "bye"
    end
end
```

### Matching Nullables

`match` is the cleanest way to consume a `T?` — `nil` is just another pattern:

```luau
class User
    name: string = ""
    fn init(name: string)
        self.name = name
    end
end

class Repo
    fn findById(id: integer) -> User?
        if id == 1 then
            return User("Ada")
        end
        return nil
    end
end

local repo: Repo = Repo()
local id: integer = 1

match repo.findById(id)
    case nil then println("not found")
    case user then println("hi " .. user.name)    -- hi Ada
end
```

The bare name `user` here is a **binding pattern**: it captures the non-nil value. Inside that arm `user` has type `Player`, not `Player?`.

### Wildcard and Bindings

Use `_` to ignore a value and any identifier to bind it:

```luau
local n: integer = 7

match n
    case 0 then println("zero")
    case 1 then println("one")
    case other then println("something else: " .. other)   -- something else: 7
end

fn pair() -> (integer, integer)
    return 0, 5
end

match pair()
    case (0, _) then println("x is zero")      -- x is zero
    case (_, 0) then println("y is zero")
    case _ then println("neither")
end
```

A pattern that starts with a lowercase identifier (and isn't an enum variant) binds; `_` matches anything without binding.

### Guards with `when`

Add a condition that must also hold for the arm to fire:

```luau
local n: integer = 5

match n
    case x when x < 0 then println("negative")
    case 0 then println("zero")
    case x then println("positive " .. x)      -- positive 5
end
```

Guards are evaluated **after** the pattern matches. If the guard is false, matching continues with the next arm.

### Literal Patterns

Numbers, strings, booleans, and `nil` are all valid patterns:

```luau
fn showHelp()
    println("help")
end

local command: string = "help"

match command
    case "quit" then println("bye")
    case "help" then showHelp()                -- help
    case other then println("unknown: " .. other)
end
```

### Multiple Return Values

Match destructures tuples returned by multi-value functions:

```luau
fn divmod(a: integer, b: integer) -> (integer, integer)
    return a / b, a % b
end

local a: integer = 17
local b: integer = 5

match divmod(a, b)
    case (q, 0) then println("clean: " .. q)
    case (q, r) then println(q .. " rem " .. r)   -- 3 rem 2
end
```

### Exhaustiveness

The typechecker verifies that **every possible value** of the scrutinee is covered:

```luau
enum Color
    Red, Green, Blue
end

local c: Color = Color.Red

local name: string = match c   -- ERROR: non-exhaustive, missing `Color.Blue`
    case Color.Red then "red"
    case Color.Green then "green"
end
```

Add the missing variant or a wildcard arm to fix it. For nullables, both `nil` and a binding (or `_`) must be covered. Guards never count toward exhaustiveness — if every arm has a guard, a wildcard fallback is still needed.

### As an Expression

Because `match` produces a value, it composes naturally with `local`, `return`, and arguments:

```luau
enum Tier
    Free
    Pro
    Enterprise
end

fn priceFor(tier: Tier) -> integer
    return match tier
        case Tier.Free then 0
        case Tier.Pro then 9
        case Tier.Enterprise then 99
    end
end

println(priceFor(Tier.Pro))     -- 9
```

If used as a statement, the result is simply discarded, as a call's is.

---

## Null Safety

Saule enforces null safety at compile time. A type is only nullable if declared with `?`.

```luau
local name: string? = nil       -- ok, nullable
local name: string = nil        -- ERROR, string is never nil
```

The one `nil` the compiler cannot see coming is a table element that is not
there. That is settled when the element is read: a read used as the element
type fails on a missing key, so the `nil` never reaches a variable that was
not declared to hold one. See
[Reading an Element That Is Not There](#reading-an-element-that-is-not-there).

### Safe Access

Use `?.` to access a member that may be nil. Returns nil instead of crashing:

```luau
class Player
    name: string = ""
    fn init(name: string)
        self.name = name
    end
end

class Repo
    fn findById(id: integer) -> Player?
        if id == 1 then
            return Player("Ada")
        end
        return nil
    end
end

local repo: Repo = Repo()
local id: integer = 2

local player: Player? = repo.findById(id)
local name: string? = player?.name      -- nil if `player` was nil
println(name ?? "<none>")               -- <none>
```

For lengths of strings, bytes and tables, use `#`:

```luau
local greeting: string? = nil
local len: integer = #(greeting ?? "")     -- 0 when nil
```

### Safe Index

`?[...]` is the index half of the same idea — `nil` when the receiver is nil, the element otherwise:

```luau
local rows: table<integer>? = nil
println(rows?[1] ?? 0)              -- 0, no fault on the nil receiver
```

The index expression is not evaluated at all on the nil path, the same rule `?.` follows for a call's arguments, and the two chain together:

```luau
class Grid
    rows: table<table<integer>>? = nil
end

local grid: Grid = Grid()
println(grid.rows?[1]?[2] ?? -1)        -- -1, nothing to index

grid.rows = {{7, 8}}
println(grid.rows?[1]?[2] ?? -1)        -- 8
```

### Safe Assignment

`?.` and `?[...]` work on the left of `=` too, and with compound assignment.
When the receiver is nil nothing happens, and the value on the right is not
evaluated either:

```luau
class Settings
    volume: integer = 5
end

local settings: Settings? = Settings()
settings?.volume = 8            -- written
settings?.volume += 1           -- 9

local missing: Settings? = nil
missing?.volume = loud()        -- does nothing; `loud` is not called
```

The receiver is evaluated once, so `find()?.volume = 3` calls `find` once.

### Null Coalescing

Use `??` to provide a fallback when a value is nil:

```luau
local name: string? = nil
local display: string = name ?? "Unknown"
println(display)                        -- Unknown
```

### Force Unwrap

Use `!` to assert a value is not nil. Crashes at runtime if it is:

```luau
local name: string? = "Arthur"
local forced: string = name!
println(forced)                         -- Arthur
```

### Combining Operators

```luau
class Player
    name: string = ""
    fn init(name: string)
        self.name = name
    end
    fn getName() -> string
        return self.name
    end
end

fn getPlayers() -> table<Player?>
    return {Player("Ada"), nil}
end

local players: table<Player?> = getPlayers()

for player: Player? in players do
    local name: string = player?.getName() ?? "Unknown"

    println(name)                       -- Ada, then Unknown
end
```

---

## Error Handling

Saule uses `try / catch` for failures: an error the program throws on purpose, and a [runtime error](#runtime-errors) it did not plan for. For expected, recoverable failures — missing data, invalid input, parse errors — prefer **nullable return types** (`-> T?`) and let null safety carry the failure through the type system.

### The `Error` Class

What is thrown is an **`Error`**. The class is in every program, with nothing to import:

```
class Error
    message: string

    fn init(message: string)
end
```

`Error("…")` makes one, and it prints as its class and its message:

```luau
local e: Error = Error("the disk is full")
println(e.message)                      -- the disk is full
println(e)                              -- Error: the disk is full
```

A program's own errors are classes that **extend** `Error`. One with nothing to add needs no body. One that carries more declares its fields and hands the message up with `self.super(...)`:

```luau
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

```luau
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

```luau
throw "Damage cannot be negative"       -- ERROR: `throw` takes an `Error`, and this is `string`
```

A value typed `any` cannot be placed by the checker, so it is asked when it is thrown: an `any` that turns out not to be an `Error` fails there, as a runtime error.

### Try / Catch

```luau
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

```luau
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

```luau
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

```luau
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

```luau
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

```luau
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

```luau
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

## Loops

### Numeric For

```luau
for i: integer = 1, 10 do
    print(i)
end

-- with step
for i: integer = 0, 100, 5 do
    print(i)
end

-- counting down
for i: integer = 10, 1, -1 do
    print(i)
end
```

### For Each

```luau
local names: table<string> = {"Arthur", "Merlin", "Lancelot"}

for name: string in names do
    print(name)
end

-- with index
for i: integer, name: string in names do
    print(i .. ": " .. name)
end

-- types are optional — inferred from the iterated value
for name in names do
    print(name)
end
```

### While

```luau
local hp: integer = 100

while hp > 0 do
    hp = hp - 10
end
```

### Repeat Until

Runs at least once, checks the condition at the end:

```luau
local tries: integer = 0

fn getInput() -> string?
    tries = tries + 1
    if tries < 3 then
        return nil
    end
    return "ready"
end

local input: string? = nil

repeat
    input = getInput()
until input != nil

println(input ?? "")            -- ready
println(tries)                  -- 3, the body always ran at least once
```

### Break and Continue

```luau
for i: integer = 1, 10 do
    if i == 5 then continue end
    if i == 8 then break end
    print(i)    -- prints 1, 2, 3, 4, 6, 7
end
```

---

## Coroutines

A **coroutine** is a function that can pause in the middle — _yield_ a value —
and later carry on from exactly that point, with every local and its whole call
stack still in place. Where an ordinary function runs start to finish and
returns once, a coroutine hands back a value every time it yields, as many
times as it likes.

That makes coroutines the natural shape for anything that produces a sequence
over time: a generator, a tokenizer that hands out one token at a time, a task
in a game loop that runs a little each frame.

```luau
local gen: Coroutine<integer> = Coroutine.create(fn(co)
    co.yield(1)
    co.yield(2)
    co.yield(3)
end)

println(gen.resume())   -- 1
println(gen.resume())   -- 2
println(gen.resume())   -- 3
println(gen.resume())   -- nil: the body has finished
```

Nothing in the body runs until the first `resume`. Each `resume` runs it until
the next `yield`, and the value given to `yield` is what that `resume` returns.

### Two Handles: `Coroutine<T>` and `Yielder<T>`

A coroutine has two sides, and each gets its own handle:

| Handle         | Held by                       | What it can do                                                |
| -------------- | ----------------------------- | ------------------------------------------------------------- |
| `Coroutine<T>` | Whoever created it            | `resume()`, `status()`, `isDone()`, `error()`, and `for … in` |
| `Yielder<T>`   | The body — its `co` parameter | `yield(value)`                                                |

`T` is the type of the values that come out. The checker holds both sides to
it: yielding anything else is a compile error, and `resume()` on a
`Coroutine<integer>` answers an `integer?` — `nil` once the coroutine is done.

```luau
local names: Coroutine<string> = Coroutine.create(fn(co)
    co.yield("ada")
    co.yield(42)        -- ERROR: argument 1 of `Yielder.yield` expects `string`, got `integer`
end)

names.yield("x")        -- ERROR: no member `yield` on `Coroutine`
```

Splitting the handles is what makes `yield` typed. In Lua, `coroutine.yield`
suspends _whichever_ coroutine happens to be running, so nothing can say what
type it should take. A `Yielder<T>` belongs to one coroutine, so it carries that
coroutine's `T`. It also keeps each side to the operations that make sense for
it: the body cannot resume itself, and outside code cannot yield it.

### Where `T` Comes From

`T` is rarely written twice. The checker learns it from where the coroutine
goes, so the body's `co` needs no annotation:

```luau
-- From the local's declared type.
local gen: Coroutine<integer> = Coroutine.create(fn(co)
    co.yield(1)
end)

-- From a function's declared return type — the generator-factory shape.
fn range(n: integer) -> Coroutine<integer>
    return Coroutine.create(fn(co)
        for i = 1, n do
            co.yield(i)
        end
    end)
end

-- From the parameter the call fills.
fn total(g: Coroutine<integer>) -> integer
    local sum: integer = 0
    for v in g do
        sum = sum + v
    end
    return sum
end

println(total(Coroutine.create(fn(co)
    co.yield(20)
    co.yield(22)
end)))                  -- 42
```

With nowhere to learn it from, annotate the yielder instead:
`local gen = Coroutine.create(fn(co: Yielder<string>) … end)` is a
`Coroutine<string>`. If the annotation and the destination disagree, the
checker reports it rather than picking one.

### Iterating

A coroutine is an `Iterable<T>`, so `for … in` resumes it until it finishes,
and the loop variable is a `T`:

```luau
for n in range(3) do
    println(n * 10)     -- 10, 20, 30 — `n` is an integer
end
```

`break` leaves the coroutine suspended where it was, so a later `resume` or
another loop picks up after the last value the loop saw.

### Stackful: Yield from Anywhere

The yielder is an ordinary value. Pass it into any function, at any
depth, and that function can yield on the coroutine's behalf — the whole call
stack in between is suspended with it:

```luau
class Tree
    local value: integer
    local left: Tree?
    local right: Tree?

    fn init(value: integer, left: Tree?, right: Tree?)
        self.value = value
        self.left = left
        self.right = right
    end

    -- In-order traversal that yields as it goes.
    fn walk(co: Yielder<integer>)
        self.left?.walk(co)
        co.yield(self.value)
        self.right?.walk(co)
    end
end

local root: Tree = Tree(2, Tree(1, nil, nil), Tree(3, nil, nil))
local values: Coroutine<integer> = Coroutine.create(fn(co)
    root.walk(co)
end)

for v in values do
    println(v)          -- 1, 2, 3
end
```

Writing the same traversal without a coroutine means keeping an explicit stack
of nodes by hand. Here the recursion _is_ the stack.

### Lifecycle and Status

`status()` says where a coroutine is:

| Status        | Meaning                                                           |
| ------------- | ----------------------------------------------------------------- |
| `"suspended"` | Created but not started, or stopped at a `yield`                  |
| `"running"`   | Its code is running right now — only visible from inside it       |
| `"normal"`    | It resumed another coroutine and is waiting for that one to yield |
| `"dead"`      | Its body finished, or failed                                      |

`isDone()` is `true` once it is dead. Resuming a dead coroutine is not an
error — it simply answers `nil` again, which is what lets a loop drain a
generator without checking first.

Coroutines can resume other coroutines, and do so freely: a pipeline of
generators each pulling from the one before is just coroutines calling
`resume` on each other.

```luau
fn evens(src: Coroutine<integer>) -> Coroutine<integer>
    return Coroutine.create(fn(co)
        for v in src do
            if v % 2 == 0 then
                co.yield(v)
            end
        end
    end)
end

for v in evens(range(10)) do
    println(v)          -- 2, 4, 6, 8, 10
end
```

### When a Coroutine Fails

A runtime error or an uncaught `throw` inside a coroutine does **not** end the
program. The coroutine becomes dead, `resume()` answers `nil`, and `error()`
says what went wrong — the error as it prints for a `throw`, the message for
anything else:

```luau
local job: Coroutine<integer> = Coroutine.create(fn(co)
    co.yield(1)
    throw Error("disk full")
end)

println(job.resume())            -- 1
println(job.resume())            -- nil
println(job.status())            -- dead
println(job.error() ?? "")       -- Error: disk full
```

A `throw` the coroutine catches itself is ordinary control flow and does not
fail it — a `yield` inside `try` resumes inside the same `try`.

`for … in` is the exception. A loop has no return value to report a failure
in, and quietly ending would make a generator that crashed look like one that
finished — so a coroutine that fails mid-loop **raises** out of the loop.

### The Rules

Coroutines run on one thread: resuming one _transfers control_ to it, and
nothing ever runs in parallel. Within that, three things are not allowed, and
each is reported:

- **A coroutine cannot resume itself**, nor one that is waiting on a coroutine
  it resumed. Both are already running.
- **A coroutine cannot yield from inside a callback that a built-in makes** —
  a `Table.sort` comparator, an operator overload, a `toString`. The built-in's
  own call sits between the callback and the coroutine and cannot be suspended.
  The coroutine fails, and `error()` explains. Resuming _another_ coroutine from
  inside a callback is fine.
- **A yielder only yields its own coroutine, while that coroutine is running.**
  One that escapes the body and is used later reports that it is not the one
  running.

### Dynamic Coroutines

The typed contract is `fn(Yielder<T>) -> nil`: values go out through `yield`,
and `resume` takes no arguments. Lua's coroutines go further — `resume(x)`
becomes the result of the `yield` it resumes, the first `resume` passes
arguments to the body, and the body's return values reach the last `resume`.
Saule's runtime does all of that. A body held as `any` is how to ask for it,
and like everything `any`, it is checked when it runs rather than before:

```luau
local body: any = fn(co: any, start: integer) -> string
    local got: any = co.yield(start)
    return "got " .. tostring(got)
end

local gen: any = Coroutine.create(body)
println(gen.resume(10))       -- 10
println(gen.resume("back"))   -- got back
```

A program built on all of this — a cooperative scheduler whose tasks
interleave on one thread and are stepped by hand, a generator that never
ends, and a task that fails without taking the others with it — is the
[`scheduler`](https://github.com/lauriszz123/saule-examples/tree/main/scheduler) example.

For network code the standard library has that scheduler built in.
`Net.spawn` makes a task out of a function, and `Net.run` runs the tasks. A
socket call that has to wait suspends its task, and the others run until
the socket is ready. The task's code never yields by hand, and reads as if
each call blocked. See [`Net`](./DOCS.md#net).

See the [`Coroutine` reference](./DOCS.md#coroutine) for every method.

---

## Imports and File Structure

### Importing

An import names either a single `.sau` file or a folder module (a directory with an `init.sau` — see [Folder Modules](#folder-modules-initsau)), and the path is relative to the importing file's directory, then the project's `src_dirs`. The module comes first, so an editor knows what it can offer before a name is typed.

```luau
-- one name, several, or one under another name
from "entities/Player" import Player
from "utils/Math" import clamp, lerp
from "data/PlayerRepository" import PlayerRepository as PlayerRepo

-- every exported name
from "entities/Player" import *
```

Or import the module as a whole. Everything it exports comes in, as with `from shine import *`, and is also reachable through its name:

```luau
-- `shine` exports Window, Graphics, Keyboard, Mouse and Timer
import shine                  -- all five, and shine.Window, shine.Graphics, …
import shine as sh            -- all five, and sh.Window, sh.Graphics, …
import "uikit"                -- everything uikit exports, and uikit.WindowGroup, …

local a: Window = Window("Demo")
local b: shine.Window = shine.Window("Demo")
```

An import brings in only what that module exports.

The qualified name is there for when two modules export the same one. Where two imports bring in one name, an import that names it wins over `*` or a whole module, whichever is written first, and of two of the same kind the first wins:

```luau
import shine                  -- shine has a `Node`
from "wm" import Node         -- `Node` is this one; shine's is `shine.Node`
``` A namespace is named after the last part of its path. A path whose last part is not a name, like `"my-lib"`, needs `as`. `shine.Window` works anywhere a name or a type does, and a name the module does not export is reported as one: ``"`shine` has no export named `Windw`"``.

The path may be written **with or without quotes**. Unquoted, `.` separates folders — the two lines below mean exactly the same thing:

```luau
from "some/folder/module" import *
from some.folder.module import *
```

### Apps and Libraries

A project is one of two shapes, declared by `kind:` in `saule.config`:

| `kind`            | Has `entry:` | `saule run`           | Purpose                    |
| ----------------- | ------------ | --------------------- | -------------------------- |
| `"app"` (default) | yes          | runs it               | a program                  |
| `"library"`       | no           | refuses, and says why | imported by other projects |

Scaffold either with `saule init`:

```sh
saule init myapp          # an app, with src/main.sau
saule init mylib --lib    # a library, with src/init.sau
```

A library's `src/init.sau` is its public surface — whatever that file exports
is what importers see. Running one is a category error and reports as such
rather than failing on a missing entry file.

### Importing from a Dependency

A project listed in `dependencies:` is reachable by its `name:`. Naming the
dependency on its own imports **the package itself**:

```luau
from "json" import Json          -- the `json` package
from "json/lexer" import Parser  -- a specific module inside it
```

A package exposes itself through an **`init.sau`** in one of its `src_dirs` —
the same [folder module](#folder-modules-initsau) rule that applies anywhere
else, so there is one convention to learn rather than a special case for
dependencies. A package without one can still have its modules imported by
path, but its name alone won't resolve.

```
json/
├── saule.config          name: "json"
└── src/
    └── init.sau          ← what `import ... from "json"` gets
```

### Folder Modules (`init.sau`)

A folder becomes a single importable **module** by giving it an `init.sau`. Importing the folder imports that file, so whatever it exports is the folder's public surface.

### Re-exports

`export from` passes names on: they are imported here and exported again, so a folder of files can be consumed as one unit.

```luau
-- some/folder/module/init.sau
-- Paths are relative to this file.
export from view import *
export from button import Button, Toggle as Switch
```

Consumers then import the folder itself and get everything it passes on:

```luau
from some.folder.module import View, Button
import some.folder.module as ui

local view: View = View("Name")
local s: ui.Switch = ui.Switch()
```

Only what is written with `export from` is passed on. A plain `from … import` keeps its names private to the file, in an `init.sau` too, so a file's imports stay an implementation detail. Any file can re-export, and a re-export of a re-export works. A namespace cannot be re-exported; name what to pass on instead.

### Exporting

Add `export` before a class, interface, enum, type alias, function, or variable to make it accessible from other files:

```luau
export class Player
    -- ...
end

export fn clamp(value: integer, min: integer, max: integer) -> integer
    if value < min then return min end
    if value > max then return max end

    return value
end

export maxPlayers: integer = 8

export type Roster = table<Player>
```

An `export name: T = value` is a **module variable** (see [Variables](#variables)) — a single value shared by every file that imports it, not a copy per importer.

A file without `export` is private to itself — even sibling files in the same folder can't see its declarations. The only way to share code across files is to `export` it and `import` it explicitly.

### Utility Modules

Not everything needs a class. Export standalone functions from a utility
file and import them by name — a file is not a namespace, so the functions
arrive as themselves rather than under the file's name:

```luau
-- utils/Math.sau

export fn clamp(value: integer, min: integer, max: integer) -> integer
    if value < min then return min end
    if value > max then return max end
    return value
end

export fn lerp(a: float, b: float, t: float) -> float
    return a + (b - a) * t
end
```

```luau
from "utils/Math" import clamp, lerp

local clamped: integer = clamp(150, 0, 100)     -- 100
local smooth: float = lerp(0.0, 1.0, 0.5)       -- 0.5
```

### Visibility Rules

| Situation                  | Accessible from            |
| -------------------------- | -------------------------- |
| `export class Foo`         | anywhere that imports it   |
| `class Foo` without export | only inside the same file  |
| `local` field or method    | only within the class      |
| `static` field or method   | via `ClassName.x` anywhere |

### Circular Imports

Saule forbids circular imports at compile time:

```
ERROR: Circular import detected
  Player.sau → Inventory.sau → Player.sau

  Hint: Extract shared types into a separate file
```

---

## Project Configuration

Every Saule project has a `saule.config` file at the root:

```
name: "myproject"
version: "1.0.0"
entry: "main.sau"
src_dirs: ["src"]
dependencies: ["../shared-lib", "~/code/json", "lauriszz123@saule-uikit:main"]
min_saule_version: "26.1"
bundle: ["assets"]
indent_style: "space"
indent_width: 2
max_width: 100
```

Recognised keys:

| Key                 | Purpose                                                                                                                                                                                                                                           |
| ------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `name`              | Project name; also the import prefix exposed to dependents                                                                                                                                                                                        |
| `version`           | Free-form version string (semver recommended)                                                                                                                                                                                                     |
| `entry`             | Path to the entry `.sau` file, relative to the project root (apps only)                                                                                                                                                                           |
| `kind`              | `"app"` (default) or `"library"` — a library has no entry point and is imported rather than run                                                                                                                                                   |
| `src_dirs`          | List of directories to search when resolving imports                                                                                                                                                                                              |
| `dependencies`      | Packages (`owner@repo`, pinned with `:version`) and paths to other Saule projects (each must itself contain a `saule.config`); `~/` expands to the home directory. Managed with `saule install` / `update` / `remove` — see [Packages](#packages) |
| `min_saule_version` | Refuses to run if the toolchain reports a lower version                                                                                                                                                                                           |
| `aliases`           | `owner@repo=name` entries: a package imported as `name` instead of its own name, for two packages that claim one (`saule install owner@repo --as name`) — see [What packages need](#what-packages-need)                                       |
| `license`           | The SPDX id of the project's license (`"MIT"`, `"Apache-2.0"`, …), written by `saule init` with the `LICENSE` file                                                                                                                                |
| `bundle`            | Files and directories `saule build` packs into the executable, relative to the project root (default `["assets"]`, when it exists) — see [Building an executable](#building-an-executable)                                                        |
| `indent_style`      | Formatting: `"tab"` or `"space"` (default `"space"`)                                                                                                                                                                                              |
| `indent_width`      | Formatting: columns per indent level, 1–16 (default `2`)                                                                                                                                                                                          |
| `max_width`         | Formatting: the column lines are broken to fit, 40–400 (default `100`)                                                                                                                                                                            |

Unknown keys are ignored.

### Packages

A `dependencies:` entry is one of two things, told apart by the `@`:

```
dependencies: ["lauriszz123@saule-uikit:main", "../shared-lib"]
```

A **package** is `owner@repo`, optionally pinned with `:version`, and is
fetched from GitHub into `SAULE_HOME` where every project on the machine
shares one copy. A **path** is anything else — absolute, `~`-prefixed, or
relative to the project root — and is used _where it lies_, so nothing is
copied and edits to it take effect immediately.

```sh
saule install lauriszz123@saule-uikit          # the newest tagged version
saule install lauriszz123@saule-uikit:main     # a specific tag or branch
saule install ../shared-lib              # a project on this machine
saule install                            # everything this project records
saule update                             # move packages to their newest tag
saule update --check                     # report what is behind, change nothing
saule remove uikit                       # drop it from this project
saule list                               # what this project uses
```

Leaving the version off installs the newest tag and then **records it**, so a
fresh clone of the project gets that same version rather than whatever is
newest that day. Pre-releases are passed over unless one is pinned. A repository
with no tags falls back to its default branch, and `saule update` compares such
a package by commit.

An entry always holds an exact version — there are no ranges, so `saule update`
is the only thing that ever changes one. `--check` exits 1 when something is
behind and 2 when a package could not be reached, so CI can tell the two apart.

A tag or a branch can move, so the exact commit of each package is also written
to **`saule.lock`**, next to `saule.config`. Commit it: `saule install` restores
those commits on a fresh clone, and `saule update` is what moves them. Packages
are shared across projects, one copy per ref, so two projects locking the same
branch to different commits will replace each other's copy when each runs
`saule install`. Pinning a tag avoids this.

`saule install --offline` installs what `saule.lock` records without the
network, for CI or a machine with none: each package has to be installed
already, at the commit `saule.lock` records, by this project or another. The first one
that is not, or that `saule.lock` has no commit for, is named, and nothing is
fetched.

#### What packages need

A project lists only what it imports itself. Whatever a dependency lists in
its own `saule.config` comes with it, and theirs with them: `saule install`
installs the whole graph, `saule.lock` records every package in it, and an
`import` inside a dependency finds what that dependency lists.

- **One version of each package.** An entry's version is the least it takes,
  so when two projects in the graph ask for one package at different
  versions, the higher one is installed (`raised acme/numsol v1 -> v2, for
  acme/zenith`). There are no version ranges.
- **Paths are a machine's own.** A path entry in a project on this machine is
  followed from that project's folder, so a library being worked on beside
  the app brings its packages too. A fetched package may list only packages:
  a path in one is a folder on its author's computer, and an error.
- **One name, one project.** Every dependency is imported by its `name:`. Two
  that claim the same one are an error, except that a project's own entry
  stands in for one of that name further down — the way to try a local copy
  of a library something else depends on. Otherwise give one of them another
  name:

```sh
saule install acme@json --as acmejson   # recorded as aliases: ["acme@json=acmejson"]
```

Installing a package can run code: a native package is built with `cargo build`.
See [SECURITY.md](https://github.com/lauriszz123/saule/blob/main/SECURITY.md).

### Building an executable

`saule build` turns a project into one file that runs without Saule
installed:

```sh
saule build                 # the project here → build/<name>
saule build ../game         # another project
saule build tool.sau        # a single file → build/tool
saule build -o ~/bin/game   # choose where it goes
```

The program is compiled to bytecode and packed into a copy of the `saule`
binary, together with the native packages it imports and the files listed
under `bundle:`. Running the result runs the program; every argument reaches
it as `Os.args()`.

On its first run the executable unpacks the bundled files and native
packages into a cache directory (`~/.cache/saule/apps/<name>-<hash>/` on
Linux), and `Project.root` points there, so `Project.root .. "/assets/…"`
finds the same files it does under `saule run`. Later runs reuse it.

The bytecode keeps line numbers but not the source text, so an error in a
built program names the file, line and column with an empty snippet.
`--keep-source` keeps the text, and errors read as they do under
`saule run`.

The executable runs on the operating system and processor it was built on,
and carries the Saule version that built it.

#### One runtime for several programs

Each executable carries the whole runtime, about seven megabytes, and the
native packages it imports. Where many built programs sit on one machine
(the apps of a system image), `--shared` leaves both out:

```sh
saule build --shared              # this saule runs it
saule build --shared=/bin/saule   # the saule at that path does
```

The output is the program and its bundled files alone, behind a first line
that names the saule to run it (`#!/bin/saule run`). On Linux and macOS it
is executable as it is; anywhere, `saule run <output> [arguments]` runs it,
and everything after the file is the program's, never an option of
`saule`'s. The saule that runs it has to be the same build as the one that
built it, and loads the program's native packages from its own home
(`SAULE_HOME/native_packages`), so those are installed once beside it.

### Publishing Packages

Use `saule publish --dry-run` to check a package without editing files, creating
any tags, or pushing. The project must be at the root of a clean Git worktree,
on a branch with an upstream on a public GitHub repository. Set a valid import
`name` and a SemVer `version` such as `1.2.0` in `saule.config`. Use package
references instead of local path dependencies. Formatting and missing optional
metadata (`repo`, `description`, `license`) produce warnings; type errors and
existing version tags stop the command.

```sh
saule publish --dry-run
saule publish
```

The command creates and pushes an annotated `v<version>` tag on the checked
commit, then creates a GitHub Release. Tagging and pushing require Git and its
normal remote credentials. GitHub requests use `curl`; release creation uses
`GITHUB_TOKEN` or the credentials from `gh auth token`. Pass `--no-release`
to stop after pushing the tag; no API token is needed for a public repository
in that mode. If `name` is missing, `saule publish <name>` sets it and stops:
commit the config change before publishing it.

If release creation fails after the push, create the release for the existing
tag rather than republishing the version. To yank a version, delete its Release
and remote tag. This removes the version from tag-based discovery; consumers
already pinned to its commit in `saule.lock` are not repinned.

### Tests

A project's tests are kept in `tests/`, and run with `saule test`: see
[Testing](#testing).

### Recommended Project Structure

```
myproject/
├── saule.config
├── main.sau
├── entities/
│   ├── Entity.sau
│   ├── Player.sau
│   └── Enemy.sau
├── data/
│   ├── Repository.sau
│   └── PlayerRepository.sau
├── utils/
│   ├── Math.sau
│   └── Logger.sau
└── enums/
    ├── Direction.sau
    └── Status.sau
```

### Entry Point

There are two ways to run Saule code, with different rules about what the entry file must contain:

**Project mode** — `saule run` in a directory containing `saule.config`, or `saule run <dir>` naming one. The file pointed to by `entry:` must declare:

```luau
class Main
    static fn main()
        -- the program's code goes here
    end
end
```

Top-level statements in the entry file still execute first (handy for one-off setup or imports), and then `Main.main()` is called. Without a `Main` class the runner exits with `error: '<entry>' must declare 'class Main' with a 'static fn main()' entry point`.

**Single-file mode** — `saule run path/to/file.sau`, naming a file rather than a directory. The file is executed top-to-bottom like a Lua script; no `class Main` is required, and any surrounding `saule.config` is ignored. If the script happens to define a `Main` with a `static fn main()`, it is invoked as a convenience after the top-level body finishes.

Whether the target is a directory is the _only_ thing that picks between the two modes. Arguments for the program itself go after `--`, where the CLI passes them through untouched to `Os.args()`:

```sh
saule run -- input.bf          # project in the cwd, Os.args() = ["input.bf"]
saule run tool.sau -- -v file  # single file; script args may start with `-`
```

**Profiling.** `saule run --profile` prints, when the program finishes, which
functions the time went to: `self` is time with the function on top (its own
code, or a native it is in — those are listed as `Graphics.present (native)`
and so on), `total` is time with it anywhere on the stack. `--profile=FILE`
writes the table to `FILE` instead and keeps it current while the program
runs. For a program not started by `saule run` — a built executable, or an
app started by a window manager — set `SAULE_PROFILE=1` (stderr) or
`SAULE_PROFILE=FILE`.

### Execution

`saule run` compiles the whole program — the entry file and every module it
imports — to bytecode, then runs it on a register-based virtual machine.
Everything is checked before anything runs: a type error in an imported
module is reported against the `import` that led to it, and so is a module
that cannot be found or parsed.

A typical project-mode entry file:

```luau
from "entities/Player" import Player
from "utils/Math" import clamp

class Main
    static fn main()
        local p: Player = Player("Arthur", 100, 1.5)
        p.greet()

        local dmg: integer = clamp(50, 0, 100)
        p.damage(dmg)
    end
end
```

---

## Testing

`saule test` runs the tests in every `.sau` file under `tests/`, and in any
file ending `_test.sau` in the source directories. A test is a `test` block,
grouped with `describe` and checked with `expect`. All of them are in scope
everywhere, like `assert`, so a test file needs no import for them:

```saule
fn add(a: integer, b: integer) -> integer
  return a + b
end

describe "add" do
  test "adds small numbers" do
    expect(add(1, 2)).toBe(3)
  end

  test "adds negative numbers" do
    expect(add(-1, -2)).toBe(-3)
  end
end
```

`describe` blocks nest, and a test's name is its groups' names and its own:
"add › adds small numbers". A `before do … end` block runs ahead of every test
in its group and the groups inside it, and an `after do … end` block runs once
each of those tests is done, even when it failed. Outer groups' `before` blocks
run first and their `after` blocks last. A hook covers its whole group, written
above the tests or below them. Each test file runs as its own program, so its
tests share its top-level variables, and a `before` block is the place to give
them fresh values.

A test fails when an `expect` does not hold, an `assert` fails, a `throw` goes
uncaught, or a runtime error occurs, and the rest still run. The report shows
the failing line and both values:

```text
  FAIL  add › adds small numbers
  × expect(received).toBe(expected)
  │   expected: 3
  │   received: 4
```

`expect(value)` gives these checks, and `expect(value).not` gives each one
turned around (`expect(found).not.toBeNil()`):

| Check | Holds when the value |
|---|---|
| `toBe(expected)` | is `==` to `expected`: the same object, for tables and objects |
| `toEqual(expected)` | is built the same way: equal items, fields, or variant and values |
| `toBeNil()`, `toBeTrue()`, `toBeFalse()` | is `nil`, `true`, `false` |
| `toBeNear(expected, within?)` | is a number at most `within` (0.000001) from `expected` |
| `toBeGreaterThan(other)`, `toBeLessThan(other)` | compares so with `other` |
| `toBeAtLeast(other)`, `toBeAtMost(other)` | compares so with `other` |
| `toContain(item)` | is a string holding `item`, or a table with an item equal to it |
| `toHaveLength(n)` | is a string of `n` characters, or a table or bytes of length `n` |
| `toMatch(pattern)` | is a string a `String.match` pattern finds a match in |
| `toThrow(expected?)` | is a function that fails when called: with an error class, by throwing one of that class; with a string, with that text in its message |

A top-level function named `test_...` that takes no parameters is a test
too, as it was before `test` blocks.

Tests import the project's sources as its own files do, and also what is
kept in `tests/`: `tests/support/Web.sau` is imported with
`from support.Web import Web` from `tests/model/weather_test.sau`. A file never
imports itself: `tests/weather.sau` with `from "weather" import Weather` gets
the project's `weather.sau`, not its own name beside it.

### Where Tests Go

```text
weather/
├── saule.config
├── src/
│   ├── model/
│   └── views/
└── tests/
    ├── model/weather_test.sau      unit tests of the model
    ├── views/window_test.sau       the window, driven as a person would
    ├── regression/                 one test for each bug fixed
    ├── support/Web.sau             helpers and fakes the tests share
    ├── fixtures/forecast.json      replies kept for fakes to give
    └── snapshots/riga.png          pictures of windows, compared each run
```

Every `.sau` file under `tests/` is a test file, and so is any file ending
`_test.sau` in the source directories, kept beside what it tests. Each test
file is its own program: its top level runs once, and one file cannot disturb
another. Name a test file so that no module has its name (`weather_test.sau`,
not `weather.sau`).

### Running Tests

```sh
saule test                          # every test of the project
saule test tests/views              # the tests in one folder
saule test tests/views/window_test.sau
saule test --filter "Places"        # tests whose full name contains "Places"
saule test --filter "Places › adds" --exact   # that test, or that group
saule test --update-snapshots       # take each snapshot as drawn now
saule test --list                   # the tests, with their lines, unrun
saule test --json                   # one JSON object a line, for an editor
```

A test passes unless it fails: an `expect` that does not hold, a false
`assert`, a `throw` nothing catches, or any runtime error. One failing does
not stop the rest, and the command exits 1 if any failed. Each failure shows
the values compared and where:

```text
tests/model/weather_test.sau
  ok    Weather › where the computer is comes first, with its forecast
  FAIL  Weather › a forecast that fails says why
  × expect(received).toBe(expected)
  │   expected: "The weather service could not be reached."
  │   received: ""
```

With `--json`, `saule test --list` writes `{"event": "test", "file", "name",
"line", "group"}` for each test and group, and a run writes `{"event":
"result", "file", "name", "line", "ok", "message"}` for each test,
`{"event": "fileFailed", "file", "message", "detail"}` for a file that does
not compile or whose top level fails, and `{"event": "done", "passed",
"failed"}` last. A line that is not JSON is something a test printed.

Under `saule test`, `SAULE_TEST` is `1` and `SAULE_TEST_ROOT` is the
project's folder, so a library can tell it runs in a test, and
`SAULE_UPDATE_SNAPSHOTS` is `1` with `--update-snapshots`.

### Mocks

`Mock.of(Weather)` makes a stand-in for a class, so the code a test checks can
be given one instead of the real thing. The mock is a `Weather` to the checker
and at run time, so it can be passed, stored and called wherever a `Weather`
can. Each of its methods records the arguments it was called with and answers
what the test set:

```saule
class Weather
  fn init(city: string)
  end
  fn temperature() -> float
    return 20.0
  end
  fn refresh(force: boolean)
  end
end

fn report(w: Weather) -> string
  w.refresh(true)
  return "${w.temperature()}°"
end

test "reports the temperature" do
  local w = Mock.of(Weather)
  Mock.stub(w, "temperature", -3.0)
  expect(report(w)).toBe("-3.0°")
  expect(Mock.calls(w, "refresh")).toEqual({{true}})
end
```

| Call | Does |
|---|---|
| `Mock.of(C)` | A mock of the class or interface `C`, named directly; a class's own `init` does not run |
| `Mock.stub(m, "name", value)` | The method answers `value` |
| `Mock.on(m, "name", fn(…) … end)` | The method answers what the function returns, called with the method's arguments |
| `Mock.calls(m, "name")` | One table of arguments per call so far, oldest first |
| `Mock.reset(m)` | Forgets the calls; what was set stays |

A method nothing was set for answers `nil` when its type allows it. One that
must answer a value fails the test, naming the method. Naming a method the
class does not have is an error too, so a typo cannot leave a stub that
nothing reads. Every public instance method is mocked, inherited ones
included; static methods are not. A mock's fields start as `nil` and can be
assigned. A generic class or interface cannot be mocked.

A mock of an interface has every method the interface asks for, those of
the interfaces it extends included. That is how a test stands in for a
service in another process: a mock of an `extern interface` is passed
where the code would have connected to the real one.

```saule
local service: Forecasts = Mock.of(Forecasts) -- an extern interface
Mock.stub(service, "today", Forecast("Riga", 4.0))
```

### Fakes

A test that depends on the time, on another program or on files in the home
folder fakes them, so it runs the same on every machine. What a test fakes is
undone when it ends.

```saule
test "a forecast older than an hour is fetched again" do
  Fake.clock(1765700000)
  Fake.command("curl", "{\"temperature\": -3}")
  local code, out, err = Os.capture("curl --silent https://example.com")
  expect(out).toContain("-3")
  Fake.advance(3600)
  expect(Os.time()).toBe(1765703600)
end
```

| Call | Does |
|---|---|
| `Fake.clock(at)` | `Os.time`, `Os.timeMillis`, `Os.clock` and the current time of `Os.date` read `at`, in seconds since 1970; `Os.sleep` moves it on and returns at once |
| `Fake.advance(seconds)` | Moves the fake clock on |
| `Fake.command("name", answer)` | `Os.spawn`, `Os.capture` and `Os.execute` of that program do not start it. `answer` is the text it prints, or a function given its arguments that returns the text, or an exit code, the text and the error text |
| `Fake.allow("name")` | Once a test fakes one program, starting any other fails it; this lets the real `name` run |
| `Fake.home()` | A new empty folder as `HOME` (and `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME`, `XDG_STATE_HOME`, `USERPROFILE`), answering its path; removed when the test ends |

A package's **import name** comes from its own `name:`, not from its repository
name, which is why Saule needs no central index. `saule install` prints the
`import` line to use.

The two `indent_*` keys are what `saule fmt` and the language server both read,
so a project's declared style survives a Reformat in the IDE and a `saule fmt -w`
in a terminal alike. They override the editor's own Code Style settings; the
`saule fmt --indent <n>` / `--tabs` / `--spaces` flags override them in turn.

### Testing a Window

A program with a window is tested with no screen: under `saule test`, Shine's
`Window.create` opens a window that exists only in memory, drawn at scale 1
and the same on every machine, whose clock stands still until the test moves
it. uikit's `Tester` puts a view in such a window and does to it what a
person would; what it finds, it finds as a screen reader does, by label,
value or placeholder and by role.

```saule
from uikit import *
from "wmapi" import FakeWm
from model import Weather
from views import WeatherWindow
from support.Web import Web

describe "The window" do
  local wm: FakeWm? = nil
  local t: Tester? = nil

  before do
    Fake.home()
    Web.fake()
    wm = FakeWm.install()
    t = Tester(WeatherWindow(Weather()), width: 1280, height: 800)
  end

  after do
    t!.close()
    FakeWm.remove()
  end

  test "a city searched for and picked is listed" do
    t!.tap("Search for a city")
    t!.typeText("Tal")
    t!.press("return")
    expect(t!.find("Places", AccessRole.List).children).toHaveLength(3)
    expect(wm!.item("Places", "Remove Place").enabled).toBeTrue()
  end

  test "looks as it did" do
    t!.snapshot("riga")
  end
end
```

| | |
|---|---|
| Finding | `find`, `findAll`, `has`, `focused`, `describe` (the whole tree as text) |
| Doing | `tap`, `doubleTap`, `longPress`, `drag`, `scroll`, `hover`, `typeText`, `press("cmd+a")` |
| Time | `pump(frames)`, `wait(seconds)`, `settle()`: each step is a frame of the app's own loop |
| Pictures | `snapshot(name, tolerance?)` against `tests/snapshots/<name>.png` |

A snapshot is taken the first time a test asks for it, and again under
`saule test --update-snapshots`. After that a window that differs fails the
test and leaves `<name>.actual.png` (what was drawn) and `<name>.diff.png`
(the differing pixels in red) beside it; keep the `.png`s in version control
and leave those two out. Shine's own calls are there for a program without
uikit: `Headless.moveMouse`, `pressMouse`, `releaseMouse`, `scroll` and
`advance`, and `Graphics.compareImages`.

An app that talks to Saule Linux's window manager (`wmapi`'s `WmApp`) is
given a fake one: `FakeWm.install()` keeps what the app says (its menus,
notifications, apps it starts) and says back what a person would do there,
`wm.choose("View", "Refresh")` or `wm.answer("Meeting", "Snooze")`.

### Tests in an Editor

The editor plugins show a ▶ over each test and group, and one over the
first test of a file for all of them, through the language server (code
lenses); the outline lists the tests inside their groups. VS Code lists the
tests in its Testing panel and runs them from there; IntelliJ puts a ▶
beside each test in the gutter and shows the results as a tree; Neovim has
`:SauleTest`, `:SauleTestFile` and `:SauleTestNearest`, with failures in the
quickfix list. Each finds the tests with `saule test --list --json`, and runs
one by its full name with `--filter NAME --exact`. The
[editors page](https://lauriszz123.github.io/saule/reference/editors/#tests)
compares them.

---

## Quick Reference

The tables below are for looking something up at a glance. For the exact shape
of every construct, see the [Grammar](#grammar).

### Keywords

| Keyword                    | Purpose                                                                  |
| -------------------------- | ------------------------------------------------------------------------ |
| `class`                    | Declare a class                                                          |
| `interface`                | Declare an interface                                                     |
| `enum`                     | Declare an enum                                                          |
| `type`                     | Declare a type alias: `type Name = T`                                    |
| `fn`                       | Declare a function or method                                             |
| `extends`                  | Inherit from a class                                                     |
| `implements`               | Fulfill one or more interfaces                                           |
| `super`                    | Call the parent's `init`, or a parent's method as `self.super.name(...)` |
| `self`                     | Reference the current instance                                           |
| `static`                   | Declare a class-level member                                             |
| `local`                    | Declare a private member or variable                                     |
| `const`                    | Declare a name or field that is never assigned again                     |
| `export`                   | Make a file member publicly importable                                   |
| `import`                   | Import from another file                                                 |
| `return`                   | Return a value from a function                                           |
| `throw`                    | Raise an `Error`, or an instance of a class that extends it              |
| `try`                      | Begin an error-handled block                                             |
| `catch`                    | Handle an `Error` of the class named; several clauses are tried in order |
| `finally`                  | Run on every way out of a `try`                                          |
| `for`                      | Begin a loop                                                             |
| `while`                    | Begin a while loop                                                       |
| `repeat`                   | Begin a repeat-until loop                                                |
| `until`                    | End condition for repeat loop                                            |
| `break`                    | Exit a loop                                                              |
| `continue`                 | Skip to the next iteration                                               |
| `if / elseif / else / end` | Conditional logic                                                        |
| `match`                    | Begin a pattern-matching expression                                      |
| `case`                     | Introduce a pattern arm inside `match`                                   |
| `when`                     | Attach a guard condition to a `case`, or start a `when(...)` pipeline    |
| `then`                     | Begin a `match` arm body / `if` branch                                   |
| `nil`                      | Absence of value                                                         |
| `true / false`             | Boolean literals                                                         |
| `as`                       | Cast a value, or rename an import                                        |
| `is`                       | Test what a value is at run time: `v is T`, `v is not T`                 |
| `and / or / not`           | Boolean logic                                                            |

### Literals

| Literal                    | Type      | Notes                                     |
| -------------------------- | --------- | ----------------------------------------- |
| `42`                       | `integer` |                                           |
| `0xFF`, `0b1010`           | `integer` | `_` may separate digits: `0xFF_80_00`     |
| `3.14`                     | `float`   |                                           |
| `.5`                       | `float`   | The integer part may be omitted           |
| `10f`, `10F`               | `float`   | Suffix form of `10.0`                     |
| `1e9`, `2e-7`, `6.022E+23` | `float`   | Exponent: ×10ⁿ, always a `float`          |
| `"text"`                   | `string`  |                                           |
| `"${n} HP"`                | `string`  | A value in it; `${x:.2f}` formats it      |
| `[[text]]`                 | `string`  | Taken as written: no escapes, no `${…}`   |
| `true`, `false`            | `boolean` |                                           |
| `nil`                      | —         | Only assignable to a nullable (`T?`) slot |

### Operators

| Operator                                                             | Meaning                                                                                                     |
| -------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------- |
| `?.`                                                                 | Safe member access                                                                                          |
| `?[ ]`                                                               | Safe index                                                                                                  |
| `??`                                                                 | Null coalescing fallback                                                                                    |
| `!`                                                                  | Force unwrap nullable                                                                                       |
| `..`                                                                 | String concatenation                                                                                        |
| `#`                                                                  | Length of a table, string (codepoints) or bytes (bytes)                                                     |
| `==`, `!=`                                                           | Equality checks                                                                                             |
| `>`, `<`, `>=`, `<=`                                                 | Comparisons                                                                                                 |
| `and`, `or`, `not`                                                   | Boolean logic                                                                                               |
| `+`, `-`, `*`, `/`, `%`                                              | Arithmetic (`/` on two `integer`s truncates)                                                                |
| `^`                                                                  | Exponentiation (right-associative, binds tighter than unary `-`)                                            |
| `&`, `\|`, `~`, `<<`, `>>`                                           | Bitwise and / or / xor / shifts — `integer` only                                                            |
| `~a`                                                                 | Bitwise complement (prefix `~`; infix `~` is xor)                                                           |
| `+=`, `-=`, `*=`, `/=`, `%=`, `^=`, `..=`, `&=`, `\|=`, `<<=`, `>>=` | Compound assignment (no `~=` — that is Lua's `!=`)                                                          |
| `:`                                                                  | Pipeline stage call inside `when(...)`                                                                      |
| `as`                                                                 | Cast — converts a typed value (`x as integer` truncates toward zero, `n as string` renders), tests an `any` |
| `is`, `is not`                                                       | Type test — `v is T` is a `boolean`, and narrows `v` to `T` where it held                                   |

### Coroutines

| Form                             | Meaning                                                         |
| -------------------------------- | --------------------------------------------------------------- |
| `Coroutine.create(fn(co) … end)` | A new, not-yet-started `Coroutine<T>`; `co` is its `Yielder<T>` |
| `co.yield(v)`                    | Suspend, handing `v` to whoever resumed                         |
| `gen.resume()`                   | Run to the next `yield`; `T?`, `nil` once done or failed        |
| `for v in gen do … end`          | Resume until finished; `v` is a `T`                             |
| `gen.status()`                   | `"suspended"`, `"running"`, `"normal"` or `"dead"`              |
| `gen.isDone()` / `gen.error()`   | Dead yet? / Why it failed, or `nil`                             |

## Grammar

The complete syntax of Saule, in the notation the Lua reference manual uses:
`{a}` means zero or more `a`, `[a]` means an optional `a`, `|` separates
alternatives, and quoted text is literal. Names in `Title` case are lexical
tokens defined at the end.

It is transcribed from the recursive-descent parser in `crates/saule-parser`,
so it describes what the compiler actually accepts — including the corners the
guide simplifies.

### Chunks and statements

```ebnf
chunk ::= {stat}

stat ::= ';'
       | local
       | const
       | assign
       | compoundAssign
       | exp
       | if
       | while
       | repeat
       | forNum
       | forIn
       | try
       | 'return' [explist]
       | 'throw' exp
       | 'break'
       | 'continue'
       | decl

local  ::= 'local' nameDecl {',' nameDecl} ['=' explist]
const  ::= 'const' nameDecl '=' exp
assign ::= exp {',' exp} '=' explist

compoundAssign ::= exp compoundOp exp
compoundOp     ::= '+=' | '-=' | '*=' | '/=' | '%=' | '^=' | '..='
                 | '&=' | '|=' | '<<=' | '>>='

if     ::= 'if' exp 'then' chunk
           {'elseif' exp 'then' chunk}
           ['else' chunk] 'end'
while  ::= 'while' exp 'do' chunk 'end'
repeat ::= 'repeat' chunk 'until' exp
forNum ::= 'for' nameDecl '=' exp ',' exp [',' exp] 'do' chunk 'end'
forIn  ::= 'for' nameDecl {',' nameDecl} 'in' exp 'do' chunk 'end'
try    ::= 'try' chunk {'catch' Name ':' type chunk} ['finally' chunk] 'end'

nameDecl ::= Name [':' type]
explist  ::= exp {',' exp}
```

An assignment target is parsed as a full expression; whether it is something
that can actually be assigned to is decided later, by the semantic pass.

An `exp` statement has to do something with its value dropped: it is a
call, a `when(…):stage()` pipeline or a `match`, as in Lua. A name, a field,
an index, a literal or an operator alone on a line is a compile error, `this
statement does nothing`. Two places keep the value, so a bare expression is
right there: the last statement of a block-bodied `match` arm, which is the
arm's value, and the last top-level statement of a module, which the REPL
prints and an embedder gets back from running it.

### Declarations

```ebnf
decl ::= ['export'] (function | class | interface | enum | alias)
       | 'export' nameDecl ['=' exp]
       | 'export' 'const' nameDecl '=' exp
       | 'local' function
       | import

alias     ::= 'type' Name ['<' Name {',' Name} '>'] '=' type

function  ::= 'fn' Name [typeParams] params ['->' type] chunk 'end'

class     ::= 'class' Name [typeParams]
              ['extends' Name [typeArgs]]
              ['implements' Name [typeArgs] {',' Name [typeArgs]}]
              {member} 'end'
member    ::= modifiers (method | field)
modifiers ::= {'static' | 'local' | 'const'}    -- each at most once, in any order
method    ::= 'fn' Name [typeParams] params ['->' type] chunk 'end'    -- never after 'const'
field     ::= Name ':' type ['=' exp]           -- a 'static const' needs its '= exp'

interface ::= 'interface' Name [typeParams]
              ['extends' Name [typeArgs] {',' Name [typeArgs]}]
              {methodSig} 'end'
methodSig ::= 'fn' Name [typeParams] params ['->' type]

enum      ::= 'enum' Name [typeParams] {variant} {enumMethod} 'end'
variant   ::= [','] Name ['=' exp | params]
enumMethod::= 'fn' Name params ['->' type] chunk 'end'

import    ::= 'import' ('*' | importName {',' importName})
              'from' (String | Name {'.' Name})
importName::= Name ['as' Name]

params ::= '(' [param {',' param}] ')'
param  ::= ['...'] (Name | 'self') [':' type] ['=' exp]
```

`export` applies only to the declaration forms listed; there is no
`export local`. An `alias` is a top-level declaration only, and its type
parameters are bare names: they take no bounds. On a declared `fn` or method every parameter needs its type —
the `[':' type]` above is optional only inside a lambda, where the target type
supplies it, and on `self`, which is typed as the enclosing class.

### Types

```ebnf
type      ::= baseType {suffix}
suffix    ::= '?'
            | '[' {','} ']'
baseType  ::= Name [typeArgs]
            | 'table' '<' type [',' type] '>'
            | 'nil'
            | 'fn' '(' [type {',' type}] ')' '->' type
            | '(' [type {',' type}] ')'

typeArgs   ::= '<' type {',' type} '>'
typeParams ::= '<' typeParam {',' typeParam} '>'
typeParam  ::= Name [':' Name [typeArgs]]
```

Suffixes are applied in the order written, so `T?[]` and `T[]?` differ. An
`'[' {','} ']'` suffix is sugar: it wraps the type in `table<integer, …>` once
per dimension, one more than the number of commas. Only an empty bracket
group is a suffix — a `[` holding anything else opens an index expression,
which is what keeps `x as T[1]` reading as a cast followed by an index.

`typeParams` **declares** — each entry is a bare name that stands for whatever
the user of the declaration picks. `typeArgs` **applies** — each entry is a
type, filling one of those slots. `Name typeArgs` in a type position is a
generic application: `Box<integer>`, `Result<string>`, `Repository<Player>`.
The count has to match what the named declaration declares, and `table<K, V>`
is its own form rather than an application of a `table` declaration.

A parenthesised list of one type is just grouping; two or more is a tuple,
which is how a function returning multiple values states its return type.
`table<V>` is the array form and `table<K, V>` the map form; `V[]` is a third
spelling of the array form — see [Array Suffixes](#array-suffixes).

### Expressions

Written as a precedence ladder, loosest binding first, because that is how the
parser reads them. Each level is left-associative unless marked otherwise.

```ebnf
exp        ::= orExp
orExp      ::= andExp {'or' andExp}
andExp     ::= eqExp {'and' eqExp}
eqExp      ::= cmpExp {('==' | '!=') cmpExp}
cmpExp     ::= borExp {('<' | '<=' | '>' | '>=') borExp | 'is' ['not'] type}
borExp     ::= bxorExp {'|' bxorExp}
bxorExp    ::= bandExp {'~' bandExp}
bandExp    ::= shiftExp {'&' shiftExp}
shiftExp   ::= coalesce {('<<' | '>>') coalesce}
coalesce   ::= concat ['??' coalesce]                    (* right *)
concat     ::= additive ['..' concat]                    (* right *)
additive   ::= multiply {('+' | '-') multiply}
multiply   ::= unary {('*' | '/' | '%') unary}
unary      ::= ('-' | 'not' | '#' | '~') unary | power
power      ::= cast ['^' unary]                          (* right *)
cast       ::= postfix {'as' type}
postfix    ::= primary {suffix}

suffix ::= '.' (Name | 'super')
         | '?.' Name
         | '[' exp ']'
         | '?[' exp ']'
         | [typeArgs] args
         | 'do' [params ['->' type]] chunk 'end'
         | '!'

args ::= '(' [arg {',' arg}] ')'
arg  ::= [Name ':'] exp
       | '...' exp                  -- a spread: last, into a '...' parameter

primary ::= Numeral | String | 'true' | 'false' | 'nil' | 'self'
          | Name
          | table
          | lambda
          | match
          | pipeline
          | '(' exp ')'

table ::= '{' [entry {',' entry} [',']] '}'
entry ::= Name ':' exp | String ':' exp | '[' exp ']' ':' exp | exp

lambda ::= 'fn' params ['->' type] chunk 'end'
         | '(' [param {',' param}] ')' ['->' type] '=>' exp
         | Name '=>' exp

match   ::= 'match' exp {arm} 'end'
arm     ::= 'case' pattern ['when' exp] 'then' (exp | chunk)
pattern ::= 'nil' | 'true' | 'false' | ['-'] Numeral | String
          | '_'
          | Name
          | Name '.' Name ['(' [pattern {',' pattern}] ')']
          | '(' [pattern {',' pattern}] ')'

pipeline ::= 'when' '(' exp ')' stage {stage}
stage    ::= ':' Name [typeArgs] args
```

Four parts of this need a word of explanation.

**`^` binds tighter than unary minus**, as in Lua: `-2 ^ 2` is `-(2 ^ 2)`, and
because the right operand is itself `unary`, `2 ^ -1` parses.

**The bitwise rungs sit where Lua 5.3 puts them** — just above comparison, in
the order `|`, `~`, `&`, shifts — so `flags & mask != 0` masks before it
compares, and `..`, `+` and `*` all bind tighter than a shift.

**`as` binds tighter than every binary operator but looser than the postfix
chain.** So `y as integer ?? 0` casts before it coalesces, and
`obj.field() as string` casts the call's result rather than the callee.

**The `do … end` suffix is the trailing-block form**, sugar for passing a
lambda as the final positional argument: `Panel(title: "x") do … end` is
`Panel(title: "x", fn() … end)`. It attaches only to something that is already
a call, and it is suppressed while parsing the header of a `while` or `for`,
where a `do` closes the header instead. Parenthesising re-enables it:
`while (next() do … end) do … end`.

There is no `obj:method()` call form. A method call is `obj.method()`; `:`
appears only in type ascriptions, named arguments, table keys, type-parameter
bounds, `catch` bindings, and pipeline stages.

### Lexical elements

```ebnf
Name    ::= ('_' | letter) {'_' | letter | digit}
Numeral ::= integer | float
integer ::= digit {digit}
          | '0' ('x' | 'X') hexDigit {'_' | hexDigit}
          | '0' ('b' | 'B') binDigit {'_' | binDigit}
float   ::= digit {digit} '.' digit {digit} [exponent] [fSuffix]
          | '.' digit {digit} [exponent] [fSuffix]
          | digit {digit} exponent [fSuffix]
          | digit {digit} fSuffix
exponent::= ('e' | 'E') ['+' | '-'] digit {digit}
fSuffix ::= 'f' | 'F'
String  ::= '"' {stringChar | escape | value} '"'
          | "'" {stringChar | escape | value} "'"
          | longOpen {any} longClose   -- closed by the first longClose with as many '='
value   ::= '${' exp [':' format] '}'
format  ::= {'-' | '+' | ' ' | '0' | '#'} {digit} ['.' {digit}] formatLetter
formatLetter ::= 'd' | 'i' | 'x' | 'X' | 'o' | 'c' | 'f' | 'e' | 'g' | 's'
escape  ::= '\n' | '\t' | '\r' | '\0' | '\\' | '\"' | "\'" | '\$'
          | '\x' hexDigit hexDigit
          | '\u' '{' hexDigit {hexDigit} '}'
longOpen  ::= '[' {'='} '['
longClose ::= ']' {'='} ']'
comment ::= '--' {any} newline | '--' longOpen {any} longClose
```

`Name` is ASCII only, and excludes the keywords:

```
and       as        break     case      catch     class     continue  do
else      elseif    end       enum      export    extends   false     finally
fn        for       from      if        implements import    in        interface
local
match     nil       not       or        repeat    return    self      static
super     then      throw     true      try       until     when      while
```

Strings take either quote style, and only the delimiter that opened one closes
it — so `'he said "hi"'` needs no escaping. The escapes above are the only ones
recognised; anything else after a backslash is an error. `\x` takes exactly two
hex digits and `\u` one to six in braces, and both name a **codepoint** rather
than a byte, since a `string` is always valid UTF-8. `_` groups digits in
hex and binary literals only. An `exponent` makes the literal a `float`
whatever the mantissa looks like, and its digits are required, so `1e` is `1`
followed by the name `e`. There is no octal form, and no exponent or `f`
suffix on a hex literal (`0xFF_80f` and `0x1e9` are each one hexadecimal
integer, since `f` and `e` are hex digits there).

Whitespace and comments separate tokens and are otherwise insignificant. `;` is
a separator, never a statement: it is accepted between statements, at the end of
a block, and at the end of a file, and is never required anywhere.
