---
title: "Prelude (always in scope)"
description: "These names are bound at the top of every module — no import required, for these or for any of the static classes below them."
sidebar:
  order: 1
---

<!-- Generated from DOCS.md by `npm run sync-docs`. Edit that file, not this one. -->

These names are bound at the top of every module — no import required, for
these or for any of the static classes below them.

### Printing

<div class="api-list">
<details class="api-entry" id="print">
<summary><code class="api-sig"><span class="sig-fn">print</span><span class="sig-punct">(</span><span class="sig-punct">...</span><span class="sig-type">any</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


Writes its arguments to stdout separated by **tabs**, with no trailing
newline. Each is rendered as `tostring` would.

```saule
print("a", "b", "c")
print("\n")                   -- a	b	c

-- Any type, not just strings.
print(1, 2.5, true, nil)
print("\n")                   -- 1	2.5	true	nil
```


</details>
</div>

<div class="api-list">
<details class="api-entry" id="println">
<summary><code class="api-sig"><span class="sig-fn">println</span><span class="sig-punct">(</span><span class="sig-punct">...</span><span class="sig-type">any</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


The same, with a trailing newline. This is the one to reach for.

```saule
println("hello")              -- hello
println(1, "two", 3.0)        -- 1	two	3.0
println()                     -- an empty line
```


</details>
</div>

<div class="api-list">
<details class="api-entry" id="printf">
<summary><code class="api-sig"><span class="sig-fn">printf</span><span class="sig-punct">(</span><span class="sig-param">fmt</span><span class="sig-punct">:</span> <span class="sig-type">string</span><span class="sig-punct">,</span> <span class="sig-punct">...</span><span class="sig-type">any</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


Formats like [`String.format`](/saule/stdlib/string/#string-format) and writes the result to
stdout, with **no** trailing newline.

```saule
printf("%s scored %d\n", "Ada", 98)       -- Ada scored 98
printf("%.2f%%\n", 99.5)                  -- 99.50%

-- No newline unless one is written.
printf("a")
printf("b\n")                             -- ab
```


</details>
</div>

### Inspecting a value

<div class="api-list">
<details class="api-entry" id="tostring">
<summary><code class="api-sig"><span class="sig-fn">tostring</span><span class="sig-punct">(</span><span class="sig-param">v</span><span class="sig-punct">:</span> <span class="sig-type">any</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-type">string</span></code></summary>


A readable rendering of any value. For a class instance implementing
[`OpToString`](/saule/stdlib/prelude-always-in-scope/#prelude-interfaces) this calls its `toString()`; `print`,
`println` and `..` all render the same way.

```saule
println(tostring(42))             -- 42
println(tostring(2.5))            -- 2.5
println(tostring(true))           -- true
println(tostring(nil))            -- nil
println(tostring({1, 2}))         -- {1, 2}

-- Which is what `..` uses, so this is rarely needed explicitly.
println("n = " .. 42)             -- n = 42
```


</details>
</div>

<div class="api-list">
<details class="api-entry" id="typeof">
<summary><code class="api-sig"><span class="sig-fn">typeof</span><span class="sig-punct">(</span><span class="sig-param">v</span><span class="sig-punct">:</span> <span class="sig-type">any</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-type">string</span></code></summary>


The name of what a value is, as text: `"integer"`, `"float"`, `"string"`,
`"boolean"`, `"nil"`, `"function"`, `"table"`, or the class name for an
instance.

To ask whether a value is one particular type, write
[`v is T`](/saule/language/types/#testing-a-type-with-is) instead: `if v is string
then … end` is checked by the compiler and narrows `v` inside the branch,
which comparing names cannot do. `typeof` is for the two things `is` does not
cover — putting the name in a message, and asking whether two values are the
same kind of thing.

`"function"` is a runtime tag covering every callable — it is not a type that
can be written, since a function's type is its signature, `fn(A) -> R`.

```saule
println(typeof(42))             -- integer
println(typeof(2.5))            -- float
println(typeof("hi"))           -- string
println(typeof(true))           -- boolean
println(typeof(nil))            -- nil
println(typeof({1}))            -- table
println(typeof(println))        -- function

-- An instance reports its own class, not a parent's.
class Point
    x: integer = 0
end
class Pixel extends Point
end
println(typeof(Pixel()))        -- Pixel
println(Pixel() is Point)       -- true: `is` follows the hierarchy

-- In a message.
fn expectString(v: any) -> string
    if v is string then
        return v
    end
    return "expected a string, got " .. typeof(v)
end
println(expectString(3))        -- expected a string, got integer

-- Are these two the same kind of thing?
println(typeof(Point()) == typeof(Pixel()))   -- false
```


</details>
</div>

### Testing

What `saule test` runs; see the Testing section of `LANGUAGE.md` for the whole of
it. Outside `saule test`, declaring a test only records it.

<div class="api-list">
<details class="api-entry" id="test">
<summary><code class="api-sig"><span class="sig-fn">test</span><span class="sig-punct">(</span><span class="sig-param">name</span><span class="sig-punct">:</span> <span class="sig-type">string</span><span class="sig-punct">,</span> <span class="sig-param">body</span><span class="sig-punct">:</span> <span class="sig-kw">fn</span><span class="sig-punct">(</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


Declares a test: `test "adds a place" do … end`.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="describe">
<summary><code class="api-sig"><span class="sig-fn">describe</span><span class="sig-punct">(</span><span class="sig-param">name</span><span class="sig-punct">:</span> <span class="sig-type">string</span><span class="sig-punct">,</span> <span class="sig-param">body</span><span class="sig-punct">:</span> <span class="sig-kw">fn</span><span class="sig-punct">(</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


Groups the tests and hooks declared in `body`, which runs at once:
`describe "Places" do … end`. Groups nest.

#### `before(body: fn() -> nil) -> nil` / `after(body: fn() -> nil) -> nil`

A block run ahead of, or after, every test of the group it is declared in,
and of the groups inside that one. An `after` block runs even when the test
failed.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="mock-of">
<summary><code class="api-sig"><span class="sig-fn">Mock.of</span><span class="sig-punct">(</span><span class="sig-param">class</span><span class="sig-punct">:</span> <span class="sig-type">any</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-type">any</span></code></summary>


A stand-in for an instance of `class`, a class or an interface, an
`extern interface` included: to the checker it is that type. Every method
answers `nil` until told otherwise, and every call is kept. See Mocks in the
Testing section of `LANGUAGE.md`.

```saule
local forecasts: Forecasts = Mock.of(Forecasts)
```


</details>
</div>

<div class="api-list">
<details class="api-entry" id="mock-stub">
<summary><code class="api-sig"><span class="sig-fn">Mock.stub</span><span class="sig-punct">(</span><span class="sig-param">mock</span><span class="sig-punct">:</span> <span class="sig-type">any</span><span class="sig-punct">,</span> <span class="sig-param">method</span><span class="sig-punct">:</span> <span class="sig-type">string</span><span class="sig-punct">,</span> <span class="sig-param">value</span><span class="sig-punct">:</span> <span class="sig-type">any</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


`method` answers `value` from now on.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="mock-on">
<summary><code class="api-sig"><span class="sig-fn">Mock.on</span><span class="sig-punct">(</span><span class="sig-param">mock</span><span class="sig-punct">:</span> <span class="sig-type">any</span><span class="sig-punct">,</span> <span class="sig-param">method</span><span class="sig-punct">:</span> <span class="sig-type">string</span><span class="sig-punct">,</span> <span class="sig-param">handler</span><span class="sig-punct">:</span> <span class="sig-type">any</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


`method` answers what `handler` returns, called with the method's arguments.

```saule
Mock.on(forecasts, "today") do
  return "Sunny"
end
```


</details>
</div>

<div class="api-list">
<details class="api-entry" id="mock-calls">
<summary><code class="api-sig"><span class="sig-fn">Mock.calls</span><span class="sig-punct">(</span><span class="sig-param">mock</span><span class="sig-punct">:</span> <span class="sig-type">any</span><span class="sig-punct">,</span> <span class="sig-param">method</span><span class="sig-punct">:</span> <span class="sig-type">string</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-type">table</span><span class="sig-punct">&lt;</span><span class="sig-type">table</span><span class="sig-punct">&lt;</span><span class="sig-type">any</span><span class="sig-punct">&gt;</span><span class="sig-punct">&gt;</span></code></summary>


The calls made to `method` so far, oldest first, each the table of its
arguments.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="mock-reset">
<summary><code class="api-sig"><span class="sig-fn">Mock.reset</span><span class="sig-punct">(</span><span class="sig-param">mock</span><span class="sig-punct">:</span> <span class="sig-type">any</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


Forget the calls kept and the answers given.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="fake-clock">
<summary><code class="api-sig"><span class="sig-fn">Fake.clock</span><span class="sig-punct">(</span><span class="sig-param">at</span><span class="sig-punct">:</span> <span class="sig-type">integer</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


From now until the test ends, `Os.time`, `Os.timeMillis`, `Os.clock` and the
current time of `Os.date` read `at`, in seconds since 1970 (an `integer` or a
`float`), and `Os.sleep` moves it on and returns at once.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="fake-advance">
<summary><code class="api-sig"><span class="sig-fn">Fake.advance</span><span class="sig-punct">(</span><span class="sig-param">seconds</span><span class="sig-punct">:</span> <span class="sig-type">integer</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


Moves the fake clock on by `seconds` (an `integer` or a `float`).


</details>
</div>

<div class="api-list">
<details class="api-entry" id="fake-command">
<summary><code class="api-sig"><span class="sig-fn">Fake.command</span><span class="sig-punct">(</span><span class="sig-param">program</span><span class="sig-punct">:</span> <span class="sig-type">string</span><span class="sig-punct">,</span> <span class="sig-param">answer</span><span class="sig-punct">:</span> <span class="sig-type">any</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


`Os.spawn`, `Os.capture` and `Os.execute` of `program` do not start it.
`answer` is the text it prints, or a function given its arguments that
returns the text, or an exit code, the text and the error text. Once a test
fakes one program, starting any other fails the test.

```saule
Fake.command("curl", fn(args: table<string>) -> (integer, string, string)
  return 0, "{\"temperature\": -3}", ""
end)
```


</details>
</div>

<div class="api-list">
<details class="api-entry" id="fake-allow">
<summary><code class="api-sig"><span class="sig-fn">Fake.allow</span><span class="sig-punct">(</span><span class="sig-param">program</span><span class="sig-punct">:</span> <span class="sig-type">string</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


Lets the real `program` run in a test that fakes others.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="fake-home">
<summary><code class="api-sig"><span class="sig-fn">Fake.home</span><span class="sig-punct">(</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-type">string</span></code></summary>


A new, empty folder as `HOME` (and `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME`, `XDG_STATE_HOME`, `USERPROFILE`) until
the test ends, when it is removed; answers its path.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="expect">
<summary><code class="api-sig"><span class="sig-param">expect</span><span class="sig-punct">&lt;</span><span class="sig-type">T</span><span class="sig-punct">&gt;</span><span class="sig-punct">(</span><span class="sig-param">value</span><span class="sig-punct">:</span> <span class="sig-type">T</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-type">Expectation</span><span class="sig-punct">&lt;</span><span class="sig-type">T</span><span class="sig-punct">&gt;</span></code></summary>


The checks a test makes. Each fails the test, showing both values, when it
does not hold; `.not` turns each around.

```saule
test "checks" do
  expect(1 + 2).toBe(3)
  expect({1, 2}).toEqual({1, 2})
  expect("Kaunas").toHaveLength(6)
  expect("Kaunas").not.toContain("Vilnius")
  expect(0.1 + 0.2).toBeNear(0.3)
  expect(fn() error("no network") end).toThrow("network")
end
```


</details>
</div>

<div class="api-list">
<details class="api-entry" id="expectation-not">
<summary><code class="api-sig"><span class="sig-fn">Expectation.not</span><span class="sig-punct">:</span> <span class="sig-type">Expectation</span><span class="sig-punct">&lt;</span><span class="sig-type">T</span><span class="sig-punct">&gt;</span></code></summary>


The same checks, each turned around: `expect(x).not.toBe(0)`.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="expectation-tobe">
<summary><code class="api-sig"><span class="sig-fn">Expectation.toBe</span><span class="sig-punct">(</span><span class="sig-param">expected</span><span class="sig-punct">:</span> <span class="sig-type">T</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


The value is `expected`: equal, for strings, numbers and the like; the same
object, for tables and instances.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="expectation-toequal">
<summary><code class="api-sig"><span class="sig-fn">Expectation.toEqual</span><span class="sig-punct">(</span><span class="sig-param">expected</span><span class="sig-punct">:</span> <span class="sig-type">any</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


The value is equal to `expected` all the way down: tables item by item,
instances field by field, enum values by variant and payload.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="expectation-tobenil">
<summary><code class="api-sig"><span class="sig-fn">Expectation.toBeNil</span><span class="sig-punct">(</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


The value is `nil`.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="expectation-tobetrue">
<summary><code class="api-sig"><span class="sig-fn">Expectation.toBeTrue</span><span class="sig-punct">(</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


The value is `true`.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="expectation-tobefalse">
<summary><code class="api-sig"><span class="sig-fn">Expectation.toBeFalse</span><span class="sig-punct">(</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


The value is `false`.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="expectation-tobenear">
<summary><code class="api-sig"><span class="sig-fn">Expectation.toBeNear</span><span class="sig-punct">(</span><span class="sig-param">expected</span><span class="sig-punct">:</span> <span class="sig-type">float</span><span class="sig-punct">,</span> <span class="sig-param">within</span><span class="sig-punct">:</span> <span class="sig-type">float</span><span class="sig-punct">?</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


The value is a number at most `within` (0.000001 if not given) from
`expected`.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="expectation-tobegreaterthan">
<summary><code class="api-sig"><span class="sig-fn">Expectation.toBeGreaterThan</span><span class="sig-punct">(</span><span class="sig-param">other</span><span class="sig-punct">:</span> <span class="sig-type">T</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


The value is greater than `other`. `toBeLessThan`, `toBeAtLeast` and
`toBeAtMost` compare so too.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="expectation-tobelessthan">
<summary><code class="api-sig"><span class="sig-fn">Expectation.toBeLessThan</span><span class="sig-punct">(</span><span class="sig-param">other</span><span class="sig-punct">:</span> <span class="sig-type">T</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


The value is less than `other`.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="expectation-tobeatleast">
<summary><code class="api-sig"><span class="sig-fn">Expectation.toBeAtLeast</span><span class="sig-punct">(</span><span class="sig-param">other</span><span class="sig-punct">:</span> <span class="sig-type">T</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


The value is `other` or greater.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="expectation-tobeatmost">
<summary><code class="api-sig"><span class="sig-fn">Expectation.toBeAtMost</span><span class="sig-punct">(</span><span class="sig-param">other</span><span class="sig-punct">:</span> <span class="sig-type">T</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


The value is `other` or less.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="expectation-tocontain">
<summary><code class="api-sig"><span class="sig-fn">Expectation.toContain</span><span class="sig-punct">(</span><span class="sig-param">item</span><span class="sig-punct">:</span> <span class="sig-type">any</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


The value is a string holding `item`, or a table with an item equal to it.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="expectation-tohavelength">
<summary><code class="api-sig"><span class="sig-fn">Expectation.toHaveLength</span><span class="sig-punct">(</span><span class="sig-param">length</span><span class="sig-punct">:</span> <span class="sig-type">integer</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


The value is a string of `length` characters, or a table or bytes of that
length.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="expectation-tomatch">
<summary><code class="api-sig"><span class="sig-fn">Expectation.toMatch</span><span class="sig-punct">(</span><span class="sig-param">pattern</span><span class="sig-punct">:</span> <span class="sig-type">string</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


The value is a string a `String.match` pattern finds a match in.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="expectation-tothrow">
<summary><code class="api-sig"><span class="sig-fn">Expectation.toThrow</span><span class="sig-punct">(</span><span class="sig-param">expected</span><span class="sig-punct">:</span> <span class="sig-type">any</span><span class="sig-punct">?</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


The value is a function that fails when called: with an error class, by
throwing one of that class or a subclass; with a string, with that text in
its message.


</details>
</div>

### Failing

<div class="api-list">
<details class="api-entry" id="assert">
<summary><code class="api-sig"><span class="sig-param">assert</span><span class="sig-punct">&lt;</span><span class="sig-type">T</span><span class="sig-punct">&gt;</span><span class="sig-punct">(</span><span class="sig-param">v</span><span class="sig-punct">:</span> <span class="sig-type">T</span><span class="sig-punct">?</span><span class="sig-punct">,</span> <span class="sig-param">msg</span><span class="sig-punct">:</span> <span class="sig-type">string</span><span class="sig-punct">?</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-type">T</span></code></summary>


If `v` is truthy, answers it with the nullability stripped. Otherwise throws
`msg`, which defaults to `"assertion failed"`.

The stripping is the point: `assert` is how a `T?` becomes a `T` when failing
is preferable to handling the absence.

```saule
local maybe: string? = "present"
local definite: string = assert(maybe)
println(definite)                     -- present

-- It answers the value, so it composes inline.
println(String.upper(assert(maybe)))  -- PRESENT

-- A failure is a runtime error: it ends the program unless a
-- `catch e: RuntimeError` takes it. Use `assert` where failing is the
-- intended outcome, and `??` or a `nil` check where it is not.
local fallback: string = maybe ?? "default"
println(fallback)                     -- present
```


</details>
</div>

<div class="api-list">
<details class="api-entry" id="error">
<summary><code class="api-sig"><span class="sig-fn">error</span><span class="sig-punct">(</span><span class="sig-param">msg</span><span class="sig-punct">:</span> <span class="sig-type">string</span><span class="sig-punct">,</span> <span class="sig-param">level</span><span class="sig-punct">:</span> <span class="sig-type">integer</span><span class="sig-punct">?</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


Raises `msg` as a runtime error. Uncaught, it ends the program: the message
is shown exactly as written, followed by the stack trace. Present for
familiarity with Lua.

`level` says whose line the error points at, as in Lua: `1` (the default)
is the `error` call itself, `2` the call into the function that raised it,
`3` the call one further out. A function that checks its arguments raises
at level 2, so the error lands on the line that passed the bad value rather
than on the check. A level deeper than the stack points at the outermost
call. A level below 1 is itself an error. The stack trace is the same at any
level.

```saule
fn sqrtOf(n: float) -> float
    if n < 0.0 then
        error("sqrtOf needs a non-negative number, got " .. n, 2)
    end
    return Math.sqrt(n)
end

println(sqrtOf(4.0))             -- 2.0
```

**It is not the same as `throw`.** `throw` takes an [`Error`](/saule/stdlib/prelude-always-in-scope/#error) the
program made, of whatever class it chose, and a `catch` for that class takes
it. `error` raises a [`RuntimeError`](/saule/stdlib/prelude-always-in-scope/#runtimeerror) whose `message` is
`msg`. Use `throw` for a failure the program is meant to handle, and `error`
where something is wrong with the program itself.

```saule
class Refused extends Error
end

-- `throw` is caught as the error thrown.
try
    throw Refused("handled")
catch e: Refused
    println(e.message)           -- handled
end

-- `error` is caught as a `RuntimeError`.
try
    error("stops here")
catch e: RuntimeError
    println(e.message)           -- stops here
end
println("still running")         -- still running
```


</details>
</div>

<div class="api-list">
<details class="api-entry" id="error-2">
<summary><code class="api-sig"><span class="sig-type">Error</span></code></summary>


The class of everything that is thrown. It is in every program, with nothing
to import.

| Member | Type | |
| --- | --- | --- |
| `message` | `string` | What went wrong |
| `Error(message: string)` | constructor | An error saying `message` |

A program's own errors extend it, and `catch e: Error` takes any of them.
`tostring(e)` is the error's class, `: `, and the message. The name cannot be
declared again, and neither can `RuntimeError`. See
[Language guide §The Error Class](/saule/language/error-handling/#the-error-class).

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

try
    throw Refused("the account is frozen", 423)
catch e: NotFound
    println("missing: " .. e.message)
catch e: Refused
    println(e.message .. " (" .. e.code .. ")")   -- the account is frozen (423)
catch e: Error
    println(e)
end
```


</details>
</div>

<div class="api-list">
<details class="api-entry" id="runtimeerror">
<summary><code class="api-sig"><span class="sig-type">RuntimeError</span></code></summary>


What a `catch` receives for a failure the program did not `throw`: `error`,
a failed `assert`, an integer divided by zero, a `!` on `nil`, a read of a
table element that is not there, a built-in function refusing its argument.
It extends [`Error`](/saule/stdlib/prelude-always-in-scope/#error), so `catch e: Error` takes it too.

| Field | Type | |
| --- | --- | --- |
| `message` | `string` | What went wrong, as the first line of the uncaught error would say it |

The runtime makes one; a program catches it. `tostring(e)` is
`RuntimeError: ` followed by the message. See
[Language guide §Runtime Errors](/saule/language/error-handling/#runtime-errors).

```saule
try
    local xs: integer[] = {1, 2, 3}
    println(xs[10] + 1)
catch e: RuntimeError
    println(e.message)           -- the table has no element at 10
end
```

Conversion between types is the `as` cast, not a function — `3.9 as integer`,
`n as string`, `"42" as integer` (which is `integer?`, since the text may hold
no number). See [Language guide §Casting](/saule/language/types/#casting).


</details>
</div>

### Prelude interfaces

These interfaces are in scope everywhere too, so a class can implement them
without an import. They carry no behaviour of their own — each one is a
contract the language itself looks for, and implementing it is how a class
opts into a piece of syntax that would otherwise be refused.

#### Operators

One row per operator. The method is what is written; the interface is what is
listed in `implements` so the compiler knows to look for it.

| Operator | Interface | Method to define |
| --- | --- | --- |
| `a + b` | `OpAdd<T, R>` | `fn add(other: T) -> R` |
| `a - b` | `OpSub<T, R>` | `fn sub(other: T) -> R` |
| `a * b` | `OpMul<T, R>` | `fn mul(other: T) -> R` |
| `a / b` | `OpDiv<T, R>` | `fn div(other: T) -> R` |
| `a % b` | `OpMod<T, R>` | `fn mod(other: T) -> R` |
| `a ^ b` | `OpPow<T, R>` | `fn pow(other: T) -> R` |
| `a & b` | `OpBAnd<T, R>` | `fn band(other: T) -> R` |
| `a \| b` | `OpBOr<T, R>` | `fn bor(other: T) -> R` |
| `a ~ b` | `OpBXor<T, R>` | `fn bxor(other: T) -> R` |
| `a << b` | `OpShl<T, R>` | `fn shl(other: T) -> R` |
| `a >> b` | `OpShr<T, R>` | `fn shr(other: T) -> R` |
| `-a` | `OpNeg<R>` | `fn neg() -> R` |
| `~a` | `OpBNot<R>` | `fn bnot() -> R` |
| `#a` | `OpLen` | `fn len() -> integer` |
| `a .. b` | `OpConcat<T, R>` | `fn concat(other: T) -> R` |
| `a == b`, `a != b` | `OpEq<T>` | `fn equals(other: T) -> boolean` |
| `a < b`, `a <= b`, `a > b`, `a >= b` | `OpCompare<T>` | `fn compare(other: T) -> integer` |
| `a[k]` | `OpIndex<K, V>` | `fn index(key: K) -> V` |
| `a[k] = v` | `OpNewIndex<K, V>` | `fn newIndex(key: K, value: V) -> nil` |

`compare` answers the way C's `strcmp` does: negative when `self` sorts first,
zero when they tie, positive when `other` does. `OpIndex` / `OpNewIndex` are
Saule's `__index` / `__newindex`.

#### Everything else

| Syntax it enables | Interface | Method to define |
| --- | --- | --- |
| `for v in instance do` | `Iterable<T>` | `fn iter() -> fn() -> T?` |
| `for k, v in instance do` | `Iterable2<K, V>` | `fn iter() -> fn() -> (K?, V?)` |
| `tostring(a)`, `print(a)`, `a .. b` | `OpToString` | `fn toString() -> string` |
| `local a: C = value` | `Assignable<T>` | `static fn of(value: T) -> C` |

`Assignable` is the odd one: it lets a bare `T` fill a `C`-typed slot, with
`C.of` doing the conversion at the point of assignment.

#### Where the standard library looks for them

Implementing one of these does not only change what the implementing code can write —
parts of the library consult them too, which is usually the reason to bother:

| Interface | What starts working |
| --- | --- |
| `OpEq<T>` | `Table.contains`, `Table.indexOf` and `Iter.unique` compare with `==`, so they match by the class's rule rather than by identity |
| `OpCompare<T>` | `Iter.sortBy` orders with `<`; `Table.sort` takes a comparator directly and needs no interface |
| `OpToString` | `tostring`, `print`, `println`, `String.join` and `Table.concat` all render through it |
| `Iterable<T>` | `Iter.collect(instance.iter())` drains it into a table, which is how an instance reaches the `Iter` combinators |
| `OpLen` | `#instance` |

#### A worked example

A money type that adds, sorts and prints — three interfaces, three methods:

```saule
class Money implements OpAdd<Money, Money>, OpCompare<Money>, OpToString
    local cents: integer

    fn init(cents: integer)
        self.cents = cents
    end

    fn add(other: Money) -> Money
        return Money(self.cents + other.cents)
    end

    fn compare(other: Money) -> integer
        return self.cents - other.cents
    end

    fn toString() -> string
        return "$" .. (self.cents / 100) .. "." .. String.padStart(tostring(self.cents % 100), 2, "0")
    end
end

local prices: table<Money> = {Money(1250), Money(399), Money(8000)}

-- `+` is `add`, and `tostring` is `toString`.
println(tostring(prices[1]! + prices[2]!))      -- $16.49

-- `Iter.sortBy` orders with `<`, which is `compare`.
local cheapest: Money = Iter.sortBy(prices, p => p)[1]!
println(tostring(cheapest))                     -- $3.99
```

The `<T>` on these is a real type argument, checked like any other: `OpAdd`
takes two (the operand and the result), `OpEq` one, `OpLen` none — supplying
the wrong number is an error rather than being ignored. See
[Custom Iterable](/saule/language/interfaces/#custom-iterable) and
[Operator Overloading](/saule/language/interfaces/#operator-overloading) for the dispatch
rules, and [Generic Classes](/saule/language/classes/#generic-classes) for declaring
new generic types.

---
