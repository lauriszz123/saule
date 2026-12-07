# CircleCI setup

Everything CI does for Saule, and the one-time setup behind it. The pipeline
itself is [.circleci/config.yml](../../.circleci/config.yml), which is commented at
least as heavily as this file — read it for *why* a job is shaped the way it
is; this is *what has to be clicked once*.

| Concern | Lives on | Why |
|---|---|---|
| Code, issues, pull requests | **GitHub** | Source of truth |
| CI (`cargo test`, fixtures, lints) | **CircleCI**, Docker | Free, no local machine involved |
| Release builds — Linux ×3 | **CircleCI**, Docker | aarch64 is cross-compiled and qemu-verified |
| Release builds — macOS ×2, Windows | **CircleCI**, hosted macOS and Windows | Both are on the free plan's credits |
| Release archives | **GitHub** Releases | What `install.sh` downloads |
| Docs site + installer URL | **GitHub Pages** | Keeps the installer URL stable forever |

The split matters in one direction only: the installer downloads from
`github.com/lauriszz123/saule/releases/download/…`, which is an anonymous
download with no rate limit and a URL that never changes. Nothing a user
touches knows which CI built the binary.

---

## The branch policy

**`main` publishes. Pull requests get tested. Nothing else runs.**

The flow: branch off `develop`, push the branch, open a pull request into
`develop`. It merges once CircleCI's `test-linux`, `test-macos`, `test-windows` and
`check-www` are green on it **and** the code owner (`.github/CODEOWNERS`) has
approved. The owner may also push to `develop` directly; nobody else can.
`develop` reaches `main` the same way — by pull request, merged by the owner,
which is the only way anyone can update `main`. GitHub's rulesets enforce all
of this; the CircleCI side is below.

- **Push or merge to `main`** → tests run on Linux, macOS and Windows; if all
  three pass, all six archives are
  built and a GitHub Release is created, tag included. The version generates
  itself (`scripts/next-version.sh` takes the next build number after the
  highest existing `v26.*` tag), so nobody types a version number.
  The release is created as a **pre-release**, so `install.sh` offers it on
  the `latest` channel immediately and on the default `stable` channel not at
  all — see *Blessing a stable release* below.
- **Push to a branch with an open pull request** (`develop` included, through
  its PR into `main`) → the `pr-check` workflow runs the four test jobs on its
  head commit. That is the required check GitHub waits for.
- **A later push to the same pull request** → only the test jobs that have
  not passed yet in this PR run. One that already passed is skipped in
  seconds and still reported green; one that failed runs again until it
  passes. The trade: a push that fixes one platform is not re-tested on the
  others, so it can break one unseen and reach `develop` — but not a
  release, because of the next two lines.
- **A new pull request** → every job runs, even from a branch that had a PR
  before (every `develop` → `main` release PR is new): the markers are kept
  per PR number, so an earlier PR's never match. Runs that belong to no PR
  (the release on `main`) always run in full.
- **Push to a branch with no pull request** → nothing runs. The project is on
  the GitHub App integration, and its one trigger (**Project Setup →
  build-and-test → Trigger on…**) is set to *PR opened or pushed to, default
  branch and tag pushes*. Not *All pushes*: that would run `pr-check` on
  every branch push and spend credits on it. The tag pushes it also catches
  — one per release — start a pipeline in which `pr-check` declines to run.
- **`[skip ci]` in the merge commit's message** → not even a pipeline. This is
  the hatch for a merge into `main` that should not cut a release: a typo in a
  comment, a README tweak. Put it in the title when merging the PR.

## 1. The project connection

**If the project is already connected on CircleCI, leave it alone.** A project
is a link between CircleCI and the GitHub repository; it holds no pipeline
definition of its own. Every run reads `.circleci/config.yml` out of the
commit it is building, so replacing that file is the whole migration — there
is nothing to re-create, re-import, or re-authorise.

Two leftovers from the onboarding are worth clearing:

1. **The `circleci-project-setup` branch.** CircleCI's setup wizard pushed a
   generated config there (build-node / test-java / test-rust against
   `cimg/rust:1.70`). It is superseded, and leaving it invites someone to
   merge it back:

   ```bash
   git push github --delete circleci-project-setup
   ```

