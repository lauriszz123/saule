---
title: "Project Configuration"
description: "Every Saule project has a saule.config file at the root:"
sidebar:
  order: 15
---

<!-- Generated from LANGUAGE.md by `npm run sync-docs`. Edit that file, not this one. -->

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
| `dependencies`      | Packages (`owner@repo`, pinned with `:version`) and paths to other Saule projects (each must itself contain a `saule.config`); `~/` expands to the home directory. Managed with `saule install` / `update` / `remove` — see [Packages](/saule/language/project-configuration/#packages) |
| `min_saule_version` | Refuses to run if the toolchain reports a lower version                                                                                                                                                                                           |
| `aliases`           | `owner@repo=name` entries: a package imported as `name` instead of its own name, for two packages that claim one (`saule install owner@repo --as name`) — see [What packages need](#what-packages-need)                                       |
| `license`           | The SPDX id of the project's license (`"MIT"`, `"Apache-2.0"`, …), written by `saule init` with the `LICENSE` file                                                                                                                                |
| `bundle`            | Files and directories `saule build` packs into the executable, relative to the project root (default `["assets"]`, when it exists) — see [Building an executable](/saule/language/project-configuration/#building-an-executable)                                                        |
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
[Testing](/saule/language/testing/).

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

```saule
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

```saule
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
