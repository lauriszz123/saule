<img src="brand/png/saule-logo-512.png" alt="Saule" width="128" align="right">

# Saule

A statically typed, class-oriented scripting language with Lua's simplicity and
runtime model — minimal to write, checked before it runs.

Saule is for writing **whole programs** (tools, apps, games) in a language
that reads like Lua, with a compiler, formatter, test runner, package
installer and language server in one install. It is its own language and
runtime, not a type layer over Lua: it does not run Lua code. If your code
has to live inside a Lua host, Luau or Teal is the better fit;
[Why Saule](https://lauriszz123.github.io/saule/guides/why-saule/) goes
through the difference.

**[Website](https://lauriszz123.github.io/saule/)** ·
**[Playground](https://lauriszz123.github.io/saule/play/)** ·
**[Tour](https://lauriszz123.github.io/saule/guides/tour/)** ·
**[Coming from Lua](https://lauriszz123.github.io/saule/guides/from-lua/)** ·
**[Language guide](./LANGUAGE.md)** ·
**[Standard library](./DOCS.md)** ·
**[Changelog](./CHANGELOG.md)**

---

## Install

**macOS and Linux**

```sh
curl -fsSL https://lauriszz123.github.io/saule/install.sh | sh
```

**Windows**

```powershell
irm https://lauriszz123.github.io/saule/install.ps1 | iex
```

Then open a new terminal and check it:

```sh
saule --version
```

The installer picks the right build for the machine, verifies it against the
release's `SHA256SUMS`, and installs `saule` and `saule-lsp` into `~/.saule/bin`.
`saule upgrade`, or running it again, upgrades in place, and `saule uninstall`
removes it again.

That installs the **stable** channel. For the newest build of all, give the
installer `SAULE_CHANNEL=latest`, on the `sh` after the pipe (before `curl`
it reaches only `curl`):

```sh
curl -fsSL https://lauriszz123.github.io/saule/install.sh | SAULE_CHANNEL=latest sh
```

On Windows, `$env:SAULE_CHANNEL='latest'` before the `irm`. The choice is
remembered, so later upgrades stay on it. Full details, options and a
build-from-source path are in the
[installation guide](https://lauriszz123.github.io/saule/guides/installation/).

### Update notices

Release builds check the remembered update channel in the background at most
once a day per channel. The check uses the same installer lookup as `saule upgrade`: it
fetches the installer and asks GitHub for release information. It doesn't
send any source files or dependency lists. The result is cached in
`SAULE_HOME` (`~/.saule` by default). Normal commands don't wait for the check.

A newer cached release is announced once, on stderr, when stderr is a terminal.
Checks are skipped in CI and development builds. Set `SAULE_NO_UPDATE_CHECK=1`
to disable automatic notices and checks; `saule upgrade` still works manually.

## A taste

```luau
class Player
    name: string              -- public field
    local health: integer     -- private: `local` is the access modifier

    static maxHealth: integer = 100

    fn init(name: string)
        self.name = name
        self.health = Player.maxHealth
    end

    fn damage(amount: integer)
        self.health = self.health - amount
    end

    fn isAlive() -> boolean
        return self.health > 0
    end

    fn status() -> string
        return self.name .. ": " .. self.health .. " HP"
    end
end

local p = Player("Arthur")
p.damage(40)
println(p.status())   -- Arthur: 60 HP
println(p.isAlive())  -- true
```

Types are checked before a single line executes, `integer` and `float` never
convert implicitly, and a variable cannot hold `nil` unless its type says `?`:

```luau
local nickname: string? = nil
local display: string = nickname ?? "no nickname"
```

That holds for tables too. A read that finds no element fails where it is
read, unless the code says what a missing one should be, and a failure at
run time can be caught:

```luau
local ages: table<string, integer> = { arthur: 30 }

println(ages["merlin"] ?? 0)        -- 0

try
    local n: integer = ages["merlin"]
catch e: RuntimeError
    println(e.message)              -- the table has no element at "merlin"
end
```

The [language guide](./LANGUAGE.md) covers classes, interfaces, enums, pattern
matching, generics, error handling and the module system.

## Commands

| Command | What it does |
|---|---|
| `saule run <file\|project>` | Run a script or a project |
| `saule repl [file\|project]` | Start an interactive REPL session |
| `saule build` | Build a project into one executable |
| `saule check` | Typecheck without executing |
| `saule test` | Run the tests in `tests/` and `*_test.sau` files |
| `saule fmt -w <file>` | Format source in place (without `-w` it prints the result) |
| `saule init [--lib] [--license ID]` | Scaffold a project or a library, with a license |
| `saule install` / `update` / `remove` / `list` | Manage dependencies |
| `saule publish [--dry-run] [--no-release]` | Validate and publish a package |
| `saule disasm` | Show the bytecode |

## Packages

A package is a public Git repository with a `saule.config` — there is no
registry and no central index.

```sh
saule install lauriszz123@saule-shine         # the newest tagged version
saule install lauriszz123@saule-shine:v0.1.0  # a specific tag or branch
saule install ../uikit                        # a project on this machine
saule install                                 # everything in saule.config
```

A package is `<owner>@<repo>`, optionally pinned with `:<version>`. It is
installed once, globally, and shared by every project. Dependencies resolve to
exact commits recorded in `saule.lock` — commit that file. A library declares
its own import name, so where it lives is independent of what is typed to
import it. What a package depends on is installed with it, at the highest
version anything asks for; two packages claiming one import name are told
apart with `saule install <owner>@<repo> --as <name>`. Use [`saule publish`](LANGUAGE.md#publishing-packages) to validate
a package, push a version tag, and optionally create a GitHub Release.

A path dependency is different in kind: it is used *where it lies*, so
edits take effect immediately. That is what to reach for with a library being
developed alongside the project that uses it.

## Editor support

| Editor | Install |
|---|---|
| VS Code | [Marketplace](https://marketplace.visualstudio.com/items?itemName=saule.saule) — `saule.saule` |
| JetBrains IDEs | [Marketplace](https://plugins.jetbrains.com/plugin/35823-saule) |
| Neovim | [`lauriszz123/saule-nvim`](https://github.com/lauriszz123/saule-nvim) |

All three use `saule-lsp`, which the installer puts on the `PATH`, and give
diagnostics, hover, go-to-definition, references, symbols, inlay hints,
signature help, completion and formatting.

## Built with Saule

- **[Saule Linux](https://github.com/lauriszz123/saule-linux)**: a minimal
  Linux distribution that boots straight into Saule, for netbooks and
  tablets. Its desktop is Saule too:
  [saule-wm](https://github.com/lauriszz123/saule-wm), the display server
  and window manager (a Mac's desktop on a computer, an iPad's on a
  tablet), and
  [saule-linux-apps](https://github.com/lauriszz123/saule-linux-apps), the
  apps it ships with: Files, Settings, Terminal, a web browser and more.
- **[saule-uikit](https://github.com/lauriszz123/saule-uikit)**: a
  declarative, SwiftUI-flavoured view toolkit, the one those apps are
  written in.
- **[saule-shine](https://github.com/lauriszz123/saule-shine)**: a
  Love2D-style 2D engine as a native package: windows, graphics on the
  CPU or the GPU, input and sound.
- **[saule-accel](https://github.com/lauriszz123/saule-accel)**:
  accelerated n-dimensional arrays, the native kernels behind numsol.

## Status

Saule is young and still changing. **Do not build something that cannot easily
be updated on it yet** — see [STABILITY.md](./STABILITY.md) for what may change and
[CHANGELOG.md](./CHANGELOG.md) for what already has.

Programs run on a bytecode VM. Over the [benchmark suite](./benchmarks/),
thirty-two programs each written once in Saule and once in Lua, it is level
with PUC Lua 5.4 overall: about twice as fast on some (closures, sorting,
string functions), up to about a third slower on others (coroutines, some
of the larger programs). There is no JIT.

What is planned, and what is known to be missing, is in the
[issues](https://github.com/lauriszz123/saule/issues), and the road to 1.0
is [discussion #104](https://github.com/lauriszz123/saule/discussions/104).

## Contributing

Bug reports and pull requests are welcome — see
[CONTRIBUTING.md](./CONTRIBUTING.md). Questions and ideas go in
[Discussions](https://github.com/lauriszz123/saule/discussions), and issues
labelled
[`good first issue`](https://github.com/lauriszz123/saule/labels/good%20first%20issue)
are a place to start. For a security problem, read
[SECURITY.md](./SECURITY.md) instead. Everyone taking part follows the
[Code of Conduct](./CODE_OF_CONDUCT.md).

## License

[MIT](./LICENSE).