2. **The trigger's branch scope.** **Project Settings → Triggers** — if the
   wizard set it to build `circleci-project-setup`, or only that branch, point
   it at the repository's default branch (or all branches; the config's own
   `when:` is what keeps `develop` idle either way).

Connecting from scratch, if it ever comes to that: **circleci.com → Projects →
Create Project → `lauriszz123/saule`**, then "Fastest: use an existing config".

**GitHub Actions is not involved and does not need to be unblocked.** There are
no workflows left in the repository — the two website ones were deleted along
with `.github/`. GitHub keeps three jobs and no more: hosting the code, hosting
the Releases, and serving Pages.

One consequence worth pinning down: **Settings → Pages → Source must be "Deploy
from a branch" → `gh-pages` / (root)**. The other mode ("GitHub Actions") now
has no workflow behind it, and the installer one-liners are served from that
site.

---

## 2. The release token

The publish job is the only job that writes anything outside CircleCI, and the
only one that needs a credential.

1. GitHub → **Settings → Developer settings → Personal access tokens → Fine
   grained tokens → Generate new token**.
   - Repository access: **only** `lauriszz123/saule`
   - Permissions → Repository → **Contents: Read and write** (this is what
     creates tags and releases). Nothing else.
   - Expiry: whatever will actually be remembered and rotated.
2. CircleCI → **Organization Settings → Contexts → Create Context**, named
   **`saule-release`** (the name is in `config.yml`; change both or neither).
3. Add an environment variable to it:

   | | |
   |---|---|
   | Name | `GITHUB_TOKEN` |
   | Value | the token |

4. Restrict the context to a security group if the org has one. Only the
   `publish` job requests it, so nothing else in the pipeline can read it.

If the token is missing the publish job stops with a message saying so rather
than half-creating a release.

---

## 3. Before the first run: clear the stale `v26.1` tag

`v26.1` was tagged and pushed on 2026-07-30 and never built or released — it
predates all of this and sits 104 commits behind `main`. While it exists the
first release this pipeline cuts is `26.2`, because the build number is one
past the highest existing tag.

The first release should be **`26.1`**, so delete it — locally and on GitHub —
before the first push to `main`:

```bash
git tag -d v26.1 && git push github --delete v26.1
```

With no tags left, `scripts/next-version.sh` yields `26.1`, and local builds in
the meantime report `26.1-dev+<sha>` — the same number they are heading toward.
Do not try to publish the old tag instead: a build from today's `main` would be
labelled with a commit from weeks ago.

---

## 4. Cutting a release

Merge `develop` into `main` by pull request. That is the whole procedure —
and the only one: the `main` ruleset refuses a direct push from anyone,
owner included.

```bash
gh pr create --base main --head develop --title "Release"
# once the checks are green:
gh pr merge --merge
```

Run the three test suites on `develop` first (next section), so a platform
break turns up before the merge rather than as a release that did not happen.

The pipeline then: runs the tests on Linux, macOS and Windows → resolves the
version → builds six archives,
each one *executed* to confirm it reports the version the release claims →
checksums them and refuses a partial set → creates the tag and the Release and
uploads seven assets.

### Blessing a stable release

The two install channels are one flag on the GitHub release, and nothing else:

| Channel | What the installer resolves | How |
|---|---|---|
| `stable` (default) | newest release **not** marked pre-release | the `/releases/latest` redirect, which GitHub excludes pre-releases from |
| `latest` | newest release of any kind | `releases.atom`, which lists them |

Every pipeline publishes a pre-release, so **`stable` does not move on its
own**. Blessing a build is one command against a release that already exists,
with no rebuild and no second pipeline:

```sh
gh release edit v26.22 --prerelease=false --latest
```

`--latest` is passed explicitly because GitHub otherwise picks its "latest
release" by creation date; stating it keeps the pointer under control.
Always bless **forward** — blessing an older build than the current stable
would move users backwards.

What qualifies a build is written down in [STABILITY.md](../../STABILITY.md), not
here, because it is a promise to users rather than a pipeline detail.

Neither channel appears in a version number: `26.22` is `26.22` on both. A
`-stable` tag suffix was considered and rejected — it would collide with the
`-dev+<sha>` suffix that means "not a release", sort *before* `26.22` under
semver precedence, and break `min_saule_version`, which is a plain numeric
dotted compare.


