# Changelog

Newest first. Releases not listed here had no notes written for them; see
[GitHub Releases](https://github.com/lauriszz123/saule/releases) and the commit
history.

## 26.40

### Added

- **`saule uninstall`, and an uninstaller next to the installer.**
  `curl -fsSL https://lauriszz123.github.io/saule/uninstall.sh | sh`, or
  `irm https://lauriszz123.github.io/saule/uninstall.ps1 | iex` on Windows,
  undoes what the installer did: Saule's files in `SAULE_HOME`, the line in
  each shell profile, the fish snippet, and the entry in the Windows user
  `Path`. The rest of each profile stays exactly as it was, and so does
  anything else in `SAULE_HOME`. A folder with no `saule` in its `bin` is
  left alone. Installed packages go only when confirmed, or with `--yes`
  ([#69](https://github.com/lauriszz123/saule/issues/69)).
- **`saule install --offline`.** Installs what `saule.lock` records from
  what is installed already, for CI or a machine with no network. Each
  package has to be installed at the commit `saule.lock` records; the first
  that is not is named, and nothing is fetched
  ([#82](https://github.com/lauriszz123/saule/issues/82)).
- **A notice when a newer release is out.** Release builds look up the
  remembered channel's newest release in the background, at most once a
  day, and say so once, on stderr: ``notice: saule 26.41 is available (you
  have 26.40). Run `saule upgrade` to install it.`` No command waits for
  the lookup. Nothing is shown in CI, on development builds, when stderr
  is not a terminal, or with `SAULE_NO_UPDATE_CHECK=1`. Built by
  Hexadecimall ([#159](https://github.com/lauriszz123/saule/issues/159)).

### Fixed

- **A name imported by name is the one meant.** After `import shine` and
  `from wm import Node`, `Node` is the project's own class, though Shine
  has a `Node` too and its import comes first. A name a file asks for by
  name now wins over the same name reaching it through `*` or a whole
  module, in the checker and the compiler alike, whichever import is
  written first; `shine.Node` still reaches Shine's. Of two wildcards, the
  first still wins
  ([#178](https://github.com/lauriszz123/saule/issues/178)).
- **A class imported under another name is that class.** After
  `from shine import Graphics, Canvas as Picture`, what the import brings
  in names shine's class `Picture` too, so `Graphics.getCanvas()` fits a
  `Picture?`, and a `Canvas` that another import binds stays another class
  ([#143](https://github.com/lauriszz123/saule/issues/143)).
- **`Table.removeKey` takes out a key in a table's array part.** It did
  nothing for one; the keys after it keep theirs
  ([#169](https://github.com/lauriszz123/saule/issues/169)).
- **A member read or write by name compiles past a chunk's 255th
  constant.** The compiler refused one. It is now `GETFXW` or `SETFXW`,
  with the name in an `EXTRAARG`
  ([#170](https://github.com/lauriszz123/saule/issues/170)).
- **A type in an import's signature is the declaring file's.** Where
  `Maker.made() -> table<Thing>` and the calling file has another `Thing`,
  imported or its own, the result was taken for a table of that one. The
  two are now different types, and a message that mentions both says which
  is which: ``cannot assign value of type `Thing (b/Maker)` to variable of
  type `Thing` ``
  ([#163](https://github.com/lauriszz123/saule/issues/163)).
- **A class's own static called by its bare name is checked.** `show(true)`
  in a class with a `static fn show(title: string)` passed `saule check` and
  went wrong at run time. Its arguments are now checked, and it has the
  static's return type, so `local s: string = show("a")` is no longer
  refused. A top-level `fn` of the same name is no longer mistaken for it,
  and a static field holding a function is checked the same way
  ([#168](https://github.com/lauriszz123/saule/issues/168)).

## 26.39

### Added

- **`test`, `describe`, `before`, `after` and `expect`.** A test reads
  `test "adds a place" do … end`, grouped in `describe` blocks with `before`
  and `after` hooks, and checks with `expect(value).toBe(expected)`,
  `toEqual`, `toContain`, `toThrow(ErrorClass)`, `toThrow("part of the
  message")` and the rest, each turned around with `.not`. A failure shows
  the expected and received values at the failing line. A name called with only a string, or nothing, may leave out the
  parentheses before a trailing block (`view do … end` was an error).
  `fn test_*` tests still run
  ([#144](https://github.com/lauriszz123/saule/issues/144)).
- **`Mock.of(Class)`.** A stand-in for a class in tests. It is the class to
  the checker and at run time, records each call, and answers what
  `Mock.stub` or `Mock.on` set. `Mock.calls` reads the calls back
  ([#145](https://github.com/lauriszz123/saule/issues/145)).
- **Editors see what a test imports from `tests/`.** The language server
  resolves a test's imports as `saule test` does, so a helper in
  `tests/support/` is no longer an error in the editor
  ([#155](https://github.com/lauriszz123/saule/issues/155)).
- **A `throw` through an `extern interface` call can be caught.** A
  method called through one on an object of this process, or on a mock of
  one, ran apart from its caller, and a `throw` it did not catch ended the
  program whatever `try` was around the call. A `Mock.on` function's
  `throw` is the mock's own, to be caught the same way
  ([#154](https://github.com/lauriszz123/saule/issues/154)).
- **`Mock.of` takes an interface.** A mock of an interface, an `extern
  interface` included, has every method it asks for, so a test can stand in
  for a service in another process. A mocked method with a default
  parameter compiles
  ([#153](https://github.com/lauriszz123/saule/issues/153)).
- **`String.format` and `${…}` formats as in C.** The `+`, space and `#`
  flags work (`+5`, ` 5`, `0xff`, `010`), zero padding goes after the sign
  (`-0005`, not `000-5`), `%e` writes its exponent with a sign and two
  digits (`1.2346e+09`) and six places when none are given, and `%g` gives
  six significant digits, as `%f` or `%e` by size, without trailing noughts
  ([#152](https://github.com/lauriszz123/saule/issues/152)).
- **Docs.** The tour, the first-program guide and the quick reference show
  `${…}` in strings, with a format, and the quick reference has rows for an
  interpolated string and a `[[ … ]]` one. The editors page compares running
  tests in VS Code, IntelliJ IDEA and Neovim
  ([#151](https://github.com/lauriszz123/saule/issues/151)).
- **Tests in editors.** `saule test --list` lists each test and group with
  its file and line without running them, `--json` writes one event a line
  for a test explorer, and `--exact` runs one test or group by its full name.
  The language server puts a ▶ over each test and group (and one for the
  whole file), and the outline lists tests inside their groups. Every `Mock`,
  `Fake` and `Expectation` function has hover text and parameter names. The
  website has a Testing page, and the grammar colours `test "name" do`,
  `describe`, `before` and `after` as the calls they are
  ([#150](https://github.com/lauriszz123/saule/issues/150)).
- **Tests import helpers kept in `tests/`** (`from support.Web import Web`)
  ([#149](https://github.com/lauriszz123/saule/issues/149)).
- **`saule test --update-snapshots`**, and libraries can tell they run
  under test: `SAULE_TEST` is `1` and `SAULE_TEST_ROOT` is the project's
  folder ([#148](https://github.com/lauriszz123/saule/issues/148)).
- **`Fake`.** A test fakes the clock (`Fake.clock`, `Fake.advance`, and
  `Os.sleep` then waits for nothing), other programs started through `Os`
  (`Fake.command`, `Fake.allow`), and the home folder (`Fake.home`), and
  everything is undone when the test ends
  ([#146](https://github.com/lauriszz123/saule/issues/146)).
- **`saule test` takes a folder or file inside a project**, and runs its
  tests with the project's sources and dependencies.
- **What a dependency depends on comes with it.** `saule install` installs
  the whole graph: whatever a dependency lists in its own `saule.config`,
  and theirs, recursively, each pinned in `saule.lock`. A project lists only
  what it imports itself. Two projects asking for one package at different
  versions get the higher one. A path dependency on this machine brings its
  own dependencies too; a path inside a fetched package is an error that
  names it. Two packages claiming one import name are told apart with
  `saule install owner@repo --as name`, recorded in the new `aliases:` key
  ([#75](https://github.com/lauriszz123/saule/issues/75)).
- **`saule init --lib` writes a license.** It asks which one (MIT,
  Apache-2.0, BSD-3-Clause, MPL-2.0 or none; MIT by default, and MIT without
  asking where nobody can answer), writes `LICENSE` with the year and
  `git config user.name`, and records `license:` in `saule.config`.
  `--license <id>` skips the question; an app gets one only with it
  ([#81](https://github.com/lauriszz123/saule/issues/81)).
- **Hover and completion read the checker's types.** Where the file checked,
  the language server takes each expression's type from the checker instead
  of working it out again, so a value narrowed by `if a != nil` hovers as
  `integer`, not `integer?`, and a `match` result hovers and completes as
  its type, not `any`. Its own inference is kept for broken code and text
  edited since the last check ([#87](https://github.com/lauriszz123/saule/issues/87)).
- **`Os.date` names months and weekdays**, keeps a 12-hour clock, and drops
  a number's padding with `%-` (`%-d`) ([#156](https://github.com/lauriszz123/saule/issues/156)).
- **`Os.unsetenv`** takes an environment variable away ([#164](https://github.com/lauriszz123/saule/issues/164)).
- **`Os.getAttribute` and `Os.setAttribute`** read and write a file's
  extended attributes (`user.xdg.tags`) ([#165](https://github.com/lauriszz123/saule/issues/165)).
- **`saule test` honours `SAULE_PROFILE`**, sampling the tests as
  `saule run` does ([#160](https://github.com/lauriszz123/saule/issues/160)).

### Fixed

- **Reference cycles through a closure or an enum payload are freed.** A
  closure that captured the object holding it (`b.onClick = fn() … b …
  end`), a closure kept in its own captured variable, and a cycle through an
  enum payload (`n.next = Link.To(n)`) leaked for the life of the program;
  the cycle collector now follows enum payloads, closures and what they
  captured. 200,000 such objects went from 46–65 MB to 12 MB
  ([#89](https://github.com/lauriszz123/saule/issues/89)).
- A block-bodied lambda as the last argument fills the required function
  parameter its position gives it, not a later optional one ([#138](https://github.com/lauriszz123/saule/issues/138)).
- `saule check` reports an import cycle at each import that leads back, as
  `saule run` refuses it ([#139](https://github.com/lauriszz123/saule/issues/139)).
- `saule check` checks enum method bodies, so their errors are reported, and
  `t[k] ?? d` in one answers `d` instead of throwing ([#140](https://github.com/lauriszz123/saule/issues/140)).
- A `match` arm that ends in `throw` leaves the match's type to the other
  arms instead of widening it to `any` ([#141](https://github.com/lauriszz123/saule/issues/141)).
- `String.sub`, `String.byte` and `String.match` on a long non-ASCII string
  no longer cost the whole string on every call ([#142](https://github.com/lauriszz123/saule/issues/142)).
- A test file named after the module it imports (`tests/weather.sau`
  importing `"weather"`) finds the project's module, not itself
  ([#147](https://github.com/lauriszz123/saule/issues/147)).
- `saule check` refuses an instance member read through its class, `self.n`
  in a static function included, which stopped at run time with an internal
  error. A class value is still typed as an instance elsewhere
  ([#157](https://github.com/lauriszz123/saule/issues/157), still open).
- `Fake.home` points `XDG_DATA_HOME`, `XDG_CACHE_HOME` and `XDG_STATE_HOME`
  into the fake home too ([#158](https://github.com/lauriszz123/saule/issues/158)).
- `self.method()` in a static function calls the class's static method
  ([#161](https://github.com/lauriszz123/saule/issues/161)).
- A built program lets go of its archive once its program is decoded,
  instead of holding it while it runs ([#162](https://github.com/lauriszz123/saule/issues/162)).


## 26.38

### Fixed

- **A class may have more than 255 methods, and a program more than 256
  modules.** Both were refused at run time, and `saule check` passed the
  program, so a large app (a window manager) found out only when it was
  started. A call to a method past the 255th carries its slot in a second
  instruction word, so calls to the first 255 cost what they did. A call
  between modules now has room for 1024 modules of 16 384 functions each,
  up from 256 of 65 536
  ([#136](https://github.com/lauriszz123/saule/issues/136)).

### Breaking

- **Programs compiled by an earlier Saule are rebuilt.** The bytecode
  format changed (to 3), and a `.saulec` file or a `saule build --shared`
  program from 26.37 or before is refused with a message saying so.

## 26.37

### Added

- **String interpolation: `"${name} has ${hp} HP"`.** `${…}` in a `"…"` or
  `'…'` string puts a value there. Inside is any expression, and what may go
  in is what `..` takes: text, numbers, booleans, and a class that
  implements `OpToString`. A format goes after a `:` and is
  `String.format`'s without the `%`: `${price:.2f}`, `${n:05d}`,
  `${name:-10s}`. The format is checked against the value's type before the
  program runs, so `${ratio:d}` on a `float` is a compile error. A literal
  `${` is written `\${`, and a `[[ … ]]` string is still taken as written.
  Hover, go to definition, references and completion work inside `${…}`,
  and `saule fmt` prints the string as it was written
  ([#46](https://github.com/lauriszz123/saule/issues/46)).

- **`Net`: TCP, UDP and name lookup.** `Net.connect`, `Net.listen` and
  `Net.udp` make sockets, and `Net.resolve` looks up a host. `Net.spawn`
  and `Net.run` run **tasks**: functions that take turns on one thread, so
  one program serves many connections at once. A call that waits, such as
  `readLine` or `accept`, lets the other tasks run while it does, and
  outside a task it simply blocks. The same code works in both places, with
  no `async`. A failure is a `NetError`, a `RuntimeError` whose `kind`
  (`"refused"`, `"timeout"`, `"notFound"`, …) a program can decide on
  ([#126](https://github.com/lauriszz123/saule/issues/126)).
- **`f(...xs)` passes a table's elements as arguments.** A wrapper hands
  on what it was given: `fn warn(...parts: string)` calls `log("warn",
  ...parts)`. A spread is the last argument of a call and fills the
  callee's own `...` parameter, so its elements are checked against that
  parameter's type; a callee with no `...`, a spread before another
  argument, or a table that may be `nil` is a compile error. It reaches
  functions, methods, statics, a constructor's `init` and the built-ins
  ([#54](https://github.com/lauriszz123/saule/issues/54)).
- **Multi-line strings, `[[ … ]]`, as in Lua.** Help text, a template or
  SQL is written as its lines, between `[[` and `]]`. The text is taken as
  written, with no escapes; a line break straight after `[[` is dropped, and
  every line break is a `\n`. `[==[ … ]==]` ends only at `]==]`, for text
  that holds a `]]`, and block comments take the same levels: `--[==[ …
  ]==]`. `saule fmt` keeps the literal exactly as written, and the editors'
  grammars and the playground colour both
  ([#47](https://github.com/lauriszz123/saule/issues/47)).
- **`Table.removeKey(t, key)` removes an entry from a map.** It returns the
  value the key held, or `nil` when it had none, and removes the key even
  when its value was `nil`. The array part is left alone; `Table.remove`
  is for that ([#49](https://github.com/lauriszz123/saule/issues/49),
  thanks @Hexadecimall).
- **`saule publish` releases a package on GitHub.** It checks the project
  (a clean worktree on a public GitHub repository, a valid `name`, a SemVer
  `version`, no path dependencies, no type errors), then tags the commit
  `v<version>`, pushes the tag and creates a GitHub Release. `--dry-run`
  checks without changing anything, and `--no-release` stops after the
  tag. A repository that is missing or private is named before Git asks
  for credentials ([#76](https://github.com/lauriszz123/saule/issues/76),
  thanks @Hexadecimall).

### Changed

- **`${` in a quoted string starts a value** (breaking). A string that held
  the text `${`, such as a shell or JavaScript template, now reads what
  follows as an expression, and usually fails to compile.
  **To migrate:** write it `\${`, or move the text into a `[[ … ]]` string,
  which is taken as written.
- **`..` takes a `boolean`,** which shows as `true` or `false`:
  `"done: " .. ok`. Lua refuses one; Saule already rendered it at run time,
  and now the checker lets it through.

Nothing else in the language changes; the rest are the same programs in
less time.

- **`Table.insert(t, v)` as a statement is the push itself**, where the
  compiler knows `t` is a table. It was a call that built a list of one
  `nil` to return and throw away. Filling an array this way takes about
  two fifths less time, and it is most of what building a long string out
  of pieces spends.
- **`a or b` as a condition** of an `if`, a `while` or a `match` guard is
  two tests and no value, as `a and b` already was. The left side leaves
  for the body when it holds, and a comparison on either side is compiled
  as the branch it is: `done or String.sub(s, i, i) == " "` tests `done`
  where it is and the character against the constant in one instruction.
  It was seven. The right side is still not evaluated when the left holds.
- **A local tested by `if` or `while`** is read where it is and not copied
  first.
- **`String.sub`, `String.len` and `String.byte`** are called by a shorter
  path, and a string remembers whether it is ASCII, which is what lets a
  slice be taken by bytes. A loop over `String.sub(s, i, i)` takes about a
  tenth less time.
- **A read of a table by a string key** compares hashes and pointers
  without a call through a trait object, and **a string read out of an
  array** (`words[i]!`) is copied in place.
- **A copy of a string, a table or an object** between registers no longer
  waits on the copy being written to memory and read back.
- **A comparison kept in a local and tested at once**, in a loop of
  arithmetic, is tested on the two integers it compared.
- **`Bytes.byte`, `Bytes.len`, `Bytes.indexOf` and `Bytes.sub`** are called
  by the shorter path too, and no `Bytes` function takes a share of the
  buffer to read it. `Bytes.indexOf` looks for the needle's first byte and
  compares the rest only there: a scan for a two-byte marker takes about
  a third less time.
- **`x!` on a local** tests it where it is.

On the benchmark suite: `array` and `tablelib` about 0.6 of the time they
took, `wordfreq` 0.7 (now level with Lua 5.4), `json`, `match` and `sort`
about 0.85, `interp` and `generic` about 0.9. Nothing measurably slower.

### Fixed

- **`String.format`'s `%s` shows a class through its `toString`,** as the
  reference said it did. It printed `<instance of Money>`.
- **A new project starts formatted.** What `saule init` wrote was indented
  with four spaces where `saule fmt` uses two, so a project was out of
  format the moment it was created, and a new library warned about it on
  its first `saule publish`
  ([#118](https://github.com/lauriszz123/saule/issues/118)).
- **Installing a native package no longer crashes a program using it.**
  `saule install` and `saule update` rewrote the library in place, and a
  program that had it loaded died on its next call into it. The new
  library is now written beside the old one and renamed over it, so a
  running program keeps what it loaded and the next start gets the new one
  ([#111](https://github.com/lauriszz123/saule/issues/111)).
- **`saule check` judges imports from an installed native package.** A
  name the package does not export passed the check and was refused only
  by `saule run`. The checker now reads the package's manifest, without
  loading the library ([#113](https://github.com/lauriszz123/saule/issues/113)).
- **`saule update` brings a project's lock up to date.** Once one project
  had updated a shared package, every other project said it was current
  while its `saule.lock` still pinned the old commit, which a fresh
  `saule install` then installed. The lock now records the installed
  commit, and `saule update --check` reports a lock that is behind
  ([#115](https://github.com/lauriszz123/saule/issues/115)).
- **A safe method call checks its arguments.** `g?.twice("no")` against
  `fn twice(n: integer)` passed `saule check` and then stopped inside
  `twice` with an internal error. Its arguments are now checked the way a
  plain `g.twice(...)` call's are: their types, their number, and the names
  of named arguments ([#72](https://github.com/lauriszz123/saule/issues/72),
  thanks @juanjopolo25).
- **A `throw` in a callback reaches `catch` as itself.** An error thrown
  inside a function a built-in calls back (`Table.sort`'s comparator,
  `Iter.map`'s function, …) arrived at the `try` around the built-in as a
  `RuntimeError` naming it, so `catch e: Boom` never saw the `Boom`. It
  now arrives as the value thrown, fields and all
  ([#73](https://github.com/lauriszz123/saule/issues/73)).
- **An enum's own methods have the types they declare.** `local w: string
  = k.word()`, with `word` declared in `k`'s enum, was refused as "cannot
  determine the type of this expression", and every other use of such a
  call went unchecked. The checker now knows an enum's methods as it knows
  a class's ([#110](https://github.com/lauriszz123/saule/issues/110)).
- **A numeric `for` over floats has a `float` variable.** `for x = 0.0,
  1.0, 0.25` ran as a float loop, but the checker typed an untyped `x` as
  `integer`: `f + x` was refused, and `local k: integer = x` was accepted.
  The variable now has the loop's own type
  ([#66](https://github.com/lauriszz123/saule/issues/66)).
- **A table of non-nullable elements cannot hold `nil`.** `t[k] = nil` on
  a `table<string, integer>` was accepted, and a loop then handed the `nil`
  out as an `integer`. It is now a compile error, as `local n: integer =
  nil` is, and so is storing a value that may be `nil`. Declare a table
  that will have entries cleared as `table<string, integer?>`; a
  `table<string, any>` accepts `nil` as before
  ([#50](https://github.com/lauriszz123/saule/issues/50)).
- **The arguments a `...` parameter takes are checked.** `log(1, true)`
  against `fn log(...parts: string)` passed `saule check` and handed the
  body a "table of strings" holding a number and a boolean. Each argument
  is now checked against the parameter's type, for a function, a method
  and a constructor alike.
- **A statement that does nothing is an error.** `bar` alone on a line in
  a builder block was dropped without a word, and the view never appeared.
  As in Lua, a statement is now a call, a `when(…)` pipeline or a `match`;
  a name, a field, an index, a literal or an operator on its own is a
  compile error, `this statement does nothing`. The last statement of a
  block-bodied `match` arm, and the last top-level statement of a module,
  which the REPL prints and an embedder gets back, keep their value as
  before ([#114](https://github.com/lauriszz123/saule/issues/114)).

## 26.36

### Added

- **`const`: names and fields that are never assigned again.** `const MAX:
  integer = 8` takes its value where it is declared, and every later write
  is a compile error, from a function declared above it, a closure that
  captured it, or a `+=`. `export const` stays constant in every module
  that imports it. A `const` field is set by its default or in its class's
  own `init`; a `static const` only where it is declared. Only the binding
  is fixed: a table behind a constant can still change. The editor marks
  each write, hovers say `const`, and completion offers the keyword
  ([#48](https://github.com/lauriszz123/saule/issues/48)).
- **`saule upgrade` installs the newest release over the running saule.**
  It runs the same installer as installing by hand, on the channel the
  install was made from, and says so when there is nothing newer.
  `--check` reports without installing (exit 1 when behind), `--channel`
  moves to the other channel, and `--version 26.35` installs that release,
  older ones included. A `saule` the installer did not put in
  `~/.saule/bin`, such as a `cargo build`, is explained and replaced only
  when the answer to "Overwrite it?" is yes, or with `--yes`.
- **`SAULE_RESOLVE_ONLY=1`** makes `install.sh` and `install.ps1` print the
  version they would install and stop, without downloading anything.
- **`saule repl`, an interactive session.** Each line is checked and run
  against one program that stays alive, so variables, functions, classes,
  enums, interfaces, imports and coroutines carry over from line to line. A
  line that fails keeps none of its own declarations and leaves the earlier
  ones as they were. `saule repl <file>` loads a file first, `saule repl
  <dir>` picks up its `saule.config`, and `:type`, `:env`, `:load` and
  `:reset` inspect and change the session. At a terminal it has line
  editing, Tab completion and history.
- **Ctrl-C stops the line that is running** and keeps the session, wherever
  the program is: a loop, a recursion, a callback, a coroutine. No `catch`
  can take it. Pressed again while the program waits on the operating
  system, in `Os.sleep` or a read, it ends the REPL.
- **`self.super.name(...)` calls the parent's `name`** from an overriding
  method, so an override can extend the method it replaces. It runs the
  nearest ancestor's implementation on the same instance, through any
  number of levels and across modules. `saule check` accepted the call
  before, and the compiler then refused it.

### Fixed

- **The editor follows a top-level variable into the functions that read
  it.** Go to definition, find references, highlights and hover lost a
  module's `local`s and `const`s inside every function body, and completion
  left out the ones declared further down the file. A bare `count` in a
  method of the class that declares `static count` now navigates to that
  field, and the names on a `from … import` line go to their declarations
  and appear in their references.
- **Completion offers what an import brings in:** an imported function or
  variable by its bare name, the `ns` of `import path as ns`, and a module's
  exported variables after `ns.` and in `from path import`.
- **An interface with type parameters can be imported.** `implements
  Box<integer>` refused an imported `Box<T>` as an interface declaring no
  type parameters.
- **A callback's failure in an imported module keeps its message.**
  `Table.sort`'s "comparator failed" and a coroutine's `error()` said only
  "runtime error in `lib.sau`" when the callback was declared in another
  file.
- **An uncaught `throw` in an imported module shows its line.** The report
  read the `throw`'s position out of the file that was run, and printed
  "Failed to read contents for label" in place of the code.
- **A child process's unread output stops at 8 MiB exactly.** The last
  read before the limit could carry it up to 8 KiB past.

## 26.35

### Added

- **`Error`, the class every error extends.** It is in every program with
  nothing to import: `message: string` and the constructor
  `Error(message)`. A program's own errors are classes that extend it
  (`class Refused extends Error`, with fields of their own and
  `self.super(message)` when there is more to carry), a `catch` for a class
  takes that class and the ones below it, and `catch e: Error` takes any
  error. An error prints as its class and its message, `Refused: the
  account is frozen`, uncaught or through `tostring`. The names `Error` and
  `RuntimeError` cannot be declared again.
- **A runtime error can be caught.** A failure the program did not `throw`
  (an integer divided by zero, a `!` on `nil`, a read of a table element
  that is not there, a built-in function refusing its argument, `error`, a
  failed `assert`, a stack overflow) arrives at a `catch` as a
  `RuntimeError`, which extends `Error` and holds the failure's first line
  as its `message`. `catch e: RuntimeError` takes it, and so do `catch e:
  Error` and `catch e: any`; a clause for one of the program's own errors
  does not. It is found from any depth: the `try` itself, a function it
  called, a callback run by a built-in function, an operator overload. A
  `try` costs nothing more to enter, and an uncaught error prints exactly
  as it did. `try` / `catch` used to see only thrown values, so a program
  that ran other code had no way to survive it.
- **`saule run -` and `saule check -` read the program from standard
  input** and treat it as a single file. Its imports resolve against the
  current directory, and diagnostics name it `<stdin>`:
  `echo 'println("hi")' | saule run -`.

### Changed

- **`throw` takes an `Error`, and nothing else** (breaking). `throw "text"`,
  `throw 42` and a `throw` of a class that does not extend `Error` no
  longer compile, and neither does a `catch` for a type nothing thrown can
  be (`catch e: string`). A `catch` names `Error`, a class that extends it,
  an interface, or `any`. A value typed `any` is asked when it is thrown,
  and one that is not an `Error` fails there as a runtime error. A failure
  in a call to another process (`extern interface`), which used to arrive
  as a string, arrives as a `RuntimeError`, and what the other side threw
  is named in its message; `gen.error()` on a coroutine that threw answers
  the error as it prints, `Error: text`.
  **To migrate**: `throw "text"` becomes `throw Error("text")`, and `catch
  e: string` becomes `catch e: Error` with `e.message` where the text was
  used. A class that was thrown gets `extends Error` and a call to
  `self.super(message)` in its `init`; a field it called `message` is now
  the one it inherits.
- **Reading a table element that is not there is an error at the read**
  (breaking). `t[k]` has the element type, so `local v: integer = t["nope"]`
  type-checked and left `nil` in an `integer`, to fail somewhere later or
  not at all; the same for `xs[10]` and `t.name`. A read used as the
  element type now stops with "the table has no element at `"nope"`". A
  read still answers `nil` wherever `nil` is an answer: `t[k] ?? d`,
  `t[k] == nil`, `t[k]!`, `t[k]?.f`, a condition (`if seen[k] then`), a
  `match` with a `nil` arm, a nullable local, field, parameter or return
  value (`local v: V? = t[k]`), and an `any` parameter (`println(t[k])`).
  A table of nullable elements, `table<K, V?>`, reads as before.
  **To migrate**: `local v = t[k]` followed by `if v == nil` is now a
  compile error that says to write `local v: V? = t[k]`; other reads that
  relied on a silent `nil` fail at run time, at the read, naming the key.
- **A private field with a default is one per instance**, in every class.
  A class with no `init` used to promote `local x: T = v` to a static,
  shared by all its instances, while the checker typed it as an instance
  field; a base class keeping per-instance state that way had every
  instance writing one cell. Only `static` shares a field now: write
  `static local` for state a class keeps for itself.

### Fixed

- **`a?.b = v` and `a?[i] = v` compile**, plain and compound. `saule check`
  accepted them and the compiler refused them with "cannot compile
  assignment to this target". When the receiver is nil nothing happens and
  the value is not evaluated; the receiver is evaluated once.
- **A bounded type parameter is a subtype of its bound.** With
  `<T: Animal>`, a `T` can be returned as, or stored in, an `Animal`, not
  only passed as one. The other direction stays refused.
- **`==` on a bounded type parameter uses the bound's `OpEq`.** With
  `<T: Point>` and `Point implements OpEq<Point>`, `a == b` compared
  identity instead of calling `equals`. Fields and methods of a `T`
  bounded by a class are reached through the bound's slots, as on the
  class itself.
- **`x == nil` on a bounded `T?` is a nil test.** It was refused as
  "operator `==` is not promised by the bound", and so was identity
  comparison on a `T` bounded by a class with no `OpEq`. An interface
  bound with no `OpEq` is still refused.
- **Calling a function held in a field has a type.** `self.make()` with
  `make: fn() -> Thing` is a `Thing`; it was "cannot determine the type of
  this expression".
- **A static field read by its bare name has its declared type.** Inside a
  method of `Holder`, `local s: integer[] = scales` was refused as "cannot
  determine the type of this expression", in the method and in any closure
  or trailing block inside it; `saule run` always resolved the read.
- **Comparing a missing table element with `==` or `!=` answers.** With
  `t: table<integer, integer>`, `t[5] == 1` on a key `t` does not have stopped
  with "internal error: typed opcode ... register held `nil`"; it is `false`,
  as for any other element type. The same held for floats, and for a `nil`
  copied out of the table first. Arithmetic and ordering on such an element
  stop at the read, as any use of a missing element as its type does (see
  Changed).
- **An import of a name the file does not export is an error under `saule
  check` and in the editor.** `from "shapes" import twice`, once `twice` has
  been renamed, deleted or lost its `export`, said nothing until the program
  was run, which is where `saule run` refuses it. It is now reported at the
  `import`, in the same words, and the editor shows it the moment the other
  file changes, saved or not.
- **Completion answers with the caret inside a word.** With the caret in
  `e.|message` or `pri|ntln` nothing was offered: the rest of the word was
  taken for part of what had been typed. The word under the caret is now
  what is being completed.
- **A keyword after a dot is highlighted as the member it is.**
  `String.match(s, p)` and `range.end` were coloured as a `match` and an
  `end`, in the editors' grammar and in the playground. `self.super(...)`
  keeps its colour.
- **`a < b and c > (d)` is highlighted as two comparisons**, as the parser
  reads it, and not as a call with type arguments.
- **A float with an exponent is one number in the playground.** `1.5e-3`
  was a number, a name, an operator and a number.
- **A top-level function can be held in a local of a function type.**
  `local onTick: fn(float) -> nil = advance` was "cannot determine the type
  of this expression"; it now checks the function's signature against the
  type. A generic or variadic function still has no plain function type.

## 26.34

### Added

- **`saule build --shared`**: a built program without the runtime in it.
  The output is the bytecode and the bundled files behind a first line
  that names the saule to run it (`--shared=/bin/saule`; this saule when
  no path is given), a few hundred kilobytes where the whole executable
  is twelve megabytes with Shine in it. Programs built so share one
  runtime and one copy of each native package, loaded from that saule's
  home. `saule run <file>` runs one, and passes on everything after the
  file as the program's arguments.

### Changed

- **`Table.sort` with a comparator that only compares**, `(a, b) => a < b`
  and its like over integers or floats, sorts the numbers without calling
  it: about eight times as fast for 200 000 of them. The order is the same;
  any other comparator is called as before.
- **`match` over an enum with guards** tests the tag once. An arm whose
  guard fails goes straight to the next arm for the same variant, and an
  arm of a `return match` returns where it used to jump to the return.
- **Loops of arithmetic** run about a tenth faster: the instructions that
  only read and write registers find them through one pointer.
- **A call of a small method is no call.** A method of a few instructions
  that cannot fail (a getter, a setter, `push` and `pop` of a stack kept
  in a table) is compiled where it is called, after a test that the
  object is of the class the method belongs to; an object of a subclass
  takes the call as before. A constructor that only stores its arguments
  is compiled in place too. About a third less time for code that is
  mostly such calls.
- **A generic function given a lambda** is compiled as what it does with
  it: `pickMax(a, b, better)`, where `pickMax` only chooses between its
  arguments by calling `better`, and `better` is `(x, y) => x > y` held
  in a local, becomes the comparison.
- **A tuple variant keeps its fields in itself.** `Event.Click(x, y)` was
  a variant holding a table; it is one object now, made in a fifth less
  time, and a `match` reads `x` and `y` straight out of it. `.value` is
  the same table of the fields it was, made when first asked for.
- **A function that is one `match` over its argument** is compiled where
  it is called, like the generic function above.
- **The false branch of an `if`** costs one instruction where it cost
  two: about 5% off most programs, a fifth off recursive ones.
- **`match` over an enum with fields** runs in about 60% of the time, all
  of the above together.
- **`String.match`, `String.gmatch` and `String.gsub`** run in about 60%
  of the time on ASCII text, and 80% on text that is not: text that is
  all ASCII is matched where it lies and not decoded first, and a search
  goes straight to the next place the pattern's first item can match.
  What they return is unchanged.
- **`Iter`'s combinators and `Table.sort` with a function** call it in
  about two thirds of the time. The function's result is read where it
  left it and not copied on the way, and the table is read where it is:
  it was copied whole for each call of a combinator, in case the function
  wrote to it, and is now copied only when one does. `Iter.first`,
  `last`, `take` and `skip` no longer copy the table to take a part of
  it. What they return is unchanged, a function that writes to the table
  it is called about included.
- **A table of numbers is freed** without a call for each number.
- **A numeric `for` whose body is arithmetic** runs in about 60% of the
  time: its numbers are taken out of their registers when it starts,
  worked on as plain integers and floats, and put back when it leaves.
  The body may hold comparisons, `if`, `while`, `break`, `continue`,
  conversions between integer and float, loops of the same kind, and
  reads and writes of numbers in a table by index (`a[i][k] * b[k][j]`);
  a call or a field in it leaves the loop as it was. A `while` that is
  not inside a `for` is run the same way once it has gone round a few
  times. Nothing a program does or reports changes, a division by zero
  or an index past the end in such a loop included.
- **A call through an interface** takes about 80% of the time, and a
  method that returns nothing comes back without a call into the
  runtime.
- **`for v in coroutine`** and `resume` take about nine tenths of the time: a
  `yield` leaves the coroutine without an error value being copied on
  the way out.
- **Reading an object, a table or a number out of a table by index, a
  field into a local and a local into a field** copy the value as the
  kind it is, which the processor does not have to wait for.
- **Two instructions added** (`ISREADY`, `SWITCHTAG`), so a program built
  with `saule build` has to be built again.

### Fixed

- **A prelude enum compares equal to itself in every module.**
  `Os.platform() == OsPlatform.Macos` and `info.kind == FsKind.Dir` held
  only in the module compiled last.
- **The installer's instructions** put `SAULE_CHANNEL` and `SAULE_VERSION`
  on the `sh` after the pipe, where the script sees them.

## 26.33

A faster virtual machine. Nothing in the language changes; on the benchmark
suite programs take about a tenth less time, and the mean against Lua 5.4
goes from 1.37x to 1.24x. `docs/internal/PERF_TASKS.md` has each change with what was
measured.

### Changed

- **A loop over a list no longer copies it.** `for v in t` sees `t` as it
  was when the loop began, and got that by copying the table before the
  first step. A table that is all array is now read where it is, and copied
  only if it is written to while a loop is going over it. A loop over a list
  of objects takes about half the time. What a loop sees is unchanged,
  whatever its body does to the table.
- **`Math` calls cost about half.** Each one wrote its own name out as a
  string, for the message of a call with the wrong number of arguments,
  before looking at how many it had.
- **Coroutines switch faster.** A suspended coroutine keeps its register
  file whole, where it was taken apart and built again around every
  `yield`, and a `yield` is recognised before the call is made. About a
  quarter less time for a round trip.
- **A call into a native package** makes one allocation, not three.
- **Method calls and field reads.** A method-cache hit and the value at the
  end of a field path (`row.mid?.inner`) are answered in a register, not
  through memory, and a field read no longer runs a destructor for the
  number it overwrites.
- **`self.items[i]` in a method** indexes the table where it lies in the
  field (`GETFIDX`, `GETFIDXU`, `SETFIDX`), and **`if row.mid != nil`** asks
  the field without reading the object out of it (`ISNILP`). Four opcodes,
  appended after `ISTYPE`: every existing number keeps its meaning.
- **A program built with `saule build` has to be built again**, as after
  every release: bytecode is tied to the version that wrote it.
- `benchmarks/` has a thirty-second program, `treewalk`: a tree of objects
  walked child list by child list, which nothing in the suite did.

## 26.32

### Added

- **Type aliases: `type Name = T`.** Another name for a type, so that a
  callback's signature or a nested table type is written once:

  ```saule
  type Handler = fn(string) -> nil
  type Scores = table<string, integer>
  type Maybe<T> = T?

  fn each(names: table<string>, handler: Handler)
      for name in names do
          handler(name)
      end
  end
  ```

  An alias is transparent — it and the type it stands for are the same type
  in both directions — and leaves nothing behind when the program runs. It
  may take type parameters, be built from other aliases in any order, and be
  exported and imported like any declaration (`export type`). A class's
  fields and methods written with an alias are checked in other files
  against what the alias stands for, so a module's private aliases stay
  private. See [Type aliases](./LANGUAGE.md#type-aliases).
- **The type test: `v is T`.** Asks what a value is when the program runs,
  answers a `boolean`, and narrows the value where it held:

  ```saule
  fn describe(v: any) -> string
      if v is integer then
          return "integer " .. (v + 1)      -- `v` is an integer here
      elseif v is Person then
          return v.name()                   -- and a Person here
      end
      return "something else"
  end
  ```

  Classes follow the hierarchy — an instance is its own class, every class
  above it, and every interface any of them implements. `v is not T` is the
  negation, and narrows past a guard. `table<T>` is tested elementwise,
  `T?` admits nil, and a test the types already answer with "never" is an
  error. See [Testing a type with `is`](./LANGUAGE.md#testing-a-type-with-is).
- **`typeof(v)`** — the name of a value's type as text, for a message or to
  compare two values' types. It is what `type(v)` was; see Changed.
- **Any word may be a table key.** `{type: "click", end: 3}` is accepted, as
  `t.type` and `t.end` already were: a key is a string, not a name.

### Changed

- **`type` and `is` are reserved words.** `type` begins an alias declaration
  and `is` is the type test, so neither can name a variable, a parameter, a
  field, a function or a method any more. A program that used either as a
  name has to rename it; a member of that name on a value from elsewhere is
  still read with `v.type` / `v.is(…)`, and a table key may be any word.
- **`type(v)` is gone.** Where it was compared with a name, write the test:
  `type(v) == "string"` is `v is string`, which the checker follows and
  narrows on. Where the name itself was wanted, the function is now
  `typeof(v)`. The compiler says both when it meets a `type(…)` call.
- **Interfaces are known at run time.** `v as SomeInterface` out of an `any`
  and `catch e: SomeInterface` used to answer no for every instance; both
  now make the test `is` does.

### Fixed

- **A subclass can be called through its parent's interface.** With
  `class Student extends Person` and `Person implements Greeter`, calling a
  `Greeter`-typed `Student` failed at run time with "does not implement the
  interface this call goes through". A subclass now has its parent's
  interface tables.
- **`v as P` on a class imported under another name.** With `from people
  import Person as P`, or `people.Person` through a namespace, the checked
  cast tested for a class called `P` and answered `nil` for every value. It
  tests for the class.
- **An interface extending one from another file inherits its methods.**
  `interface Greeter extends Named`, with `Named` imported, had no slot for
  `Named`'s methods, and a class implementing `Greeter` could not be called
  through `Named`.

## 26.31

### Added

- **`extern interface`: calls between processes.** An interface declared
  `extern` can be published by one program and called by another as if the
  object were its own:

  ```saule
  export extern interface Echo
      fn text(v: string) -> string
      async fn notify(event: string)
  end

  Echo.publish("demo.echo", EchoService())   -- the server
  local echo = Echo.connect("demo.echo")     -- the client
  println(echo.text("hi"))
  ```

  A call waits for its answer; an `async fn` does not, and returns nothing.
  Arguments and results may be numbers, booleans, strings, `bytes`, `any`,
  `T?`, tables of those, several results at once, plain data classes
  (copied field by field) and other `extern interface` objects (passed by
  reference, so a server can hand a client an object to call back). The
  checker refuses what cannot cross — functions, enums, generics, parameter
  defaults, `Process` — before the program runs. `Looper` answers incoming
  calls: `Looper.dispatch(timeout)` once a frame for a program with a loop
  of its own, `Looper.run()` / `Looper.stop()` for a service with nothing
  else to do, and `Looper.callerPid()` to know who called. Unix sockets on
  Linux and macOS, named pipes on Windows, with shared memory for large
  data. This is what Shine's display server and the Saule window manager's
  settings service are built on.
- **`Os.spawnPty`: a program behind a pseudo-terminal.** Where `Os.spawn`
  gives a child plain pipes, this gives it a real terminal: it can ask for
  its size, use raw mode, get Ctrl-C as a signal and do job control.
  `read`, `write`, `resize`, `poll`, `kill` and `close`, as a terminal
  emulator needs. A Unix pseudo-terminal on Linux and macOS, ConPTY on
  Windows. See [`Os.spawnPty`](./DOCS.md#osspawnptyprogram-string-args-tablestring---pty).
- **A profiler: `saule run --profile`.** Samples the running program every
  millisecond and prints, when it finishes, which Saule functions and
  natives the time went to: each one's own time and its time anywhere on
  the stack. `--profile=FILE` writes the table to a file and keeps it up to
  date while the program runs; `SAULE_PROFILE=1` or `SAULE_PROFILE=FILE`
  does the same for a built executable or an app a window manager started.
  Off, it costs one relaxed atomic load per call and return.
- **`saule build`: a program as one executable.** `saule build` compiles a
  project (or a single file) to bytecode and packs it into a copy of the
  `saule` binary, with the native packages it imports and the files listed
  under the new `bundle:` config key (default `["assets"]`). The result runs
  without Saule installed: its files unpack once into a cache directory,
  which becomes `Project.root`, and its arguments reach `Os.args()`. Errors
  name file, line and column; `--keep-source` keeps the source text for
  full snippets. See [Building an executable](./LANGUAGE.md#building-an-executable).
- **A bytecode file format.** `saule-vm`'s `bytecode` module writes a whole
  compiled program and reads it back in another process: folded standard
  library and native-package constants are written as paths and looked up
  again on load, and every chunk read back goes through the verifier.
  `scripts/test_bytecode.sh` checks that every `tests/run` fixture prints
  the same built as run.
- **`max_width` in `saule.config`.** The column `saule fmt` and the language
  server break lines to fit, from 40 to 400 (default 100).
- **Native packages can export interfaces.** A class a native package
  declares with `implements(Countable)` fits a parameter or a local typed
  `Countable`, whether or not the program imports the interface by name;
  anything else is refused before the program runs.

### Changed

- **`Project.root`, `Project.name` and `Project.version` are read at run
  time**, never folded into the bytecode as constants, so a built program
  sees where it runs rather than where it was compiled.
- **A native package's classes belong to that package.** Two packages may
  both export a `Graphics`; a program sees only the one it imported, and
  their static members never clash.
- **The checker knows every type a program's imports lead to.** A field
  whose type was imported by the class's own file (`o.inner.weight`), and
  an inherited method, are now typed without importing those classes too.
  Before, such a value went unchecked, and a mistake in it passed
  `saule check` to fail when the program ran.
- **Smarter completion in the language server.** The variable of a `for`
  loop over a call, a method or an unannotated local, and an indexed
  element (`evs[1].`, `Feed.poll()[1].`), now offer their members. A
  module created or deleted while the server runs is offered, or not, at
  `import` straight away — even in editors that do not watch files, as
  Neovim on Linux does not.
- **The IPC transport is its own crate, `saule-ipc`,** so a native package
  (Shine's display server) speaks the same wire as `extern interface`
  without depending on the whole runtime.

### Fixed

- **`x = other ?? x` lost `x`.** Assigning `??`, `or` or `and` back to a
  local its right side reads computed the left side straight into that
  local's register, so when it was `nil` the right side read the `nil`, and
  a typed read after it failed with an internal error
  (`target = root.find(name) ?? target`, in the Saule window manager).
- **Two imports of one name disagreed.** When two imports bring in the same
  name (`from shine import Image` and then `from uikit import *`), the
  checker used the first and the compiler the last, so a call checked
  against one class ran against the other. The first wins in both now.
- **`match` on a native package's enum** refused to compile ("a variant of
  an unknown enum") while `==` on the same values worked.
- **An object of a native package's class the program never names**, such
  as the result of `Util.shared()`, had no members as far as the checker
  knew.
- **`Os.fsInfo` and `Os.platform` values were never `==` to `FsKind.Dir` or
  `OsPlatform.Linux`**; they matched in a `match` but compared unequal.
- **Programs on a Linux machine with little memory lost their deep stack.**
  Saule reserves a 1 GiB stack, which the kernel refuses outright on a
  machine with 1 GB of memory, so programs there fell back to 8 MiB. It now
  reserves at most half the machine's memory.
- **`saule install` found no library** when cargo was told to build
  elsewhere (`CARGO_TARGET_DIR` or a `.cargo/config.toml`), which made
  every native package fail to install inside a build container.

## 26.30

### Changed

- **A failing built-in function shows its signature, and the standard
  library's messages say what to do.** The help line of an error raised by
  a built-in ends with the function's documented signature, parameter names
  included, so the argument order is always in view:
  `signature: Table.insert<V>(t: table<V>, value: V, pos: integer?) -> nil`.
  Every argument error now reads the same way — "argument 2 of `Table.sort`
  must be a function, got an `integer`" — and the rest were rewritten to
  give the fix: `Math.clamp` with its bounds swapped says to swap them,
  `Math.sqrt` of a negative says which value and suggests `Math.abs`,
  `String.format` names the placeholder that has no value, a malformed
  pattern says how to close a `[` or `(`, and a file opened only for
  reading names the modes that write.
- **Two labels say what to do instead of where.** The missing-`=` error
  now reads "add `=` before this value" under the value, and `error(msg, 2)`
  labels the caller's line "reported here, at this call (`error` level 2)"
  rather than "blamed on this call".

### Fixed

- **`Saule.atLeast` counted its argument from 0.** Passing it a non-string
  reported "argument 0"; it now says "argument 1", like every other
  function.

## 26.29

### Added

- **`error(msg, level)`.** Levels work as in Lua: `1` (the default) points at
  the `error` call, `2` at the call into the function that raised it, and so
  on. A function that validates its arguments raises at level 2, so the error
  lands on the line that passed the bad value. The message is shown as
  written; the stack trace is the same at every level. See
  [`error`](./DOCS.md#errormsg-string-level-integer---nil).

### Changed

- **Runtime errors say what went wrong and how to fix it.** Each one has a
  precise title ("integer division by zero", "cannot iterate over an
  `integer`"), a plain label on the code at fault ("the divisor here is 0",
  "this is an `integer`, not a function"), and a help line with the fix,
  usually as a short example. Before, almost all of them were `type error:
  …` labelled "type mismatch or invalid operation", whatever had actually
  happened, with the advice run into the title. A built-in function that
  refuses its argument is now named in the label. A missing member lists the
  class's fields. A `for` loop's error points at the step or the iterated
  value, not at the whole loop. A failure that can only be a bug in Saule
  says so, and says where to report it.
- **Every frame of a stack trace has a line number**, the innermost one
  included.
- **A forgotten `=` in a typed `local` is reported as one.** `local build:
  integer Saule.build` used to fail with "cannot assign `nil` to `integer`";
  it now says ``expected `=` before the value of `build` `` and points at
  the value.

### Fixed

- **`~` on a `float` reports the program's mistake.** The compiler emitted
  the integer-only complement instruction whatever the operand was, so `~f`
  on a `float` failed as a broken chunk instead of saying "cannot take the
  bitwise complement of a `float`". Only an operand proved to be an
  `integer` gets that instruction now; anything else is checked when it
  runs, which also lets a class's `OpBNot` overload work there.

## 26.28

### Changed

- **Every benchmark is now under 2x Lua; the suite is at 1.33x.** These
  changes took the four that were still above it below:
  - **`closure`** (2.5x → **0.8x**): a local that holds one lambda for its
    whole life, captures nothing and is never reassigned is called as its
    proto (`CALLK`), not as a value. If the body is arithmetic or
    comparisons the typechecker proved numeric — which can neither fail nor
    call anything — it is compiled at the call site instead.
  - **`match`** (2.5x → **1.7x**): a payload field is one `GETPAY`,
    replacing `UNWRAP`, `LOADI`, `GETARR` and a `MOVE`. A guard is a fused
    compare-and-jump, not a boolean tested afterwards. A local scrutinee is
    matched where it is. A chain whose arms are all variants of one enum
    jumps on the tag to its first candidate arm instead of testing the arms
    above it one by one.
  - **`fib`** (2.1x → **1.8x**): a static method calling itself is a
    `CALLSELF`, which looks nothing up. A recursive call and its return stay
    in the dispatch loop instead of re-deriving the frame. `if n < 2 then
    return n end` is one inverted test instead of a test and a jump. The
    common one-value return skips `pop_frame`.
  - **`bytes`** (2.2x → **1.6x**): a `byte` is an integer at run time, so
    arithmetic on one now compiles to the integer opcodes instead of the
    dynamic `ARITHX`.

  Across the suite, a dynamic call no longer counts a reference to the
  closure it calls, a static call reaches its callee through one cache cell
  instead of three tables, and the dispatch loop decodes an opcode without a
  table load.
- **A chain of field reads is one instruction.** `row.mid?.inner?.v`,
  `self.body.pos.x` and `a.b!.c!` each compiled to a field read per link, and
  every `?.` added a four-instruction nil test around its read. Each read also
  copied the object in the middle of the chain into a register — a reference
  count bumped and dropped for an object the program was only passing
  through. The compiler now records the chain's field slots once, as data in
  the function, and one `GETPATH` walks them in place, copying only the value
  at the end. Errors still point at the link that failed. With it, `x ?? 0`
  and `x or ""` skip a literal fallback with one test instead of jumping
  around it, `-1` is loaded as a literal rather than negated at run time,
  and `t?[i]` on a table is a nil test and one read. `nullsafe` −35%
  (2.7x Lua → **1.7x**).

### Fixed

- **A program's own class or enum is not mistaken for a native package's.**
  Discovering a native package puts its static classes' members in a table
  the checker shares across every module, and that table was consulted
  before the module's own declarations. So a module that declared `enum
  Event` — UIKit does — and imported anything at all from a package with an
  `Event` class had `Event.KeyPressed` reported as missing from the
  package's class. The module's own declaration now answers first; a typo on
  the package's class is still caught.
- **An `as` in a field default converts.** `static f: float = 230 as float`
  left the field `nil`: the checker compared a field's default against its
  declared type but never walked the expression, so the `as` was never told
  it was a conversion and ran as the type test instead ("is 230 a float?").
  Static and instance defaults alike. Walking the default also means an error
  inside one is now reported, where before it went unnoticed.
- **`f()?[i]` calls `f` once.** A safe index compiled its receiver twice — once
  for the nil test and again for the read — so a call there ran twice, side
  effects and all.

## 26.27

### Added

- **A worked coroutines example.** [`examples/coroutines`](https://github.com/lauriszz123/saule-examples/tree/main/coroutines)
  is a six-part tour: lazy stream combinators that are themselves coroutines,
  a stackful tokenizer that yields from two frames below the body, a
  recursive-descent parser that pulls one token at a time, and a cooperative
  scheduler whose tasks interleave on one thread — one of which fails without
  taking the others with it. The playground gains three coroutine programs
  alongside it.
- **The examples are tiered, and there are ten more of them.** Both the
  playground picker and the Examples index group their programs as *Simple*,
  *Intermediate* and *Advanced* — by the features needed to read
  one, not by length — and each example page carries its tier as a sidebar
  badge. The playground gains strings and text, tables, loops and control
  flow, functions (defaults, named arguments, multiple returns, variadics),
  error handling, enums, custom iterables, bitwise operators, wrapper types
  and `when(…)` pipelines; its null-safety, pattern-matching and generics
  programs were rewritten to cover `?.`/`?[`/`!`, guards and bindings, and
  bounds. All 24 run under both engines in `npm run check-samples`.

### Changed

- **Building an enum variant with a payload allocates three times, not
  seven.** `Event.Click(x, y)` rebuilt both names — the enum's and the
  variant's — from scratch on every construction: a `String` out of the enum
  table and a `SauleStr` box around it, twice, for text that never changes.
  The names are now made once per engine and shared. `match` −11%
  (2.9x Lua → **2.5x**).
- **A pattern search stops zeroing 512 bytes per character.** `find` built a
  fresh match state at every start position it tried, and building one
  clears its 32-entry capture array; an unanchored search over a line did
  that once per character. The state is now reset instead — nothing reads a
  capture above the current level, so it is the same state. `String.gsub`
  also writes each replacement straight into its result, reading `%1`…`%9`
  by span rather than building every capture's text to use one, and `match`
  and `gsub` decode their arguments into reused buffers. `pattern` −17%
  (2.1x Lua → **1.75x**), `wordfreq` −4%.
- **`t[i]` with an integer inside the array is read and written in place.**
  Every indexed read and write called the table's general `get` or `set` out
  of line — which test every kind of key, string and hash part included — and
  wrote the result back with the full drop of whatever the register held,
  even a float. An integer key inside the array part now goes straight to the
  slot, and anything else to the general path, so the answer is the same
  either way; a store still tells the cycle collector about a container, and
  a test now says so. `matrix` −21% (2.2x Lua → **1.8x**), `array` −5%.
- **Copying a value is one branch, not a jump table — 14% across the suite.**
  `Value::clone` matched `Nil`, `Bool`, `Int` and `Float` as four arms, and
  LLVM lowered that to a jump table on the value's type. It is inlined into
  every `MOVE`, `GETF` and `LOADK` — a third of all instructions executed —
  so each of those carried a second indirect branch after the dispatch's own,
  predicted on the type of whatever was being copied. Copying any of the four
  is the same sixteen bytes, so one "is it a scalar?" test now picks the
  path. Found by reading the dispatch loop's machine code rather than its
  profile, which only ever showed the cost smeared across `MOVE`. The suite's
  geomean against Lua goes from 1.72x to **1.52x**; `oop` −25%, `closure`
  −23%, `entity` −20%, `bytes` −18%, `fib` −13%, and nothing slower.
- **A static call stops counting its closure, and a return of one value takes
  a straight path.** A call to a statically-resolved function (`CALLK`,
  `CALLSTAT` and their tail forms) took its closure out of the engine's cache
  and bumped its reference count, and the return dropped it again — on the
  same counter, every call, for a recursive function. The cache owns that
  closure for the life of the engine, which is the guarantee that already lets
  a frame hold its proto and chunk uncounted, so the frame now holds this one
  the same way; a closure taken from a register is still owned, for the
  reason the self-reassigning-closure test pins. And `RET1` into a caller
  that wants one value — nearly every return — skips the general result loop,
  its stack-growth check and its bounds checks, and the drop of an integer it
  overwrites. `fib` −15% (2.4x Lua → **2.1x**), `bintree`, `errors`, `json`
  −2% to −4%.
- **`Iter.unique` looks plain values up in a hash map.** It compared each
  element against everything kept so far, and cloned both operands of every
  comparison into the general `==` on top: about 50,000 comparisons and
  100,000 clones per call on 1000 integers with 97 distinct values, where the
  Lua twin makes one table lookup per element. Plain values — everything but
  objects — now go through a hash key built to agree exactly with the
  language's `==`: `0.0` and `-0.0` are one value, `NaN` is never a
  duplicate, `1`, `1.0` and `"1"` stay three. An object with an `OpEq`
  overload is still asked, and asked in the same order and the same number of
  times as before, so an overload with a side effect behaves as it did.
  `iterlib` −47%, 3.5x Lua → **2.0x**.
- **`Table.sort` moves elements instead of copying them.** Each merge pass
  copied every element into a scratch buffer and copied the run back over the
  original — two clones and a drop per element per pass, on each of the ~18
  passes a 200k-element sort makes. The merge now moves values between two
  buffers that swap roles every pass. `sort` −13%, `tablelib` −8%.
- **A method call on a generic class is a vtable call.** On a receiver typed
  `Stack<integer>` the compiler could prove no class at all — it recognised a
  receiver's type only when the type was a bare name — so every `st.push(…)`
  compiled to `CALLMX`, a by-name lookup and a re-entrant call, and every
  `st.top` to `GETFX`. Type arguments are erased before classes are laid out,
  so the head name *is* the layout: `Stack<integer>` now dispatches exactly
  like a non-generic class, and a generic interface receiver through its
  itable. `generic` −37%, 3.8x Lua → **2.4x**.
- **A call site that sees a few classes remembers all of them.** The cache
  behind `CALLM` and `CALLIF` held one class, so a site visiting two or three
  in turn missed every time — and *rewrote* itself every time, an `Rc` clone,
  a `borrow_mut` and a drop of the class it evicted, on top of the full
  lookup. `iface` rotates through three shapes, so its one hot site missed on
  100% of calls and the cache cost 20% of the program, more than having none.
  A site now widens from one class to four, and past four stops writing
  altogether. `iface` −23% (2.5x → **1.9x**), `entity` −14% (2.2x → 1.9x);
  sites that only ever see one class are unchanged.
- **A native that calls back a million times sets up once, not a million
  times.** `Table.sort`'s comparator and every `Iter` combinator's callback
  run on a register file of their own — the dispatch loop holds `&mut Vm`
  across the native that is calling back, so the callee cannot have the
  caller's — and *getting* one was per call what it could be per sort:
  upgrading a `Weak`, taking a file out of the re-entry pool, handing it back
  (which resets every register the callback touched), recovering the callee's
  proto by downcast, and taking a call-depth guard. A `CallSession` holds all
  of that open for the run of calls — the depth guard included, since the
  calls are sequential and one guard bounds the same nesting — and the `Iter`
  combinators stop allocating a fresh argument `Vec` per element on top of
  it. `sort` −17% (2.9x Lua → **2.4x**), `iterlib` −17% (4.2x → **3.5x**),
  `tablelib` −9%; the suite's geomean 1.9x → **1.8x**. What is left is no
  longer the outlier it was: the same lambda costs 34 ns called from Saule
  and 8.4 ns called from Lua, so the *ordinary* call path is now the thing to
  attack.
- **A program that does nothing starts in half the time.** `saule run` on an
  empty file took 2.80 ms, and 1.50 ms of that was reading every installed
  native package's library off the disk — a 1.8 MB library costs 0.8 ms in the
  read and another 0.75 ms parsing the 114 metadata records inside it — to
  learn names that most programs never ask for, before the program's first
  byte was lexed. The scan now happens at the first `import` or other question
  that needs it, so a program that imports no package never touches the
  packages directory: **2.80 ms → 1.34 ms**, against Lua's 0.75 ms on the same
  machine, and the `startup` benchmark from 3.9x Lua to 1.9x. Nothing about
  what resolves, or what an unusable package reports, changed. The one reader
  that used to force the scan on every run was the typechecker's signature
  table — it registers what has been discovered and no longer does the
  discovering, which import resolution, running first and asking per `import`,
  already did.
- **A call no longer touches three reference counts.** A `Frame` owned its
  closure, its `Proto` and its `Chunk`, so entering and leaving one — which
  happens on every call *and* every return — cost three increments and three
  decrements. Two were for a guarantee the engine already makes: a `Chunk`
  owns every `Proto` the VM runs and `VmShared` owns every `Chunk`, both for
  longer than any frame over them, which is the invariant the dispatch loop
  already relies on to *read* them out of a frame without a clone. The frame
  now carries them the same way, so only the closure handle is counted — and
  that asymmetry is deliberate: a closure's last strong reference can be the
  very register or upvalue cell its own body overwrites. Worth `fib` −23%,
  `closure` −12%, `bintree` −12%, `errors` −11%, `vecops` −10%, and −6% to
  −8% on `sort`, `generic`, `match`, `iface` and `oop`; the core-mechanisms
  geomean goes from 1.8x Lua to 1.7x and the suite's from 2.0x to 1.9x.
  Call-free code is untouched, as it should be: `mandel`, `strings`,
  `nullsafe` and `mathlib` do not move.
- **`obj.field!` is one instruction, and `x != nil` is two.** Two codegen
  fusions the VM's opcode table already had the opcodes for but nothing
  emitted. A force-unwrapped field read was `GETF` + `UNWRAPNIL`, which
  cloned the value into a temporary and then out of it again — a
  reference-count round trip per link — and is now a single `GETFU`; a
  nil comparison fell past every fused branch form and materialised a
  boolean through `EQV` + `NOT` + `TEST`, and is now `JNIL` / `JNOTNIL`.
  Both were measured with `--profile-bytecode` first, per `docs/internal/VM_DESIGN.md`
  §16: `GETF UNWRAPNIL` was the top adjacent pair in
  `benchmarks/sau/nullsafe.sau` at 5.7%, and the `EQV`/`NOT`/`TEST` triple
  about an eighth of the same program. Together they take 18% of its
  instructions out and `nullsafe` from 3.3x Lua to 2.9x; object-graph
  walking such as `bintree` gains a little too. **The copy is what costs,
  not the dispatch** — removing the cheaper triple alone moved the wall
  clock not at all, which is worth knowing before fusing the next pair.

### Fixed

- **An index assignment on a generic class calls its `OpNewIndex`.**
  `grid[1] = v` on a `Grid<T>` failed at run time with an internal "typed
  opcode expected `table` but the register held `instance`": the compiler,
  unable to prove a class for a generic receiver, took the assignment for a
  table write. It is the class's overload now, as it already was on a
  non-generic class.
- **An `Iter` combinator reports a callback that is not a function even when
  the source is empty.** The check sat inside the per-element loop, so
  `Iter.map({}, 42)` quietly answered `{}` — the one input where a program
  could pass a number as its callback and hear nothing about it. It is made
  once, before the loop.
- A callback run by a built-in — a `Table.sort` comparator, an operator
  overload, a `toString` — reads and writes the enclosing function's locals
  correctly. It used to touch its own registers instead: the caller never saw
  the writes, and the callback could fail with an internal type error.
- `import uikit` followed by a `from …` line still being typed no longer
  reports the import as the removed syntax, and completion works on the `from`
  line. An unfinished `from path` is reported on its own line.

## 26.26

### Added

- **Coroutines.** `Coroutine.create(fn(co) … end)` makes a function that pauses
  at `co.yield(v)` and resumes from exactly there, with its locals and call
  stack intact. They are stackful — pass the yielder down and any function can
  yield — and typed: a `Coroutine<T>` yields `T`s, `resume()` answers a `T?`,
  and `for v in gen do` iterates one with `v: T`. `T` is learned from where the
  coroutine goes, so the body's `co` needs no annotation. A coroutine that
  fails is reported through `resume()` and `error()` rather than ending the
  program. See [Coroutines](./LANGUAGE.md#coroutines) and the
  [`Coroutine` reference](./DOCS.md#coroutine); the editor types, completes and
  documents both handles.

### Changed

- **A generic class's methods are checked like any other's.** On a receiver
  such as `Box<integer>`, `box.put("x")` is now an argument error, a misspelt
  method is reported, and a lambda argument's parameters take their types from
  the receiver. These calls were not checked at all before.
- **A generic method learns its type parameters from where its result goes**
  when the arguments leave them open — an annotated `local`, a declared return
  type, or the parameter the call fills. An argument that disagrees is still
  reported.
- `for v in x` over an instance of an `Iterable<T>` class binds `v` as a `T`
  when it is not annotated, as it already did for tables.
- A method call on an `any` value is `any`, as a field read on one already
  was, so a dynamic call's result can be used anywhere `any` can.

## 26.24

### Changed

- **`import shine` brings in every export, as `from shine import *` does**, and
  keeps `shine.Window` working too.

### Fixed

- Completion after `from uikit ` offers `import`, and after `import uikit ` or
  `from uikit import Window ` offers `as`, instead of every name in scope.
  `from` is offered where a statement begins.
- Completion ranks what fits first in more places: a local without a type
  annotation ranks by the value it was given, a standard-library argument by
  its parameter's type, an `if`, `while` or `until` condition puts booleans
  first, and a type reached through a namespace (`uikit.ThemeData`) fits a slot
  declared with the bare name. Where no type applies, names spelled the way
  the typing started come first: `f` reaches `fn`, `for` and the locals before
  the `FlowStack` class.

## 26.23

### Changed

- **Imports name the module first.** `from shine import Window, Button as Btn`
  and `from "uikit" import *` replace `import Window from shine` and
  `import * from "uikit"`, so the editor knows what it can offer before
  a name is typed. The old form is now a syntax error that says what to write instead.
- **Re-exports are written out.** `export from shapes import *` passes names on,
  from any file. An `init.sau` no longer re-exports whatever it imports: a plain
  `from … import` keeps its names private there too. Turn each import in a
  folder's `init.sau` into `export from` to keep its surface as it was.

### Added

- **Namespace imports.** `import shine`, `import "ui/widgets"` or
  `import shine as sh` bring in a module as a whole; `shine.Window` then works as
  a name and as a type, with completion after `shine.`, hover, go to definition
  and references. A name the module does not export reads as
  `` `shine` has no export named `Windw` ``.

### Fixed

- A function brought in by `from x import *` can be called from a file's top
  level. It was rejected as used before its declaration.

## 26.22

### Added

- **Lua-style patterns.** `String.match`, `String.gmatch` and `String.gsub` read
  their pattern argument as a pattern rather than literal text: `.` is any
  character, `%d` a digit, `(…)` a capture, `%1` a back-reference. The classes,
  quantifiers, anchors, `%b` and `%f` all behave as Lua's do, with two
  deliberate differences — patterns run over **characters, not bytes**, so `.`
  never splits a multi-byte character; and `%a`/`%l`/`%u`/`%s`/`%w` are
  Unicode-aware while `%d` stays ASCII `0`–`9`. `String.find`, `String.replace`
  and `String.split` are unchanged and still literal. See
  [DOCS.md](DOCS.md#patterns).
- **Two install channels.** `curl … | sh` now installs the **stable** channel:
  the newest release blessed as stable, rather than whatever `main` built an
  hour ago. `SAULE_CHANNEL=latest` takes the newest build of all, and the
  choice is remembered in `~/.saule/channel` so later upgrades stay on it.
  Version numbers are unchanged — `26.22` is `26.22` on either channel,
  because stability is a property of the release and not of the version.
  See [STABILITY.md](STABILITY.md#channels).
- **The editor documents the standard library.** Hovering `String.gsub`, `Math.pi`
  or `String` itself now shows the signature *with parameter names*, what the
  thing is for, the example from the reference, and a link to the published page
  — where before it showed `(string, string, string, integer?) -> (string, integer)`
  and nothing else. Signature help, inlay hints and completion get the names
  from the same place. The source is `DOCS.md`, parsed at build time, so the
  editor cannot describe a function the documentation does not: all **174**
  registered members are covered, and a test fails if a new one arrives
  undocumented.
- **A keyword can be a member name** when written tight against the dot, so
  `String.match(…)` and `obj.class` parse. `super` was already exempt there;
  this is the same rule for every keyword. The adjacency requirement is what
  keeps a half-typed `player.` from swallowing the next line's `local`.

### Changed

- **The README is a front door, not the manual.** The language guide it used to
  hold — 3,900 lines of it — is now [LANGUAGE.md](LANGUAGE.md), and the README
  is install, a taste of the language, and where to go next. The website is
  generated from `LANGUAGE.md` and its pages are unchanged. Release archives
  carry `README.md`, `LANGUAGE.md` and `DOCS.md`, so an offline copy is still
  the whole manual.

### Fixed

- **`Io.stdin`, `Io.stdout` and `Io.stderr` are documented** as values with
  types, rather than only mentioned in the prose around them.
- **`Math.pow`'s parameters are called `base` and `exp`**, not `a` and `b`.
- **`String.find`'s second argument is `needle`, not `pattern`** in signature
  help. It takes literal text; the name was merely unhelpful before
  `String.gsub` existed and wrong once it did.
- **`local finally = 1` says why it is rejected.** `finally` was reserved by the
  parser but missing from the list the token helpers consult, so a name
  collision with it produced a bare parse error instead of "`finally` is a
  reserved word — choose another name", and `obj.finally` would not parse as a
  member access although `obj.try` did.
- **`saule install` explains a mingw toolchain.** A native package whose
  dependencies reach `windows-sys` cannot link on a Windows host whose default
  Rust toolchain targets `x86_64-pc-windows-gnu` without mingw's `dlltool`
  installed. The failure was reported as "the package failed to build", leaving
  the reader to decode a linker error whose cause was never the package. It now
  names the toolchain, says so, and gives the one-line fix.
- **Two dead links in the standard-library reference.** `Bytes.of` and
  `Bytes.byte` pointed at `../README.md#the-byte-type`, which the website's
  link rewriter did not match and published verbatim.

## 26.21

### Fixed

- **`saule fmt` keeps what was written.** `string[]` no longer becomes
  `table<integer, string>`, and neither do `T[,]`, `T[]?` or `(fn() -> T)[]`. String
  escapes stay escapes, `["key"]` keeps its brackets, and `(a) | (b) | c` gains no
  extra parentheses. A comment at the top of a lambda argument stays inside it, and
  a long `f(fn() … end)` is no longer split on to separate lines.
- **Hover and inlay hints know more types.** A call to an imported function, an
  imported variable, a `for` variable, a match binding and a `catch` variable are
  all typed, so `for tag in self.tags` shows `tag: string` and hover stops saying
  `any` for them. Signature help works on imported functions too.

## 26.20

### Added

- **`saule test`** runs every top-level `fn test_name()` in `tests/` and in files
  ending `_test.sau`.
- **Stack traces** on runtime errors and uncaught `throw`s.
- **`saule.lock`** records the exact commit of each package. `saule install`
  restores it and `saule update` moves it. Commit this file.

### Fixed

- An arithmetic expression with many terms no longer hangs. Time doubled or worse
  with every `+ - * / %`, so 18 terms effectively never finished, in `saule run`,
  `saule check` and the editor.

## 26.19

### Changed, may break existing code

- These are now compile errors rather than failures when the line runs: `#`, calling,
  indexing, member access and `for ... in` on a type that does not support them,
  a class missing a method its interface requires, and assigning to an enum variant.
  A program with such a mistake on a line that never runs will no longer compile.
- `saule check` and the editor now also report what the compiler rejects, such as
  unknown named arguments and using a name before its declaration.

### Fixed

- The language server updates files that import a changed module, including when
  the change comes from outside the editor, and when a file is closed unsaved.
- Hover and inlay hints keep working when a file has a syntax error elsewhere.
- Members of generic class values, such as `Box<integer>`, resolve in the editor.
- `self.super(...)` in a class extending `Parent<integer>` type-checks.
- A variadic parameter is a table in the function body, not its element type.
