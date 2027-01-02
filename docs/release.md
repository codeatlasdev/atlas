---
title: "Releasing"
description: "How maintainers cut, promote and publish an Atlas release on the Stable, Beta and Alpha channels."
---

# Releasing Atlas (maintainers)

Releases are built and published by GitHub Actions on hosted runners when a maintainer pushes a `v*` tag, which `bun run release` does. CI runs on pull requests and on pushes to `main`/`release/**`; the Release workflow waits for the CI run of the tagged commit to pass before building. It pushes `main` (or `release/X.Y`) and the tag, which the agent guards refuse (docs/contributing.md "Agent guards"): run it as `ATLAS_MAINTAINER_OK=push bun run release <channel>`.

What the channels mean for users, and what Atlas promises on each, is in [Versioning and release channels](versioning.md). This page is how to cut them.

Atlas Mobile ships separately, from its own `mobile-v*` tags: `bun run mobile:release X.Y.Z`, then a maintainer's approval sends the tested build to the stores. Steps: [Atlas Mobile, "Releases"](mobile.md#releases-testers-then-the-stores).

## The flow

```text
main        ── alpha ── alpha ── alpha ──────────────────────────▶   bun run release alpha
   \
    release/1.4 ── beta ── fix ── beta ── (rc) ── stable ── fix ── patch
```

| Step | Run on | Command | Result |
|---|---|---|---|
| Next alpha | `main` | `bun run release alpha` | `v1.4.0-alpha.1`, `.2`, … |
| First beta | `main` | `bun run release beta` | creates `release/1.4` from `HEAD`, tags `v1.4.0-beta.1` on it |
| Next beta | `release/1.4` | `bun run release beta` | `v1.4.0-beta.2`, … |
| Release candidate (optional) | `release/1.4` | `bun run release rc` | `v1.4.0-rc.1`, … (needs a beta first) |
| Promote to Stable | `release/1.4` | `bun run release stable` | `v1.4.0`, the soaked beta plus version files |
| Hotfix | `release/1.4` | `bun run release patch` | `v1.4.1` |

Every command takes `--dry-run`, `--skip-checks`, `--force-soak` and `--bump major`. An explicit version works too (`bun run release 1.4.0-beta.2`) and follows the rules of its channel; it must be valid SemVer with an `alpha`, `beta` or `rc` label and a **dot before the counter**, and newer than every existing tag.

## The daily release

`.github/workflows/daily-release.yml` prepares the next alpha by itself; you publish it with one command. **The schedule is off** until the repository variable `DAILY_RELEASE` is `on` (`gh variable set DAILY_RELEASE -R codeatlasdev/atlas -b on`; off again: `gh variable delete DAILY_RELEASE -R codeatlasdev/atlas`). `gh workflow run daily-release.yml -f dry_run=true` only says what it would do, on or off.

```bash
bun run release:publish --dry-run          # check the waiting draft; changes nothing
bun run release:publish --key ~/.ssh/atlas-release    # check, sign, publish
```

Every day at 06:00 in São Paulo:

1. **Skip** when no note in `changes/` waits that a person would notice (notes whose areas are only `contributors`, `docs` or `site` do not count), when the last finished CI run of `main` failed (not while CI is off), when the version is already building, or when the waiting draft already holds every waiting note.
2. **The release commit is made off `main`**: `main` plus the version in the crates and `Cargo.lock`, and the notes joined into `CHANGELOG.md`, on `release-candidate/<main sha>`. Nothing is pushed to `main`, so no ruleset bypass is used, and **no tag exists yet**: an unpublished version number is never burnt.
3. **Checked and built.** A full CI run (every OS) of that commit (none while CI is off: the proof is the local gate), then `release.yml` with `commit=<sha>`: the same builds and launch checks as any release, a **draft** that names that commit, and the attestation.
4. **You are told once per version**: an issue `Daily release vX` with what is in it and the command (a failed build says so instead). The next day's edits of it send nothing. It is assigned to the repository variable `RELEASE_OWNER` (default `mvilacad`).
5. **Never two drafts.** A day with new notes builds again under the same version and replaces the draft, only after the new one passed; a failed build leaves yesterday's draft publishable.