Work on a branch of `develop`:

```bash
git switch develop && git pull github develop
git switch -c fix/whatever
git push -u github fix/whatever
gh pr create --base develop
```

---


### Where the version comes from, and why nothing is committed back

The number advances on its own, once per release, and **no commit to `main` is
involved**:

1. The `version` job runs `scripts/next-version.sh`, which reads the `v26.*`
   tags that exist and takes the next build number — `26.1`, then `26.2`, then
   `26.3`. It writes that one string into the pipeline's workspace, so all six
   builds agree on it even if something else lands mid-pipeline.
2. Each build exports it as `$SAULE_VERSION`, which
   [crates/saule-version/build.rs](../../crates/saule-version/build.rs) bakes into
   the binaries. `saule --version`, `saule-lsp --version` and `Saule.version`
   all read it back out of the compiled binary.
3. The publish job creates the tag. **The tag is where the number is stored**,
   which is what makes the next run compute the next number.

So the list of published tags *is* the version state. Nothing writes a version
into `Cargo.toml`, and CI never pushes a commit — a CI that commits to the
branch that triggers it is how a pipeline ends up triggering itself.
`[workspace.package] version = "26.0.0"` in `Cargo.toml` carries exactly one
piece of information, the **year**, and it is the one line to change each
January.

Between releases a local build reports `26.4-dev+1a2b3c4` — the number it is
heading toward, marked dev, so a development binary can never be mistaken for
a release.

### Testing every platform before merging

**Trigger Pipeline** on `develop` with parameter `test-only` = `true`. That
runs the Linux, macOS and Windows suites and nothing else — no version, no
builds, no publish, even if triggered on `main`.

```bash
curl -X POST https://circleci.com/api/v2/project/gh/lauriszz123/saule/pipeline \
  -H "Circle-Token: $CIRCLE_TOKEN" -H 'content-type: application/json' \
  -d '{"branch":"develop","parameters":{"test-only":true}}'
```

### Rehearsing first — do this before the first real one

A dry run builds and verifies all six platforms and publishes nothing. From
the CircleCI UI: **Trigger Pipeline**, add parameter `dry-run` = `true`, and
pick whichever branch is to be built. It works from `develop` too, which is
the way to prove a change on all six platforms before merging.

The classic API form, for a project on the GitHub OAuth integration:

```bash
curl -X POST https://circleci.com/api/v2/project/gh/lauriszz123/saule/pipeline \
  -H "Circle-Token: $CIRCLE_TOKEN" -H 'content-type: application/json' \
  -d '{"branch":"develop","parameters":{"dry-run":true}}'
```

A project on the newer GitHub App integration uses
`/api/v2/project/<project-id>/pipeline/run` with a `definition_id` instead;
the UI button is easier than looking those up.

### Re-cutting after an infrastructure failure

If a build fails for a reason that is not the code — a runner dies, a network
blip — just re-run the pipeline from CircleCI. Nothing was published, so
nothing is half-done, and the next attempt takes the same version number.

If a tag exists but the Release does not, pass the version explicitly:
`release-version` = `26.2`. That path is allowed to reuse an existing tag,
which the auto-generated path deliberately is not. It still refuses if a
Release exists for that tag: **a published version is never rebuilt.**

---

## 5. Verifying the whole thing once

```bash
# 1. A dry run proves all six platforms build and self-verify.
#    Trigger Pipeline → dry-run = true

# 2. Merge to main and let it publish, then confirm the installer sees it:
curl -sI https://github.com/lauriszz123/saule/releases/latest | grep -i location

# 3. Install into a scratch directory rather than over the real toolchain:
SAULE_HOME=/tmp/saule-test SAULE_NO_MODIFY_PATH=1 \
  sh -c 'curl -fsSL https://lauriszz123.github.io/saule/install.sh | sh'
/tmp/saule-test/bin/saule --version
/tmp/saule-test/bin/saule-lsp --version
```

Then the real check, and the one the plan calls "done": a machine that has
never had Saule on it — a fresh VM, a colleague's laptop, one of each OS —
going from nothing to a working `saule --version` with one command.

