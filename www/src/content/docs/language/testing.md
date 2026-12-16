---
title: "Testing"
description: "saule test runs the tests in every .sau file under tests/, and in any file ending _test.sau in the source directories. A test is a test block, grouped…"
sidebar:
  order: 16
---

<!-- Generated from LANGUAGE.md by `npm run sync-docs`. Edit that file, not this one. -->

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