`release:publish` refuses, changing nothing, unless: the draft is newer than everything published; `manifest.json` names the draft's commit; every file matches `SHA256SUMS`; every file is in an attestation made by this repository's release workflow (for a daily draft, run from `main`); the commit is one on `main` plus version lines, the changelog and removed notes; and the full CI passed on it; on a machine that deploys the site (the Cloudflare variables are set), the site media must be there too. A failed site deploy does not stop the steps after it, but the command ends non-zero and says what to run. Then it signs (`scripts/release-sign.sh`, [Release signing](#release-signing)), publishes (GitHub creates the tag on that commit), closes the issue, deletes the candidate branch, deploys the site, tells the reporters, and opens the pull request `chore/release-vX` that records the version on `main`. Merge it like any other; the next daily release is right even while it is open. Running the command again is safe.

A published release is taken back with [`release:yank`](#yanking-a-bad-release). The AUR package is not updated by daily releases.

## Commands

All from the repository root (`package.json` scripts, run with `bun run <name>`):

| Command | What it does |
|---|---|
| `bun run check` | The local gate (see [Contributing](contributing.md#the-gate)); CI runs the same checks. |
| `bun run release <alpha\|beta\|rc\|stable\|patch\|X.Y.Z[-pre.N]>` | Cut and publish a release: requires a green CI on `HEAD`, bumps, commits, tags and pushes; the tag push starts the Release workflow, which the script watches. |
| `bun run release:dry` | `scripts/release.sh --dry-run`: prints every step, changes and pushes nothing. Pass the request after it: `bun run release:dry alpha`. |
| `bun run release:test` | The release tooling's own tests: `bun test scripts` (version, branch, soak and diff-guard rules, CI scripts) and `python3 -m unittest scripts/test_generate_manifest.py`. |
| `bun run release:publish [vX.Y.Z[-pre.N]]` | Publish the waiting draft ([The daily release](#the-daily-release)): check it, sign, publish. For a tag with no release (a failed build), dispatch `release.yml` for it and publish. `--dry-run --json`, `--key FILE`, `--yes`. |
| `bun run release:yank X.Y.Z --reason "…"` | Withdraw a published version ([Yanking](#yanking-a-bad-release)); `--undo` gives it back. |

You can ask the rules directly, without changing anything:

```bash
bun scripts/release-version.ts next --request alpha --json   # {"version":"1.4.0-alpha.1","tag":…,"channel":"alpha","errors":[]}
bun scripts/release-version.ts next --request stable --json  # on main: {"errors":["stable releases are cut from release/X.Y …"]}
bun scripts/release-version.ts diff-guard --from v1.4.0-beta.2   # lists files a promotion may not change
```

## Prerequisites

- The right branch, working tree clean, in sync with its `origin` branch (the script checks; `--dry-run` relaxes the clean/sync checks and missing release notes become a warning).
- `gh` logged in with write access to `codeatlasdev/atlas` (`gh auth login`): it reads the CI result, dispatches and watches the Release run. The publish itself uses the workflow's own `GITHUB_TOKEN`, so no token is stored anywhere.
- `bun`, `cargo` and `git`. Nothing is built on your machine.
- **The gate is local while CI is off** (Atlas in alpha): `bun run release alpha` asks GitHub nothing it cannot answer. It prints `CI is off, nothing was tested on <commit>` and demands a local proof of `HEAD`'s tree from the last 24 h (`scripts/checks/proof.ts`: a whole `bun run check`, or `check:changed` of the change), and says which one it relies on. Without one, run `bun run check`. A failed dispatched run still stops it. `--skip-checks` skips all of this.
- For `beta`, `rc`, `stable` and `patch`, a **green `CI` run on `HEAD`** that tested it: a run made while CI was off does not count, dispatch one with `gh workflow run CI --ref <branch>`.
- **A full run, not a skipped one** (every channel but alpha). A green run can have tested little, so `bun run release` also demands one CI run of exactly `HEAD`'s tree with every job, macOS included, none left out by the changed paths (`scripts/ci-full.ts`): the run of the merged pull request whose head has that tree, or a dispatched run on `HEAD`. It prints which one. (A pull request never runs the aarch64 cross-compile, and its UI gallery renders the scenes its change reaches.) When there is none it stops and names the command: `gh workflow run CI --ref main` (the release branch when releasing from one); run the release again and it waits for that run.
- **Release notes** are the notes in `changes/` (one file per change, `bun run change:new`): the release joins them into the `## [X.Y.Z[-pre.N]]` section of `CHANGELOG.md` and deletes them. For an introduction or highlights, write that section by hand first; the entries are added under its headings. A version with neither is refused. Every Added or Changed Crew headline has a `Try:` line or `<!-- internal -->` (*What's new in the Crew* is built from them; `bun scripts/crew-news.ts check <version>` names the ones that do not, and the preflight and the release workflow's gate run it). `bun scripts/changes.ts preview` shows the notes waiting.

## What `bun run release` does

1. **Resume check.** If `HEAD` is already a pushed `vX.Y.Z[-pre.N]` tag whose GitHub Release does not exist (a previous publish failed), it only dispatches and watches the Release workflow for that tag (the same as `bun run release:publish vX.Y.Z`) and exits. It never bumps again. A promoted stable keeps its provenance: the workflow reads the `Promoted from:` line from the tag message again.
2. **Plan** (`scripts/release-version.ts`, unit-tested). Reads `Cargo.toml`, every `v*` tag (local and on `origin`), the branches and the current branch, then decides the next version or says why it cannot:
   - `alpha`: only on `main`. The base is the next minor after the current stable; it moves up a minor once `release/<base>` or any `beta`, `rc` or stable tag of that base exists (`--bump major` starts a new major). The counter is the highest existing `-alpha.N` **in the tags** plus one, not whatever `Cargo.toml` says.
   - `beta`: on `main` it creates `release/X.Y` and tags `X.Y.0-beta.1` there; on `release/X.Y` it increments `beta.N`, and is refused once an `rc` exists.
   - `rc`: on `release/X.Y`, after at least one beta.
   - `stable`: on `release/X.Y`, needs a beta or `rc` tag of that base, the soak below, and no existing stable tag.
   - `patch`: only on `release/X.Y`, `X.Y.(Z+1)`, and only after `X.Y.0` is out. On `main` it fails and explains the hotfix flow. `minor` and `major` no longer exist: use `alpha` / `beta`.
   - Explicit versions: same branch rules as their channel; counters glued to the label (`alpha10`), unknown labels, leading zeros and build metadata are rejected.
3. **Preflight.** On a machine that deploys the site (the Cloudflare variables are set), the site media is all there (`bun scripts/fetch-media.ts` fetches it); tree clean; the branch equals its `origin` branch (for a first beta, `main` equals `origin/main`); the tag exists neither locally nor on `origin`; `CHANGELOG.md` has a `## [<version>]` section or `changes/` has notes; for `stable`, the **promotion guard** below.
4. **Proof of HEAD** (skip with `--skip-checks`). `scripts/ci-passed.ts` waits for a `CI` run that tested `HEAD` and refuses a failed one. Alpha with CI off: it says that nothing was tested, and `scripts/checks/proof.ts` must name the local proof. Other channels: `scripts/ci-full.ts` demands the full run described in [Prerequisites](#prerequisites).
5. **Branch.** A first beta runs `git switch -c release/X.Y`.
6. **Bump.** Every `crates/*/Cargo.toml` (including `atlas-desktop`; `tauri.conf.json` has no version of its own and reads it from the crate) gets the same version; `cargo update --workspace --offline` refreshes `Cargo.lock`. The notes of `changes/` are joined into the version's section of `CHANGELOG.md` and deleted, in the same commit.
7. **Commit, tag, push.** Commit `chore(release): vX.Y.Z[-pre.N]`, annotated tag, then `git push --atomic origin <main|release/X.Y> <tag>`: the branch and the tag land together or not at all.
8. **Push the tag; GitHub runs `release.yml`** (gate → macOS, Linux and Windows builds, Arch package → Linux verification in containers → publish). The script watches the run (`gh run watch`), then deploys the site. A failed deploy does not stop the remaining steps (the release is already public), but the command ends non-zero and says what to run.
9. **Sign and publish** (`scripts/release-sign.sh <tag>`, the same for every channel, a stable promotion included). `release.yml` leaves the release a **draft**, so nothing is public yet. The script downloads `SHA256SUMS`, prints it, signs it with your offline key, checks the signature against the keys in the repository, uploads `SHA256SUMS.sig` and only then publishes the draft ([Release signing](#release-signing)). With a key configured an unsigned release is never published and the site is not deployed. Then it deploys the site.
10. **Tell the reporters** (`scripts/release-notify.ts <tag>`, last, after the site). `Fixes #N` closes an issue at merge, days before the alpha that carries it ships, and says nothing about what to run. The script comments `Fixed in vX (alpha channel)`, with how to get it, on every issue closed as completed (not "not planned", not `type: question`, `status: wontfix` or `status: duplicate`) between the commit time of the previous release tag and this one, and on the reports that were marked as duplicates of them. An issue that already carries one of its comments (hidden `<!-- atlas-fixed-in:vX -->` marker) is left alone, so a rerun or the next release never tells anyone twice. It never fails the release. Rehearse or repeat it by hand: `bun run release:notify <tag> --dry-run` prints one line per comment (and the full text once), `bun run release:notify <tag>` writes them.

### Promotion guard (stable)

Stable is **the soaked prerelease plus version metadata**. Before bumping, `release.sh stable` diffs the newest `beta`/`rc` tag of the line against `HEAD` and allows only `Cargo.toml` files (the root and `crates/<name>/Cargo.toml`), `Cargo.lock` and `CHANGELOG.md`. Anything else is refused with the file list:

```text
✗ stable must be v1.4.0-beta.2 plus version metadata, but these files changed since it:
crates/atlas-core/src/lib.rs
Re-cut a beta/rc that includes them and let it soak, or revert them from release/1.4.
```

The tag message records `Promoted from: v1.4.0-beta.2` and the `publish` job copies it into the manifest as `promoted_from`, so anyone can re-run the same diff later.

### Soak

During the alpha era the minimum is **48 hours** between the newest beta/`rc` tag of the line and `stable` (measured from the tag's creation date). `stable` inside the window fails with the age and the override:

```text
✗ soak not met: the last 1.4.0 prerelease is 10h old, stable needs at least 48h (override with --force-soak; it is recorded in the release notes)
```

`--force-soak` lets it through and the tool adds a `> Soak override: promoted after 10h …` line under the version's `CHANGELOG.md` heading, so it ships in the release notes. A date that cannot be read also needs `--force-soak`; the soak is never assumed met. Use it for security fixes, not for impatience.

## Hotfixes

Fix on `main` first, then bring the commit to the release branch with provenance:

```bash
git switch main && git pull           # land the fix on main through a normal PR
git switch release/1.4 && git pull
git cherry-pick -x <sha>              # -x records "(cherry picked from commit …)"
# write the "## [1.4.1]" section in CHANGELOG.md, commit it
bun run release patch                 # v1.4.1, stable
```

Only the newest stable line gets fixes. If a hotfix touches code the next beta also carries, it reaches Beta and Alpha through `main`.

## What the release workflow does

`.github/workflows/release.yml`, a handful of jobs on GitHub-hosted runners (one of them takes the macOS binaries [CircleCI compiled](#where-the-macos-binaries-are-compiled); the Windows build is a chain of seven, three of them optional). It runs on a `v*` tag push, or by hand (`workflow_dispatch` with the `tag` input, which is what `bun run release:publish` does). A third way, [build only](#build-only-test-main-end-to-end-before-a-release), builds and verifies everything and publishes nothing. Every job that builds checks out `refs/tags/<tag>`, and the version comes from the tag name (`TAG`, which is `inputs.tag` or the pushed ref). Every build job starts with the composite action `.github/actions/release-toolchain` (its Linux packages, the Rust toolchain and cross targets, and `SOURCE_DATE_EPOCH` = the commit time), so no job has its own copy of that setup.

1. **`gate`** (`ubuntu-latest`): `scripts/ci-passed.ts` waits for the `CI` run of the tagged commit and fails the release unless it finished `success`. The release never re-runs the tests; it trusts the one CI run of that exact commit. One exception needs no waiting: a tagged commit that is only the version bump of a parent with a full run. `scripts/release-bump.ts` proves it from the parent: it writes the crate versions, `Cargo.lock` and the joined `CHANGELOG.md` again, expects every note of `changes/` deleted, and any other byte that differs (a forced soak's note too) means the normal wait. The commit's author and message are not read, and any error means the normal wait. While CI is off, a tag of an alpha goes through with `CI is off, nothing was tested on <commit>`; any other tag is refused until a dispatched run tested its commit.
2. **`mac-binaries`** and **`build`** (`macos-latest`, after `gate`; `macos-14` was retired by GitHub): the compiled binaries come from CircleCI, or from this job when CircleCI has none ([Where the macOS binaries are compiled](#where-the-macos-binaries-are-compiled)). `build` gives the CLI an ad-hoc `codesign` (so Gatekeeper does not SIGKILL the binary; with the Developer ID secrets set, the [Developer ID signature](#macos-signing-and-notarization) instead), package `atlas-<version>-aarch64-apple-darwin.tar.gz` plus a `.sha256`. The CycloneDX SBOM of the CLI's dependencies becomes `atlas-<version>-sbom.cdx.json`. Then Atlas Desktop: `cargo tauri bundle --bundles app,dmg` (ad-hoc signed through `bundle.macOS.signingIdentity: "-"`, or Developer ID signed and notarized, see [macOS signing and notarization](#macos-signing-and-notarization)), packaged as `Atlas-<version>-aarch64-apple-darwin.app.tar.gz` (what `atlas app` and `atlas update` install) and `Atlas-<version>-aarch64-apple-darwin.dmg` (manual download), each with a `.sha256`.
3. **`build-linux`** (`ubuntu-22.04`, after `gate`): the CLI (`atlas-<version>-x86_64-unknown-linux-gnu.tar.gz`) and Atlas Desktop through `cargo tauri build` with `tauri.linux.conf.json`: an AppImage, a `.deb` and an `.rpm`, each with a `.sha256`.
   **`build-linux-arm64`** (`ubuntu-22.04-arm`, a native GitHub arm64 runner, after `gate`, in parallel with `build-linux`): only the CLI, `atlas-<version>-aarch64-unknown-linux-gnu.tar.gz` plus its `.sha256`, built with `cargo build --release --locked -p atlas-cli` (no desktop app, no packages). It exists for crew servers on arm64 (AWS Graviton, Oracle A1, Hetzner CAX): `atlas crew install` and `atlas crew update` pick the asset from the server's `uname -m`. `ubuntu-22.04-arm`, not 24.04, for the same reason `build-linux` uses 22.04: the binary then runs on any glibc >= 2.35 (Ubuntu 22.04, Debian 12). `manifest.json` lists it under `aarch64-unknown-linux-gnu` with `cli` and `daemon` only, and `publish` waits for it.
4. **`build-arch`** (`archlinux:base-devel` container, after `build-linux`): repackages the `.deb` with `makepkg` (`packaging/arch/`) into a `.pkg.tar.zst` plus the rendered `PKGBUILD`.
5. **`verify-linux`** (`ubuntu-latest`, four containers in parallel: `archlinux:latest`, `fedora:latest`, `ubuntu:24.04`, `debian:stable`; after `build-linux` and `build-arch`): nothing Linux is published unless it was executed first (#283, #312). In a fresh container the distro's own tool installs its package (`pacman -U` the `.pkg.tar.zst`, `dnf install` the `.rpm`, `apt install` the `.deb`, so a missing runtime dependency fails here), then `atlas --version` (it must contain the tag's version) and `atlas doctor --json` run, and then **both the AppImage and the package's `atlas-desktop` are opened** by `scripts/linux-launch-check.ts` on a private headless sway with Mesa llvmpipe (no GPU, no display). The script fails on a crash or exit of the app, a window that never maps, a page that stays one flat colour, a missing or replaced `WebKitWebProcess`, a crash/EGL/CSP/console marker on stderr, any error line in the app's own `~/.atlas/desktop/app.log` and a coredump (exit codes and reasons: the header of the script). Screenshots and logs are uploaded as the `verify-linux-<distro>` artifacts, pass or fail. One red container blocks `publish`.
6. **`windows-binaries` → … → `build-windows`** (`ubuntu-22.04`, after `gate`, `cargo xwin`): the CLI, Atlas Desktop's binary, the NSIS installer (`Atlas-<version>-x86_64-pc-windows-msvc-setup.exe`) and `Atlas-Setup.exe` with that installer embedded (see [Windows installer](#windows-installer-atlas-setupexe)), as a chain of jobs with the optional signing jobs between them ([Windows code signing](#windows-code-signing-signpath-foundation)); the last one, `build-windows`, packs `atlas-<version>-x86_64-pc-windows-msvc.tar.gz` and the installers, each with a `.sha256`.
7. **`verify-windows`** (`windows-latest`, after `build-windows`): the Windows files are executed, not only cross-built (#312). `scripts/windows-launch-check.ps1` checks every `.sha256`, unpacks the CLI archive and runs `atlas.exe --version`, installs `Atlas-Setup.exe --silent`, opens the installed `atlas-desktop.exe` (a window, still up after a settle, a screen that is not one colour, `~\.atlas\desktop\app.log` empty), uninstalls with `Atlas Uninstall.exe --uninstall --silent --remove-data`, then does the same with the plain NSIS installer `/S` (what `atlas app` and `atlas update` run) and its `uninstall.exe /S`. A first step runs the check on a program that is not an app and requires it to fail. Screenshots and logs are the `verify-windows` artifact.
8. **`verify-macos`** (`macos-latest`, after `build`): `scripts/macos-launch-check.sh` checks every `.sha256`, runs the CLI tarball's `atlas --version`, mounts the `.dmg` and verifies the code signature of the `Atlas.app` in it, unpacks the `.app.tar.gz` (what `atlas app` installs) and requires the same bundle version, then opens the app from each (a window on screen, still up after a settle, `~/.atlas/desktop/app.log` empty). Same negative control; the evidence is the `verify-macos` artifact. The app runs from a copy in a temporary directory, never from `/Applications`.
9. **`publish`** (`ubuntu-latest`, after the builds and the three `verify-*` jobs): `scripts/generate-manifest.py` writes `manifest.json` (`version`, `date`, `assets`, plus `channel`, `prerelease`, `commit` and, for a promotion, `promoted_from`); a `SHA256SUMS` file covers every asset and the manifest; then the GitHub Release (`softprops/action-gh-release`, with the run's own `GITHUB_TOKEN`). `promoted_from` comes from the `Promoted from: …` line in the tag message, which `release.sh stable` writes. The body is the version's `CHANGELOG.md` section followed by the install/update instructions; for a prerelease it opens with a line saying which channel the build is on (and, for a default-channel build that GitHub marks "Latest", that it is still not offered on the Stable channel).
   A GitHub Release is created as a **draft** (the run's own `GITHUB_TOKEN`, `contents: write`); it becomes public when a maintainer signs `SHA256SUMS` ([Release signing](#release-signing)). The `SHA256SUMS` built here is also kept as the `sha256sums` workflow artifact.
10. **`attest`** (`ubuntu-latest`, after `publish`, never in a build-only run; `contents: read`, `id-token: write`, `attestations: write`): `actions/attest` with `subject-checksums: SHA256SUMS`, so GitHub records a signed attestation for every asset in the file. It cannot publish or sign a release; it is the second layer, for people and tools that use `gh attestation verify`.

A release is built cold on purpose: there is no cargo cache, because a release is never built from a restored one.

**The crew server end-to-end test** (`.github/workflows/crew-e2e.yml`, [what it checks](crew.md#end-to-end-test-on-real-systemd)) installs a crew server on real systemd and runs tasks on it. It runs nightly and on pull requests that touch the crew, and it is a reusable workflow. To make a release wait for it, add a job to `release.yml` and put it in `publish`'s `needs` and `if`:

```yaml
  crew-e2e:
    name: Crew server E2E
    needs: gate
    uses: ./.github/workflows/crew-e2e.yml
```

Before releasing, `gh workflow run crew-e2e.yml --ref main` (it is also on the nightly schedule) and read the result: a crew release is the one thing no other job installs on a server.

The GitHub flags come from the tag's channel against the **default channel** (`"default"` in `crates/atlas-core/data/channels.json`, pinned to `#[default]` on `Channel` by a test), through `scripts/release-version.ts github-flags` (unit-tested; the workflow has no `contains('-')` guess of its own):

| Tag | Default `alpha` (pre-GA) | Default `stable` (GA) |
|---|---|---|
| `vX.Y.Z` | normal release, **Latest** | normal release, **Latest** |
| `vX.Y.Z-alpha.N` | normal release, **Latest** (`prerelease: false`, `make_latest: true`) | pre-release, never Latest |
| `vX.Y.Z-beta.N` / `-rc.N` | pre-release, never Latest | pre-release, never Latest |

So pre-GA GitHub's "Latest" badge and `releases/latest` show the newest build of the default channel: what a user who never chose a channel gets. **That redirect is therefore not the Stable channel any more.** Clients never use it as "the stable tag": Stable is the newest tag without a prerelease label among `releases.atom` (older pages with `?after=<tag>` when a run of alphas fills the 10-entry window) and the redirect, which is only one more candidate. The release notes header says so for a default-channel alpha. The manifest's `prerelease` is the SemVer label, not GitHub's flag. At GA the default flips back to Stable (see [versioning](versioning.md#general-availability)) and the table's right column applies with no other edit.

### Where the macOS binaries are compiled

GitHub's free Mac has 3 cores, sometimes makes a release wait for a machine, and once had none (its image was retired on a release day). So CircleCI compiles the macOS binaries on an M4 Pro, and GitHub signs them:

1. A push of a `v*` tag or of a `release-candidate/*` branch starts `macos-binaries` in `.circleci/config.yml`. It runs `scripts/release-mac-build.sh` and keeps one archive: `atlas` and `atlas-desktop` (stripped, **not signed**), their `.dSYM` bundles, the SBOM and the commit.
2. The `mac-binaries` job of `release.yml` waits for it on a Linux runner (`scripts/circleci-mac.ts`, over CircleCI's public API, no token). It takes only the job of a push of this repository, never of a fork or one started by hand, on exactly the commit that is released.
3. `build` compares the commit inside the archive with its own checkout, then signs, notarizes and packs.
4. **When CircleCI delivers nothing** (no machine after 10 minutes, no credits, a failed build, an outage), the run says why in a notice and `build` compiles with the same script on GitHub's Mac. A release never fails because of CircleCI.

CircleCI holds **no secret**: no Apple certificate, no token, and a read-only deploy key. What it can do is compile, so a CircleCI that was itself broken into could hand over other binaries, as a broken GitHub runner could; the signature says who released the app, not where it was compiled. To compile on GitHub only, stop building the project in CircleCI (Project settings): the next release says so and goes on.

A build takes about 8 minutes and 1,660 credits (200 a minute on `m4pro.medium`). The free plan has 30,000 a month for the whole organization, so its other projects spend from the same pool. Rehearse it with a branch named `ci/mac-build…`; no other push starts it. A candidate also runs CI's macOS Rust tests there ([macOS jobs on CircleCI](contributing.md#macos-jobs-on-circleci)).

```bash
bun scripts/circleci-mac.ts <full sha> --out mac --minutes 0 --json    # is there a build of this commit? downloads it
```

`cargo-tauri` and `cargo-cyclonedx` are the binaries their projects publish, pinned by sha256 in `scripts/release-tools.ts`; `cargo-xwin` is compiled in the job at the version `release.yml` names, because its published binary unpacks the Windows SDK far slower. After a new `tauri-cli` version in `scripts/setup.ts`, `bun scripts/release-tools.ts --pins cargo-tauri <version>` prints the lines to paste.

### Windows installer (`Atlas-Setup.exe`)

The Windows build produces two installers on purpose:

| Asset | What it is | Who runs it |
|---|---|---|
| `Atlas-Setup.exe` | `crates/atlas-setup`: a small borderless window (drawn by us, **no WebView2**, which may not exist yet) with the Atlas globe, a progress bar and a status line; it embeds the NSIS installer below, runs it silently and opens Atlas. `--uninstall` is the same window for removal. | People (the download link, a stable name). |
| `Atlas-<version>-x86_64-pc-windows-msvc-setup.exe` | The Tauri NSIS installer (per-user, `%LOCALAPPDATA%\Atlas`). Listed in `manifest.json` as `desktop`. | `atlas app` and `atlas update` (`/S /D=`), scripts. |

The setup is built after the NSIS bundle, with the bundle as its payload: `ATLAS_SETUP_PAYLOAD=<nsis exe> cargo xwin build --release --locked --target x86_64-pc-windows-msvc -p atlas-setup` (without the variable it still compiles, so `cargo build --workspace` works, and reports at run time that it carries no installer). The release builds the NSIS installer from the already built (and, with signing on, signed) binaries with `cargo tauri bundle` and the setup from that (signed) installer, one job each; see [Windows code signing](#windows-code-signing-signpath-foundation). Progress is real: the NSIS installer is silent, so the window watches the install folder grow against the installer's unpacked size; the bar stops short of the end until the exit code is 0 **and** `atlas-desktop.exe` is in place. Errors never close silently: the window shows the reason, **Copy details** and the log (`%TEMP%\atlas-setup.log`).

After a successful install the setup copies itself into the install folder as `Atlas Uninstall.exe` and points the `UninstallString`/`DisplayIcon` of the Settings › Apps entry at it (`QuietUninstallString` stays NSIS's `uninstall.exe /S`). Tauri's installer rewrites that entry on every run, including the silent one of `atlas update`, so `packaging/windows/installer-hooks.nsh` (`NSIS_HOOK_POSTINSTALL`) puts it back when the copy exists. `atlas update` leaves `Atlas Uninstall.exe` in place while it swaps the other files, so the hook finds it. The uninstall window asks **Keep your Atlas data?** and says what deleting removes (`%USERPROFILE%\.atlas`: settings, project list, worktrees Atlas created with any uncommitted changes, the `atlas` command; never project folders). Keeping is the default (`--silent` never removes it unless `--remove-data`); deleting asks a second time, and closing the window or pressing Esc on the question cancels before anything is touched. It then runs `uninstall.exe /S _?=<dir>`, runs `atlas uninstall --yes` only when removing data, and deletes what NSIS leaves. The copy that is running (Settings › Apps starts it from the install folder) cannot delete itself, so a detached `cmd` deletes it and the empty folder a few seconds after the window closes. The plain NSIS installer, when it upgrades over an install made by `Atlas-Setup.exe`, runs the registered uninstaller as `"Atlas Uninstall.exe" --uninstall /UPDATE /P _?=<dir>`: `/UPDATE`, `/P` and `_?=` are accepted and make it a silent uninstall that keeps the data.

Upgrade repair (`crates/atlas-setup/src/repair.rs`): 1.5.0-alpha.21 to alpha.24 left known bad state behind, so after the NSIS step succeeds the setup reads the machine, plans and performs the fixes, one log line each in `%TEMP%\atlas-setup.log`, and shows "Updating your setup…" when there is something to do. A failed repair is logged and never fails the install. (1) An `%USERPROFILE%\.atlas\bin\atlas.exe` older than the bundled one (SemVer precedence, so `alpha.9 < alpha.24`) or unreadable is replaced by the bundled `atlas.exe install --upgrade`, which renames a running copy aside instead of killing the processes holding it; a symlink (`atlas link`) or a newer CLI is left alone. The NSIS hook runs the same `atlas install --upgrade` whenever that CLI exists, so `atlas update` and winget `/S` repair it too, with no second implementation. (2) A terminal host that is not the bundled version goes through the bundled `atlas hostd --reconcile`: no live upgrade exists on Windows, so an empty host is restarted and one with terminals is kept (the app asks, as before). (3) `%APPDATA%\br.com.codeatlas.atlas\.window-state.json` loses `decorated` and every entry whose rectangle is outside all monitors. (4) `~/.atlas/desktop/settings.json` gets `onboarding.done: true` when `projects.json` lists projects. (5) `%TEMP%\atlas-uninstalled-*.exe`, `atlas-setup-*`, `.atlas.*.__relocated__.exe` and `~nsu*.tmp`, and (6) a `~/.atlas/.update.lock` whose pid is dead, are deleted. Nothing else is touched: other settings, projects, worktrees and sessions are never rewritten or deleted (`the_plan_never_touches_user_data`).

Try one locally (Windows, after `cargo tauri build --ci --bundles nsis --config '{"bundle":{"resources":{"../../target/release/atlas.exe":"atlas.exe"}}}'` in `crates/atlas-desktop`): `ATLAS_SETUP_PAYLOAD=$PWD/target/release/bundle/nsis/Atlas_*_x64-setup.exe cargo build --release -p atlas-setup`, then run `target\release\Atlas-Setup.exe`. `ATLAS_SETUP_DUMP=<dir> cargo test -p atlas-setup dump_frames` writes every screen as raw RGBA for design review.

### Windows code signing (SignPath Foundation)

Windows files are signed by [SignPath Foundation](https://signpath.org) (free for open source; policy text in the [README](../README.md#code-signing-policy) and [Installation](installation.md#code-signing-policy)). The signature order is forced by what embeds what: the NSIS installer packs `atlas.exe` and `atlas-desktop.exe`, and `Atlas-Setup.exe` embeds the NSIS installer at build time. So `build-windows` is a chain of jobs, three of them signing requests:

```text
windows-binaries ─▶ sign-binaries ─▶ windows-installer ─▶ sign-installer ─▶ windows-setup ─▶ sign-setup ─▶ build-windows
 atlas.exe,           (SignPath          NSIS from the        (SignPath         Atlas-Setup      (SignPath      archive, renamed copy,
 atlas-desktop.exe     `binaries`)        signed binaries      `installer`)      around it        `setup`)       .sha256 of the final bytes
```

- Each `sign-*` job uploads nothing but a zip to SignPath (`signpath/github-action-submit-signing-request`, pinned by SHA) and waits for the result. A request waits for a manual **approval** in SignPath, so each is its own job: the wait (up to 6 hours) does not count against a build job's 90-minute limit, and a release with signing on needs three approvals.
- `build-windows` keeps its name: it packs the final bytes (`atlas-<version>-x86_64-pc-windows-msvc.tar.gz`, `…-setup.exe`, `Atlas-Setup.exe`) and writes the `.sha256` files **after** the last signature, which is why checksums come from this job and not from the build jobs. `publish` and the artifact name `atlas-x86_64-pc-windows-msvc` are unchanged.
- **The switch:** the sign jobs run only when the repository variable `SIGNPATH_ENABLED` is `true` (Settings › Secrets and variables › Actions › Variables). Unset or anything else: the three jobs are skipped and the same chain ships the unsigned files under the same names, so nothing about a release depends on SignPath until you turn it on. The unsigned path also goes through the split jobs (`cargo tauri build --no-bundle`, then `cargo tauri bundle`), so the first release after this change is the first to exercise the split; read its Windows jobs before trusting it.
- Secrets: `SIGNPATH_API_TOKEN`, `SIGNPATH_ORGANIZATION_ID`, `SIGNPATH_PROJECT_SLUG`, `SIGNPATH_SIGNING_POLICY_SLUG`. The artifact configurations to paste into SignPath, and the one-time setup on signpath.org, are in `packaging/windows/signpath/README.md` (`binaries.xml`, `installer.xml`, `setup.xml`).
- If a signing request is rejected or times out, the Windows jobs after it are skipped and `publish` does not run; fix the cause in SignPath and re-run the failed jobs, or `bun run release:publish vX.Y.Z` for the same tag. Turning `SIGNPATH_ENABLED` off and re-running ships unsigned files.

### macOS signing and notarization

The macOS files carry a Developer ID signature of team CODEATLAS LTDA (Team ID `58UYCA3ZYA`) and are notarized by Apple, **when the six secrets below exist**. Without them (a fork, or before they are configured) the build is ad-hoc signed exactly as before, and the `macOS signing setup` step prints a notice saying so. Why it matters: with the macOS application firewall on, an ad-hoc identity is the binary's hash, so every update asked again "allow incoming connections" for `atlas hostd` (it opens the phone gateway on all interfaces while a phone is paired); a Developer ID identity is stable, so the firewall and TCC (Screen Recording, Input Monitoring, Microphone) remember it across updates, and a downloaded `.dmg` opens without Gatekeeper's "cannot verify" warning.

| File | Signed | Notarized | Entitlements |
|---|---|---|---|
| `atlas` (inside `atlas-<version>-aarch64-apple-darwin.tar.gz`) | by the release job: `codesign --options runtime --timestamp` | yes, submitted as a zip. A bare binary cannot be stapled, so Gatekeeper looks the ticket up online the first time a downloaded copy runs (`atlas install` and `atlas update` never quarantine it) | `crates/atlas-desktop/Entitlements-cli.plist` (empty on purpose) |
| `Atlas.app` (inside `….app.tar.gz` and the dmg) | by Tauri (`cargo tauri build`), hardened runtime, secure timestamp | yes, by Tauri, then stapled | `crates/atlas-desktop/Entitlements.plist` (`bundle.macOS.entitlements`) |
| `Atlas-<version>-aarch64-apple-darwin.dmg` | by Tauri | yes, by the release job, then `xcrun stapler staple` **before** `Package` writes the `.sha256` (stapling changes the bytes) | none (a disk image) |

**How the `build` job does it.**

1. `macOS signing setup` (`id: sign`): decides, imports, or fails. All six secrets present and the run is a release or a build-only run of `main` → on. None present → ad-hoc plus a notice. **Some but not all → the job fails** naming the missing ones, so a half-configured repository cannot silently ship ad-hoc. It decodes the `.p12`, re-encrypts it under a throwaway password (`security import -P` has no stdin form, so only that throwaway ever appears on a command line, never the real one), imports it into a temporary keychain (created, opened with `security unlock-keychain` and kept open for 6 hours, put first in the search list, partition list set for `codesign`), checks that the keychain holds a *valid* code-signing identity named exactly `MACOS_SIGNING_IDENTITY`, and writes the App Store Connect `.p8` to `$RUNNER_TEMP/notary.p8` (mode 600).
2. `Bundle desktop app`: only when on, it exports `APPLE_SIGNING_IDENTITY`, `APPLE_API_KEY` (key id), `APPLE_API_ISSUER` and `APPLE_API_KEY_PATH` (Tauri 2's names; `APPLE_CERTIFICATE` is not used, the keychain above already holds the identity). They are exported only then because Tauri reads an empty `APPLE_SIGNING_IDENTITY` as an identity named `""`. A `codesign` wrapper first on `PATH` adds `--timestamp`: Tauri 2.11 calls `codesign` without it, `codesign` adds none by itself (checked: no `Timestamp=` in `codesign -dvv`), and notarization refuses a signature without a secure timestamp.
3. `Developer ID signature, notarization and checks`: signs the CLI, notarizes its zip and the dmg (`xcrun notarytool submit --wait --output-format json`; anything but `Accepted` prints Apple's log and fails), staples the dmg, then checks the real files: `codesign --verify --deep --strict` on the app and CLI, `xcrun stapler validate` on app and dmg, `spctl -a -vvv -t exec` on the app and `spctl -a -vvv -t open --context context:primary-signature` on the dmg (both must say `source=Notarized Developer ID`), `TeamIdentifier`, `Authority=Developer ID Application` and a `Timestamp=` in `codesign -dvv` of all three, the `runtime` flag on app and CLI, the microphone entitlement in the app, and no `get-task-allow`. `spctl` on a bare CLI is not meaningful (Gatekeeper assesses apps and images), so the CLI is covered by the other checks.
4. `Package` signs ad-hoc only when the Developer ID is off, then packs as before.
5. `Remove the signing keychain and keys` (`if: always()`): deletes the keychain (which also drops it from the search list) and every `.p12`, `.pem` and `.p8`. The runner is a fresh VM anyway; this is for the job's own failures.

**Secrets** (repository secrets, Settings › Secrets and variables › Actions; set by `scripts/macos-signing-secrets.sh`, never by hand): `MACOS_CERTIFICATE_P12_BASE64` (certificate and private key), `MACOS_CERTIFICATE_PASSWORD` (random, made by the script), `MACOS_SIGNING_IDENTITY` (`Developer ID Application: CODEATLAS LTDA (58UYCA3ZYA)`, read from the certificate), `APPLE_API_KEY_ID`, `APPLE_API_ISSUER`, `APPLE_API_KEY_P8` (the App Store Connect API key the mobile release already uses, copied from `~/.config/stores/apple.env`: `ASC_KEY_ID`, `ASC_ISSUER_ID`, the file at `ASC_KEY_PATH`). They are repository-level, not an environment's, so any workflow run on the repository can read them; that is why a build-only run of a branch is refused the certificate and only `main` (protected by the ruleset) and release tags get it. Values reach steps only through `env`, never a command line or a log.

**One-time setup (a maintainer, 5 minutes after the certificate exists).**

1. The private key and CSR already exist in `~/.config/stores/devid/` (`devid.key`, `devid.csr`); the key never leaves that Mac. The Account Holder creates a **Developer ID Application** certificate from `devid.csr` at developer.apple.com › Certificates (an Admin cannot) and sends the downloaded `.cer`.
2. `scripts/macos-signing-secrets.sh ~/Downloads/<file>.cer --dry-run` checks every file and that the certificate belongs to `devid.key`, builds the `.p12`, reads it back, and prints only the six secret names. Without `--dry-run` it sets them with `gh secret set` (value on stdin, `--repo` defaults to `codeatlasdev/atlas`) and prints each name it set. It needs `gh` authenticated with permission to set secrets.
3. `gh workflow run release.yml --ref main -f build_only=true`, then read the `build` job: the checks above run for real, and the artifact `atlas-aarch64-apple-darwin` holds the signed files. That run is the first time notarization is exercised; run it before cutting a release.

**Rotation.** A Developer ID Application certificate lasts five years; files signed before it expires stay valid (they carry a secure timestamp). To replace it (expiry, revocation, a leaked `.p12`): new CSR if the key is suspect (`devid.key` otherwise stays), the Account Holder issues the new certificate, rerun the script with the new `.cer`: it overwrites `MACOS_CERTIFICATE_P12_BASE64`, `MACOS_CERTIFICATE_PASSWORD` and `MACOS_SIGNING_IDENTITY` (the password changes on every run). To rotate the API key, update `apple.env` and rerun the script; the mobile release reads its own environment secrets and is untouched. To go back to ad-hoc, delete all six secrets (deleting some fails the build on purpose).

**Entitlements, one by one.** The hardened runtime (required for notarization) turns every capability off unless it is listed, so each entry was checked against the code, and the files carry the reasoning in a comment. Present: `com.apple.security.device.audio-input` in the app (Settings › Capture › Microphone: `AVCaptureDevice` access and ScreenCaptureKit's `captureMicrophone`; under the hardened runtime without it the system never prompts and the recording is silent). Deliberately absent: `allow-jit` and `allow-unsigned-executable-memory` (WebKit's JIT runs in the WebContent process, which is Apple's; Atlas has no JIT, no wasm and no scripting engine of its own), `disable-library-validation` (no `dlopen`, no bundled dylib: `otool -L` of the CLI lists system libraries only), `allow-dyld-environment-variables` (nothing relies on `DYLD_*` reaching Atlas itself; shells and agents are separate processes, which the hardened runtime does not constrain), Apple Events (none in the codebase), `get-task-allow` (refused by notarization). Screen Recording, Input Monitoring and Accessibility are TCC permissions the user grants, and network listening needs no entitlement outside the App Sandbox, which Atlas does not use. **If a signed build shows a WebKit or Metal crash naming JIT or executable memory, add `allow-jit` to `Entitlements.plist` and say why there.**

**What was proven locally and what only Apple can prove.** On a Mac, with a throwaway self-signed code-signing identity in a throwaway keychain (deleted afterwards), a debug `atlas` signed with `--options runtime` and `Entitlements-cli.plist` ran `atlas --version`, `atlas hostd --dir <tmp>` (daemon up, `--status` answered over its socket, `--stop`) with no leftover process, so the hardened runtime does not break the CLI or hostd; and the keychain import used by the workflow (re-encrypt, `security import`, `set-key-partition-list`) works with this machine's `openssl` (LibreSSL, the runner's too). Not provable without Apple's certificate: that notarization is accepted, `spctl` saying `Notarized Developer ID`, that the dmg and app staple, that the hardened Atlas.app opens its window and WebKit works (the entitlement list above is reasoned from the code, not from a signed run of the app), and that the App Store Connect key may notarize. The first `build_only` run of `main` with the secrets is that proof.

### Prerelease versions in the macOS bundle

Tauri writes the crate version unchanged into `CFBundleShortVersionString` and `CFBundleVersion`, and into the `.dmg` file name (`Atlas_<version>_aarch64.dmg`), so a prerelease version such as `1.4.0-alpha.1` appears there as is. The bundler source (`tauri-bundler`, `macos/app.rs` and `dmg/mod.rs`) does no SemVer parsing for the plist. On a copy of the installed `Atlas.app` with that value, `plutil -lint`, ad-hoc `codesign --verify --deep --strict` and `hdiutil create` all succeed, and the one reader in this repo (`app_version` in `atlas-cli`, through `plutil -extract`) treats it as a string. The release job's `Atlas_*_aarch64.dmg` glob still matches. A full `cargo tauri build` with a prerelease version has **not** been run end to end here: the first alpha is that test. If it misbehaves, set `bundle.macOS.bundleVersion` in `tauri.conf.json` to the core `X.Y.Z` and keep the full version in the asset names and `atlas --version`.

## If something fails

- **Plan or preflight fails** (wrong branch, soak, guard, tag exists, changelog section): nothing has changed yet; fix and rerun.
- **Checks fail**: nothing has changed yet.
- **The Release run succeeded but the release is still a draft** (signing was skipped or failed, e.g. no key, a key not in `release-keys.json`, `ssh-keygen` missing): nothing is public and no client can see it. Run `scripts/release-sign.sh vX.Y.Z --key <your key>`; it is safe to re-run, and a release that already carries a valid signature is only published. `bun run release` does not bump again (the tag exists), so deploy the site afterwards with `bun run site:deploy`.
- **Push succeeded but the Release run failed**: fix the cause (`gh run view <id> --log-failed`), then rerun `bun run release:publish vX.Y.Z`. It dispatches `release.yml` for the existing tag and watches it. Rerunning the same `bun run release <request>` on that commit does the same (the resume check sees the pushed tag without a Release). Failed jobs can also be re-run from the Actions page.
- **Push failed halfway**: `--atomic` means neither the branch nor the tag moved on `origin`. A local commit and tag remain: delete the tag (`git tag -d vX.Y.Z`), reset the release commit, and rerun.
- **First beta failed after the branch was created**: `release/X.Y` exists locally; switch back to `main`, `git branch -D release/X.Y` if nothing was pushed, rerun.
- **Tag exists**: pick another version, or delete the tag only if no Release was created from it.

## Rehearse

```bash
bun run release:dry alpha     # prints the version it would cut and every step; changes nothing
bun run release:test          # the rules themselves
```

### Build only: test main end to end before a release

```bash
gh workflow run release.yml --ref main -f build_only=true     # or any branch: --ref <branch>
gh run watch                                                  # then download the artifacts from the run page
```

`build_only` runs the same jobs on the dispatched commit (not a tag) and stops before `publish`: it builds the macOS, Linux (x86_64, aarch64), Arch and Windows artifacts, runs `verify-linux`, `verify-windows` and `verify-macos` against them, and uploads everything as workflow artifacts (kept 90 days by GitHub's default). It never creates a tag or a release and never reads the repository's publishing secrets: `publish` is skipped by its `if`, the `gate` does not wait for CI (there is no tag to look up), and the SignPath jobs are skipped too, so the Windows files are unsigned. macOS is Developer ID signed and notarized only when the run is of `main` and the secrets exist (a branch never gets the certificate); otherwise it is ad-hoc and the job says so. Files are named after a throwaway version, `0.0.0-alpha.<run number>`; the version inside the binaries is the one in `Cargo.toml`, and `verify-linux` skips its "`atlas --version` is the tag" check. `bun run release` is unchanged: it pushes a tag, and the tag run is the real one. Dispatching without `build_only` needs `-f tag=vX.Y.Z`, as before.

Run it before a release whenever Linux or packaging changed, and read the `verify-linux-*` artifacts: each has `screenshot.png`, the app's stderr and its `app.log`; `verify-windows` and `verify-macos` upload their screenshots and the app's `app.log` the same way.

## AUR (`codeatlas-atlas-bin`)

After `publish` succeeds, the `publish-aur` job pushes the release's rendered `PKGBUILD` (the one `build-arch` attached; its source is the release's own `.deb`, so it only exists once the release does) and a `.SRCINFO` made with `makepkg --printsrcinfo` to `ssh://aur@aur.archlinux.org/codeatlas-atlas-bin.git`, branch `master`. A re-run of an unchanged version pushes nothing. `build-arch` already fails when the PKGBUILD cannot describe itself (`makepkg --printsrcinfo`, with `ripgrep` among the dependencies). Alphas and betas go to the AUR too: pacman versions drop the `-` of a prerelease (`1.5.0alpha.26`, see `packaging/arch/render.sh`), and Alpha is the default channel.

`publish` creates the release as a draft ([Release signing](#release-signing)), so for the minutes until `scripts/release-sign.sh` publishes it the `.deb` the new PKGBUILD points to is not downloadable yet: an AUR helper that builds in that window gets a 404 and retries later. `bun run release` signs right after the run, so the window is the signing step.

The AUR account is the maintainer's, so the job does nothing until this one-time setup is done (without it the job prints a notice and succeeds; it never blocks a release):

1. Register an account on <https://aur.archlinux.org> (the maintainer's: the AUR lists the account as the package's maintainer).
2. Make a key for CI only, `ssh-keygen -t ed25519 -f aur-ci -C atlas-release-ci`, and paste `aur-ci.pub` under **My Account › SSH Public Key** (several keys are allowed, so it can be revoked alone).
3. Add the private key as the repository secret `AUR_SSH_PRIVATE_KEY` (Settings › Secrets and variables › Actions).
4. Nothing else: the first release after that clones the (not yet existing, so empty) `codeatlas-atlas-bin` repository, adds `PKGBUILD` and `.SRCINFO` and pushes, which creates the package under the key's account. If a package of that name already exists and is somebody else's, the push is refused and the job fails; talk to the AUR first.

The workflow pins aur.archlinux.org's Ed25519 host key (`SHA256:RFzBCUItH9LZS0cKB5UE6ceAYhBD5C8GeOBip8Z11+4`, one of the three fingerprints the AUR front page publishes; `scripts/linux-launch.test.ts` checks the pinned line against it) and never uses `ssh-keyscan` or `StrictHostKeyChecking=no`. If the AUR ever rotates its keys, the job fails on the host check; update the line in `release.yml` from <https://aur.archlinux.org/>. AUR rules ask maintainers to review automated updates (a new dependency, a license change): read the commit it pushes after a release that changed the PKGBUILD.

## Verify a release

None of these use the GitHub API, which is rate limited and which Atlas clients do not call either:

```bash
# What GitHub shows as "Latest": the newest build of the default channel (an alpha pre-GA), NOT the Stable channel
curl -sI https://github.com/codeatlasdev/atlas/releases/latest | grep -i '^location:'

# Stable, beta and alpha: the feed clients read, newest first (Stable = the newest tag with no prerelease label;
# older entries: releases.atom?after=<oldest tag shown>)
curl -fsSL https://github.com/codeatlasdev/atlas/releases.atom | grep -o '<title>[^<]*</title>' | head

# The assets and what each channel offers right now, as the clients compute it
curl -fsSIL https://github.com/codeatlasdev/atlas/releases/download/vX.Y.Z/manifest.json | head -1
atlas update channel --json
atlas update --check
```

Check the checksums of a download:

```bash
curl -fsSLO https://github.com/codeatlasdev/atlas/releases/download/vX.Y.Z/SHA256SUMS
shasum -a 256 -c SHA256SUMS --ignore-missing
```

Check the signature (what clients do), the attestation and GitHub's own release attestation:

```bash
curl -fsSLO https://github.com/codeatlasdev/atlas/releases/download/vX.Y.Z/SHA256SUMS.sig
bun scripts/release-keys.ts allowed-signers > allowed_signers          # from a checkout at the tag
ssh-keygen -Y verify -f allowed_signers -I <key name> -n atlas-release -s SHA256SUMS.sig < SHA256SUMS
gh attestation verify atlas-X.Y.Z-aarch64-apple-darwin.tar.gz --repo codeatlasdev/atlas
gh release verify vX.Y.Z --repo codeatlasdev/atlas                       # immutable releases only
gh release verify-asset vX.Y.Z atlas-X.Y.Z-aarch64-apple-darwin.tar.gz --repo codeatlasdev/atlas
```

Users get the new version with `atlas update`, which downloads `atlas-<version>-aarch64-apple-darwin.tar.gz` from the release and then the matching `Atlas-<version>-…app.tar.gz` when Atlas Desktop is installed. Or they click **Update CLI and app** in the app. Check the app asset with `atlas app --install --latest --no-open && atlas app --status`.

## Symbols

Every release publishes the debug info of what it ships, so a crash report from a user can be turned into functions and lines (#318). The `*-symbols.tar.gz` assets, one per platform next to the CLI tarball:

| Platform | Archive holds | Matched by |
|---|---|---|
| Linux (x86_64, aarch64) | `<build-id>.debug` per binary (`atlas`, and `atlas-desktop` on x86_64), made by `scripts/symbols.ts extract` | the GNU build id (`atlas version` prints it as `build:`; every crash report has `build_id`) |
| macOS | the `.dSYM` bundles (`split-debuginfo=packed`) | the Mach-O UUID |
| Windows | the `.pdb` files | the PDB signature (GUID + age) of the exe, which is the `build_id`; `load_bias` in a report is the image base |

A crash report (`crash-*.toml` or `crash-native-*.toml`) names `version`, `channel`, `commit`, `build_id`, `load_bias` and `frames` (raw return addresses). On Linux:

```bash
tar xzf atlas-X.Y.Z-x86_64-unknown-linux-gnu-symbols.tar.gz -C symbols/
bun scripts/symbols.ts resolve crash-native-<ms>-<pid>.toml symbols/   # one line per frame: address function file:line
```

The shipped binaries, the AppImage, `.deb`, `.rpm`, `.dmg` and the NSIS installer carry **no** debug info: the workflow takes it out right after the build (`scripts/symbols.ts split` on Linux, `strip -S` after the `.dSYM` on macOS, a PDB that is already separate on Windows) and checks it (`symbols.ts verify-stripped`) before any package is made. Symbol names stay in the binary, so a plain backtrace still has function names; file and line come from the archive.

`resolve` looks the frame up as `frame - load_bias - 1` in `symbols/<build_id>.debug`, so a report from a build whose archive was not published says so instead of guessing. The reports stay on the user's machine until he attaches one; nothing is uploaded.

### Fingerprint of a crash

Every crash report names the bug with a `fingerprint` of 16 hex characters, so two reports of one bug can be found by searching an issue for it (#320). A panic report has the line in the file, made from its message and location. A native report (`crash-native-*.toml`) is written in signal context, where nothing can be hashed, so its fingerprint is computed when it is read, from the frames:

- **With the symbols of its build**: `atlas crash-fingerprint <crash.toml> --resolved <output of symbols.ts resolve>` keys it by the first resolved function inside Atlas and its file (no line, no directory, no hash in the name), so the same crash on two releases is one fingerprint.
- **Without them** (what the app has on a user's machine, which ships no debug info; also `atlas crash-fingerprint <crash.toml>`): by `build_id` and the offset, the first frame inside the executable after the crash handler's own minus `load_bias`. ASLR does not change it, so the same crash of the same build on two machines is one fingerprint; two releases are two, since an offset means nothing outside its build.

A report with no frame inside the executable has no fingerprint and never matches another. The same 16 characters are in the issue body that "Report issue" files (the `Fingerprint:` line), and "Report issue" in the app searches open issues for them before opening a new one.

## Yanking a bad release

A release that must not be installed is withdrawn in the open and never rewritten. The tag and the assets stay (other clones and the resume logic rely on them); what changes is that every client stops offering it, **without a new release**:

1. One command, a maintainer's emergency push to `main` (the same agent-guard override as `bun run release`, [above](#releasing-atlas-maintainers); it prints the line to run when the push is refused):

   ```bash
   bun run release:yank 1.5.0-alpha.3 --reason "Corrupts the workspace file on first launch."
   bun run release:yank 1.5.0-alpha.3 --undo      # take it back
   ```

   It writes [`data/yanked.json`](../data/yanked.json) and, when the version is GitHub's "Latest", moves that to the replacement. `--replacement X.Y.Z` names what to use instead (default: the newest good one before it); `--dry-run --json` shows the change. The entry it writes:

   ```json
   { "yanked": [ { "version": "1.5.0-alpha.3", "reason": "Corrupts the workspace file on first launch.", "replacement": "1.5.0-alpha.4" } ] }
   ```

   `version` has no leading `v`; `reason` is one line the user reads; `replacement` is optional and must not be yanked itself. `cargo test -p atlas-core yanked` checks the committed file.
2. From then on, `atlas update`, the app's Settings → Updates and the channel cards, hostd's phone check and `atlas app` skip that version: a channel offers the newest published version that is not yanked (Stable falls back to the previous Stable, even when `releases/latest` still names the yanked one). Clients read the file from `raw.githubusercontent.com/codeatlasdev/atlas/main/data/yanked.json` at every update check, so it applies within the check interval (6 h for the cached banner) of the merge. A client that cannot read it (offline, GitHub down, a file that does not parse) logs that and offers every release: the list only removes offers, so not knowing it never blocks an update.
3. A user who **runs** the yanked version is told why (`atlas update`, `atlas update --check --json` as `yanked`, Settings → Updates) and is offered the newest version of their channel that is not yanked, even when that is older than what they run (a confirmed rollback, like `--downgrade`).
4. Mark the section in `CHANGELOG.md` as well: `## [1.4.0-beta.2] — 2026-10-20 [YANKED]` with one line saying why and which version to use instead. Do not delete it.
5. Ship the fix as the next version (`beta.3`, or `patch` for a stable); clients move up to it by SemVer precedence.
6. Only the maintainer may also demote or remove the GitHub release: `gh release edit vX.Y.Z --prerelease` (a release stops being "Latest" once something newer is marked latest; demoting a default-channel alpha hands "Latest" back to the previous build only when you also `gh release edit <tag> --latest`), or `gh release delete vX.Y.Z` for a build that is dangerous to keep downloadable. Never delete or move the **tag**, and a deleted version number is never reused (v1.2.0 was deleted and stays skipped).

The manifest (`manifest.json`) has no kill-switch fields: it holds `version`, `channel`, `prerelease`, `commit`, `date`, `assets`, `changelog` and, for a promotion, `promoted_from`. `scripts/test_generate_manifest.py` pins that set, so a key nothing reads cannot come back. The yank list is not signed yet; it is as trustworthy as `main` (signing waits for #279).

## Provenance and signing: what is true today

| Property | Status |
|---|---|
| Binaries are ad-hoc signed (`codesign --sign -`) | only when the Developer ID secrets are absent (forks, before they are configured); Gatekeeper then warns on a downloaded `.dmg` |
| Developer ID signature and notarization (CLI, `Atlas.app`, dmg) | **decided and implemented**; on once the six secrets exist ([macOS signing and notarization](#macos-signing-and-notarization)). Until a release has run with them, treat releases as ad-hoc |
| Windows Authenticode signature (SignPath Foundation) | **not yet**: the workflow is ready and off; it turns on with the repository variable `SIGNPATH_ENABLED` once the Foundation has accepted the project ([Windows code signing](#windows-code-signing-signpath-foundation)) |
| Checksums | `.sha256` per asset (kept for clients older than the first signed release), `SHA256SUMS` over everything, `manifest.json` |
| Signed `SHA256SUMS` | **built, not enforced yet.** OpenSSH signature (`SHA256SUMS.sig`, namespace `atlas-release`) by a maintainer's offline ed25519 key; the CLI verifies it and takes asset hashes from the signed file. It is enforced from `signed_since` on, which stays unset (and the key list empty) until the first signed release ([Transition](#transition)) |
| SBOM | CycloneDX JSON of the CLI's dependency tree, on every release |
| Reproducible builds | partial: `--locked`, `SOURCE_DATE_EPOCH`; `--remap-path-prefix` is not set because it has not been verified against the Tauri build |
| Built on hosted runners from the tag | yes (`release.yml`, triggered by the `v*` tag push): GitHub's, except that the macOS binaries are compiled on [CircleCI](#where-the-macos-binaries-are-compiled) |
| GitHub artifact attestations | **yes** (`attest` job, `actions/attest` over `SHA256SUMS`): a Sigstore attestation from the `release.yml` run for every asset. It is made after the build jobs, from the files `publish` collected, so it says "this workflow run published these bytes", not more |
| Immutable releases | **off** (repository setting); turn it on at the first signed release ([below](#enable-immutable-releases)) |

**What a hosted build can claim:** the artifacts were built by GitHub Actions (the macOS binaries compiled on CircleCI) from the tagged commit, from locked dependencies, and the manifest records that commit. The attestation is GitHub's signed statement about that run; it is not a claim of any SLSA level above build level 1 for the build itself. Do not describe the builds as higher than that.

## Release signing

The threat: a swapped release (a stolen upload token, a compromised maintainer account or workflow) used to pass every check, because the checksum came from the same release as the file. Now the trust anchor is a **maintainer's offline key**, not GitHub: CI builds a draft, a maintainer signs `SHA256SUMS` on their own machine, and only then is the release public. An attacker who can publish assets but does not hold a key cannot produce a signature clients accept; the worst case is a release that stays a draft. A malicious workflow change still builds a poisoned release a maintainer might sign blindly, so `release-sign.sh` shows the hashes it signs; compare them with the run's attestation (`gh attestation verify`).

| Threat (Y = defeated, N = not, P = partly) | `.sha256` beside the asset (before) | Offline maintainer key + attestation (now) |
|---|---|---|
| A stolen release-asset **upload token** replaces assets after CI | N | Y (cannot sign) |
| A compromised **GitHub account** (maintainer or admin) | N | Y (can publish assets, cannot produce a valid signature; the worst case is withholding, a DoS) |
| A compromised **CI workflow** (merged malicious change, poisoned action, runner) | N | P (CI cannot sign; a maintainer who signs a poisoned build signs it, so compare the hashes with the attestation first) |
| **CDN / mirror** tampering | N | Y |
| Suppressing new releases, or serving an old signed one (rollback) | N | N (the update feed is unsigned; out of scope) |

Custody: two maintainers, two keys, either signs; rotation, expiry and the lost-key procedure below. Sigstore keyless as the *only* trust anchor was rejected (it does not defend a compromised account or workflow, costs 1.7 to 5 MB and 34+ crates in the CLI, and the shell installers cannot verify it); GitHub's attestation is kept as the second, additive layer.

- **Format:** OpenSSH `sshsig` over the whole `SHA256SUMS`, namespace `atlas-release`, key type `ssh-ed25519`, hash `sha512` (the `ssh-keygen -Y sign` default). Plain ed25519 only: FIDO `-sk` keys are rejected by the CLI verifier. A key in `gpg-agent` or on an OpenPGP card is fine when it is a plain ed25519 key.
- **Keys:** one per maintainer (`mvilacad`, `luancoleto`), either one signs. The list is `crates/atlas-core/data/release-keys.json` (`name`, `pubkey`, `valid_after`, `valid_before`, plus `signed_since`). The CLI embeds it; `bun scripts/release-keys.ts allowed-signers` renders it as an OpenSSH `allowed_signers` file for `ssh-keygen -Y verify`, and `release-sign.sh` checks the signature against it before uploading, so a signature clients would reject is never uploaded.
- **Where it is checked:** `atlas update`, `atlas app` and the download `atlas crew install` makes on your own machine (the fallback that downloads here and uploads to the server) all go through `download_verified` (`crates/atlas-cli/src/commands/release.rs`). A tag at or after `signed_since` needs `SHA256SUMS` and `SHA256SUMS.sig` from the key list; the asset must match its line in the signed file. A missing or invalid signature, or an asset the file does not list, is an error and nothing is installed; there is no environment override in the CLI. A tag before `signed_since` keeps the `.sha256` check and a warning. Release builds ignore `ATLAS_RELEASE_POLICY`, the test seam of debug builds. The shell scripts (`install.sh`, `install.ps1` and the script `atlas crew install` runs on the server) still check only the `.sha256` until [step 3 of the transition](#transition).

### Generate a key (once per maintainer)

On your own machine, never in CI and never in a password manager sync folder:

```bash
ssh-keygen -t ed25519 -C "atlas-release mvilacad" -f ~/.ssh/atlas-release   # set a passphrase
cat ~/.ssh/atlas-release.pub
```

Add the key to `release-keys.json` in a pull request, with a `valid_before` 12 to 24 months out (`valid_after` = today), and have the **other maintainer confirm the fingerprint** (`ssh-keygen -lf ~/.ssh/atlas-release.pub`) over a channel other than GitHub. Back the private key up offline (encrypted); it exists nowhere else.

### Sign a release

`bun run release <channel>` ends with it. By hand, for a draft that is waiting:

```bash
scripts/release-sign.sh vX.Y.Z --key ~/.ssh/atlas-release
```

It downloads `SHA256SUMS`, shows it, asks, runs `ssh-keygen -Y sign -n atlas-release`, verifies the result against `release-keys.json`, uploads `SHA256SUMS.sig`, and runs `gh release edit --draft=false --latest=<flag>` (the flag `release-version.ts github-flags` gives: alphas are "Latest" while alpha is the default channel). Re-running it is safe.

### Rotate a key

1. Add the new key in release N (a pull request that changes `release-keys.json`), and sign release N with the **old** key: clients that trust only the old key accept N, and from N on they know the new one.
2. Release N+1 onward may be signed with the new key. Once N is the oldest release you still support, drop the old key in N+k.
3. Every key carries `valid_before` (12 to 24 months). An unrotated key stops being accepted by new clients on that day by itself, which is the real bound on how long a leaked key is dangerous: clients that never update keep trusting a removed key until then.

### Lost or leaked key

- **Lost** (the other maintainer still has theirs): the other maintainer signs a release that adds a replacement key and removes the lost one. Nothing breaks.
- **Leaked or suspected**: remove the key from `release-keys.json` and from the installers' `allowed_signers` immediately, ship a release signed by the other maintainer, and say so in the release notes. Releases already signed with it are not retroactively safe; clients trust it until they update or its `valid_before` passes. Prefer short lifetimes.
- **Both lost**: no release can be signed that existing clients accept. Existing clients will refuse unsigned releases, so recovery is a new install from a source you trust plus a client built with new keys; keep the two keys on two different backups to avoid this.

### Enable immutable releases

Settings › General › Releases › **Enable release immutability** (`gh api repos/codeatlasdev/atlas/immutable-releases` shows `{"enabled": ...}`). Assets can be uploaded while a release is a draft and are frozen at publish, which is the order `release-sign.sh` uses (upload the signature, then publish). A published release can no longer be edited or have assets replaced or its tag moved; GitHub then also attests the release (`gh release verify`). Turn it on when the first signed release is cut; `--clobber` uploads against a published release stop working, by design.

### Transition

Signing ships in steps so that no one is stranded:

1. **Verifier, scripts and workflow, no behaviour change** (this stage): `signed_since` unset, key list empty; the CLI keeps the `.sha256` path; `release.yml` builds drafts and `release-sign.sh` publishes them unsigned with a warning while no key is configured.
   **Now, between 1 and 2 (since 2026-12-24):** one key is in the list and `signed_since` is still unset. Every release from here on is signed, and `release-sign.sh` refuses to publish one without a signature. Installed clients do not demand it yet: with a single key, losing it would leave them unable to accept any release. Step 2 waits for the second key.
2. **The release PR of the first signed release** (the first release after the one that ships this stage): both public keys in `release-keys.json`, `signed_since` = that tag. The release is published as a draft and signed. Old clients (alpha.26 and earlier, the in-app updater running the old CLI) read the per-asset `.sha256` for this one hop and install it; every hop from then on is signature-verified. Keep publishing the per-asset `.sha256` while clients older than that release may exist.
3. **`install.sh`, `install.ps1` and the crew download script** get "signature required" (embedded `allowed_signers`, `ssh-keygen -Y verify`, hash from the signed file, fail closed, `ATLAS_ALLOW_UNSIGNED=1` as the explicit opt-out when `ssh-keygen` is missing) in the **same PR that makes the first signed tag the oldest allowed bootstrap**, i.e. step 2's release PR. Until a signed tag is the newest, they keep the legacy path.
4. Old tags (alpha.26 and earlier) stay unsigned: a signature made today would vouch for whatever bytes are on the release now. Explicit installs of them warn.
5. `bun run release stable` goes through `release-sign.sh` like every other channel, so a promoted release is signed; otherwise a signature-aware CLI would refuse it.

### Release checklist

1. `bun run release <channel>`; watch the run (`gate` → builds → `verify-linux` → `publish` → `attest`).
2. At the signing prompt, read the hashes; check one against the attestation: download an asset and `gh attestation verify <asset> --repo codeatlasdev/atlas`.
3. After it is public: `gh release verify vX.Y.Z --repo codeatlasdev/atlas` (once immutable releases are on), `gh release verify-asset vX.Y.Z <asset> --repo codeatlasdev/atlas`, and `ssh-keygen -Y verify` as in [Verify a release](#verify-a-release).
4. `atlas update --check` and one real `atlas update` from the previous release.

## Contrast audit (before every release)

`bun run check` covers the token level (every text, syntax, indicator, focus-ring and field-border token on every surface and tint of the six bundled themes: `apps/desktop/src/lib/theme/theme.test.ts`, `debug/contrast.test.ts`). The runtime audit needs a debug app build, so it is a release step, not part of the gate:

```bash
bun run desktop:build:app                 # debug .app only (never a DMG)
bun scripts/contrast-audit.ts --json /tmp/contrast.json --md /tmp/contrast.md
```

It starts its own agent instance (never your screen), switches through the six themes and walks ~35 screens (sidebar, panel, logs, editor with find and completion, every Settings tab, palette, What's new incl. an update on offer, confirm/prompt/discover/theme-import dialogs, toasts of every severity, row/project/new-tab menus, tooltip, focus ring, tour, checklist, shortcuts sheet). Per screen it runs the text audit (4.5 body, 3 large/disabled/placeholder/gutter) and the non-text audit (icons, field borders and the focused outline, 3:1). Exit 0 means **0 failures**; fix anything it lists before tagging. Decisions: syntax colours and inlay hints are text (4.5); disabled controls are exempt from AA by WCAG but held to 3 so they stay visible; a text field's 3:1 boundary is the box that wraps the field itself (its own border/fill, or a `label` around it); a container that also holds other controls (the command palette, a dialog) is a surface, and a bare input there is identified by its placeholder and caret; a ring/spinner is judged by its strongest part (the arc, not the faint track); file-type icons repeat the adjacent filename and are marked `data-contrast-decorative` (skipped by the non-text audit, never recoloured: they are brand colours); the GPU terminal's `terminal.minimum_contrast` defaults to 4.5 (the ANSI table is untouched, cells are lifted at draw time).