---

## 6. What this costs

The free plan covers all of it, but macOS and Windows draw on a smaller pool
(30,000 credits/month) than Linux and Docker do. A release builds two macOS
archives and one Windows archive, and the release profile is fat LTO with one
codegen unit, so those three jobs are the expensive part of the month.

That is the reason `[skip ci]` exists in the branch policy above: with `main`
publishing on every push, a habit of merging documentation fixes straight to
`main` is a habit of spending macOS credits on them. Batch work on `develop`
and merge in meaningful chunks.

Two knobs if it ever matters:

- `resource_class` on `build-linux` (currently the default `medium`) — raising
  it costs credits, lowering the wall clock.
- Dropping `x86_64-apple-darwin`. Intel Macs are the one platform in the
  matrix with a shrinking population, and it is the archive whose runtime
  check depends on Rosetta being present on the builder (see the warning path
  in `.circleci/build-unix.sh`).

---

## 7. Things the pipeline deliberately does not do

- **The Rust toolchain does not float.** Every job pins **1.98** — the Docker
  image tag on Linux, `--default-toolchain` on macOS and Windows. A floating
  `rust:1-bookworm` means a new stable can turn `main` red without a commit,
  and `main` is the branch that publishes. It happened on the first dry run:
  1.98 added `chunks_exact_to_as_chunks`, and the graphics package — since
  split out to its own repository — failed on code that had not changed in
  months.

  Bumping it is a deliberate commit: change the tag and the two
  `--default-toolchain` lines, run CI's clippy locally (below), fix what the
  new release found, push to `develop`, dry-run.

### Running CI's exact clippy locally

Worth getting right — the alternative is discovering one lint per pipeline
run, and each run is ten minutes.

```bash
rustup toolchain install 1.98.0 --profile minimal --component clippy
TC="$HOME/.rustup/toolchains/1.98.0-$(rustc -vV | sed -n 's/host: //p')/bin"
PATH="$TC:$PATH" cargo clippy --workspace --all-targets -- -D warnings
```

**`rustup run 1.98.0 cargo clippy` does not do this**, which is a trap worth
knowing about. `cargo clippy` is a subcommand: cargo resolves it by looking
for `cargo-clippy` on `PATH`, and a Homebrew Rust puts one in
`/opt/homebrew/bin`. So `rustup run` reports the pinned cargo while silently
linting with the Homebrew clippy — clean runs locally, failures in CI, and
nothing in the output says which clippy spoke. `cargo clippy --version` is the
check: it must print the pinned version, not the system one.

Note also that a repeated `cargo clippy` replays cached results instead of
re-linting. Point it at a scratch `--target-dir` when a real answer is needed.

- **`cargo fmt --all --check` does not fail the build.** The tree carries
  formatting drift that predates any CI, and `main` publishes — a blocking
  gate would mean no release could be cut until the entire backlog was cleared
  in one commit. It reports the drift and moves on. Clear it crate by crate
  (not with a blanket `cargo fmt --all`: some files here are CRLF and a
  wholesale reformat rewrites their line endings too), then make the step
  blocking. clippy and the test suites *are* blocking, and a red one means no
  archives are built and no release is created.

- **No tag-push pipelines.** The publish job creates the tag through the GitHub
  API, so there is exactly one publisher and nothing to race with. Pushing a
  `v26.7` tag by hand starts nothing.
- **No release builds on pull requests.** Use `dry-run` for that.
- **No website deploy.** The site is still published by hand with
  `www/scripts/deploy-gh-pages.sh` (`.ps1` on Windows). CI *checks* the site —
  samples compile, generated docs are in sync, Astro builds — but does not
  publish it. Automating that needs a git-push credential in CI, which is a
  bigger blast radius than the release token, and the installer URL only
  changes when the scripts do.
- **No editor plugin publishing.** VS Code, IntelliJ and Neovim now live in
  their own repositories and are RELEASE_PLAN step 4; all three need
  marketplace accounts and tokens before any CI can do anything for them.
  Stamp the release version into a plugin's manifests, in its own repository,
  before packaging it — `npm run stamp -- <version>` for saule-vscode,
  `scripts/stamp-version.sh <version>` for saule-intellij.
