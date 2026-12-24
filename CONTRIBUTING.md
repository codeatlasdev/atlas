# Contributing to Atlas

Thanks for wanting to help. This is the short version; the full guide, with the code layout, test conventions and desktop debugging tips, is [docs/contributing.md](docs/contributing.md).

By taking part you agree to the [Code of Conduct](CODE_OF_CONDUCT.md). Atlas is dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option, and so are your contributions (see [License of contributions](#license-of-contributions)).

## Start here

Came from the banner on the Issues tab? Find what you want to do:

| You want to | Where |
|---|---|
| Report a bug | The [bug report form](https://github.com/codeatlasdev/atlas/issues/new?template=bug_report.yml), with what [the next section](#report-a-bug-or-ask-for-a-feature) asks for. |
| Report an install, update or release channel problem | The [release or update problem form](https://github.com/codeatlasdev/atlas/issues/new?template=release_problem.yml). |
| Propose a feature | The [feature request form](https://github.com/codeatlasdev/atlas/issues/new?template=feature_request.yml). Open it before writing code for anything bigger than a small fix. |
| Fix or flag the docs | The [documentation problem form](https://github.com/codeatlasdev/atlas/issues/new?template=docs_issue.yml), or a pull request straight away. |
| Report a vulnerability | Privately, as [SECURITY.md](SECURITY.md) explains. Never in a public issue. |
| Make your first contribution | Pick a [good first issue](https://github.com/codeatlasdev/atlas/contribute): small, with no hidden context, and it says where to look and what done means. Then follow [Send a change](#send-a-change). |

## Report a bug or ask for a feature

Open an [issue](https://github.com/codeatlasdev/atlas/issues/new/choose). For a bug include `atlas version`, the [release channel](docs/versioning.md) you are on, your OS, what you ran, what you expected, and the relevant lines of `.logs/<service>.log` (redact secrets). A minimal `atlas.yaml` that reproduces it is the fastest way to get it fixed. Check that it still happens on the newest build of your channel first. There is a separate form for update, installer and channel problems. How issues are labeled and triaged, and what to expect, is in [docs/labels.md](docs/labels.md).

**Security problems do not go in public issues.** Follow [SECURITY.md](SECURITY.md).

## Send a change

For anything bigger than a small fix, open an issue first so we can agree on the approach.

```bash
git clone https://github.com/codeatlasdev/atlas.git
cd atlas
scripts/setup.sh          # idempotent preflight: tools, frontend deps and the cargo/lint tools (docs/contributing.md#set-up)
bun run check             # the only gate (what it runs: docs/contributing.md#the-gate)
```

1. Branch from `main` (see [the flow](#pull-request-flow-and-who-merges)).
2. Change the code, add or update tests, and update the docs and add a changelog note (`bun run change:new`) in the same pull request. **Tests come first**: for a bug fix, write the regression test, watch it fail for the right reason, then fix it (see [AGENTS.md](AGENTS.md)). A change to `atlas.yaml`, the CLI, the MCP tools or the settings files needs a **Changed** or **Removed** changelog entry that says what to do instead, and follows the [deprecation policy](docs/deprecation.md).
3. Run `bun run check` on its own and read its exit code.
4. Open a pull request (a draft until it is ready) and fill in the template.

Rules of thumb:

- Prefer behavior tests (boundaries, failures, state transitions) over getters.
- Fix warnings; do not add global `allow`s. Workspace lints apply to every crate.
- Keep duplication at or below 1.5% (`bun run dup`).
- Commit subjects are short and imperative with a conventional prefix (`feat:`, `fix:`, `perf:`, `refactor:`, `docs:`, `test:`, `build:`, `ci:`, `chore:`, `revert:`, `style:`), scoped when useful (`fix(desktop): ...`), `!` for a breaking change (`feat!: ...`). The pull request **title** must have this form: it becomes the commit subject on squash, and the `Conventional title` check (`scripts/check-pr-title.sh`) fails otherwise.
- Do not add a dependency without saying why; `cargo deny check` must pass.
- Respect the runtime safety rules in [AGENTS.md](AGENTS.md) (exact-PID orphan cleanup, never `docker compose down`, and so on). They come from real incidents.

### Pull request flow and who merges

This is the one flow. [GOVERNANCE.md](GOVERNANCE.md), [AGENTS.md](AGENTS.md), `docs/contributing.md`, the pull request template and the `atlas-workflow` skill link here instead of restating it.

1. **Branch.** Fork (outside contributors) or branch (people with write access) from `main`, named `type/short-desc`, where `type` is a conventional prefix: `feat/`, `fix/`, `docs/`, `chore/`, `test/`, `refactor/` (for example `fix/empty-ready-log`).
2. **Open a pull request to `main`**, as a **draft** until it is ready for review. Every commit carries a [DCO](#developer-certificate-of-origin-dco) sign-off. Fill in the template.
3. **CI is green.** Three checks are required: `CI` (the aggregate of every job in `ci.yml`), `Signed-off-by` and `Conventional title` (`pr.yml`). The branch must be up to date with `main`.
4. **Approvals depend on who wrote it.**
   - **External contributors** (anyone who is not a maintainer, including people with write access such as Richards0nd): **two approvals** from humans other than the author. New pushes dismiss earlier approvals, and the most recent push has to be approved by someone other than whoever pushed it. Every review thread is resolved before merging.
   - **Maintainers** (the GitHub team `atlas-maintainers`: [@mvilacad](https://github.com/mvilacad), the owner, and [@luancoleto](https://github.com/luancoleto)) may merge their own pull requests **without approvals**, through the ruleset bypass, once CI is green. Reviews are welcome and encouraged for anything non-trivial, but not required.
5. **Who merges.** An external contributor does not merge their own pull request: a maintainer merges it, **squash by default** (the pull request title becomes the commit subject, so it follows the conventional-commit form). Maintainers merge their own and other people's pull requests.
6. **Releases are cut only by maintainers** (`atlas-maintainers`), from `main`, with `bun run release alpha` (see [docs/release.md](docs/release.md)). Nobody else tags or publishes.

These rules are enforced by a GitHub ruleset on `main` and `release/*` (pull request required, 2 approving reviews, stale reviews dismissed, last push approved by someone else, threads resolved, the required checks above, branch up to date, no deletion, no force-push), and `v*` tags are immutable. **Only the `atlas-maintainers` team bypasses it** (the ruleset bypass list is that team). That bypass is how maintainers merge without approvals and how `bun run release` pushes the version commit and the tag directly. Required checks still apply to the normal merge path; a maintainer who bypasses them for an **emergency hotfix** (a broken `main`, a security fix that cannot wait) leaves a note on the commit or the linked issue saying what was bypassed and why.

**Agents** never push to `main`, merge a pull request or use the bypass on their own initiative. An agent run by a maintainer may merge, or use the bypass, when that maintainer says so for that change. An agent working for an external contributor opens a branch and a pull request like that contributor would, and stops there; it is not one of the two approvals. Why the approval rule exists is in [GOVERNANCE.md](GOVERNANCE.md#why-external-contributors-do-not-merge-their-own-pull-requests).

**Merging is `bun run pr:merge <pr>`, never a hand-typed `gh pr merge`.** It refuses unless the branch is not behind `main`, the pull request head is the tip of its branch, the `ci.yml` run of exactly that head concluded `success` (not the status rollup, which can still show the previous push), every other check run and commit status of that head is finished and green (a cancelled run that a later run of the same check replaced does not count; `skipped` and `neutral` pass; a required check of the base branch ruleset that never ran is a refusal, so a `Pull request` run still in progress blocks it), and the title is a conventional commit subject. It writes the squash message itself: subject `<title> (#N)`, one `Closes #M` line per issue the pull request links (GitHub's `closingIssuesReferences`, so link the issue in the pull request's Development sidebar or with `Closes #M` in its description before merging), and your `Signed-off-by` from `git config` (a placeholder identity is refused). It merges with the ruleset bypass only when `gh` is signed in as an active member of `atlas-maintainers`, and passes `--match-head-commit` so a push between the check and the merge cannot slip in. `--dry-run` decides and prints the message without merging, and `--json` prints `{pr, decision, reasons[], subject, body, mergedSha?}` (exit 0 merged or would merge, 1 refused). After every push to `main`, the `Closing keywords` workflow (`closes.yml`) fails when a squash commit closes an issue its pull request does not link, and says so on the pull request. Why: a typed `Closes #503` in the squash of #509, which links #501 and #504, closed the wrong issue.

**With a merge queue on the base branch** (`.github/merge-queue.json`; `pr:merge` reads the branch's rules, so nothing changes until a maintainer applies it), the same command queues instead of merging. Every refusal above holds except "behind the base", which becomes "conflicts with the base". It writes the squash body into the pull request (your description stays in a comment), because the queue builds the commit from the title and body, and queues exactly the head it judged. GitHub runs the full CI, macOS included, on the queued commit and merges it when green; a red entry is removed alone and is queued again after a fix.

CI runs on every pull request on macOS, Linux and Windows and on pushes to `main` and `release/**`. What Stable, Beta and Alpha mean is in [docs/versioning.md](docs/versioning.md).

### Release branches

Pull requests always target `main`. When a release is being soaked it lives on a short-lived `release/X.Y` branch (see [docs/versioning.md](docs/versioning.md#how-a-release-moves-between-channels)). Fixes land on `main` first and are then cherry-picked onto the release branch with `git cherry-pick -x <sha>`, which records the original commit in the message. Only a maintainer opens a pull request against `release/X.Y`, it goes through the same flow, and it links the commit that already landed on `main`.

### Commands

Every command, the gate and the CI design: [docs/contributing.md](docs/contributing.md).

### Platforms and toolchain

- Atlas Desktop and the CLI build and are tested on macOS (Apple silicon), Linux (x64) and Windows (x64); CI runs the whole workspace on all three. The native GPU terminal, agent instances, Atlas Lab and the mirror are macOS only (Linux and Windows terminals use xterm.js). Per-OS setup: [docs/contributing.md](docs/contributing.md#set-up).
- **MSRV policy:** the Rust version is pinned in `rust-toolchain.toml` and `rust-version` in `Cargo.toml` is the same version (currently 1.100). We only support building with that toolchain or newer stable; bumping it is a normal change, called out in the changelog.

## Developer Certificate of Origin (DCO)

Every commit must carry a `Signed-off-by` trailer. It is your statement, under the [Developer Certificate of Origin 1.1](https://developercertificate.org/), that you wrote the change or have the right to submit it under this project's license. There is no CLA and you keep your copyright.

```bash
git commit -s -m "fix: handle empty ready_log"     # adds: Signed-off-by: Your Name <you@example.com>
git rebase --signoff main                          # sign every commit of a branch you already made
git commit --amend -s --no-edit                    # sign the last one
```

The name and email must match your git identity (a real name, not a handle you want to hide). The `DCO` check on pull requests fails when a commit lacks the trailer, and when its author or committer is a placeholder: an email on a domain reserved for examples (`example.com`, `.test`, `.invalid`), a machine's own host name (`you@MacBook.local`, `localhost`, what git guesses when `user.email` is unset), or a template name ("Your Name", "First User"). Nobody can credit or reach such a commit. This applies to commits made by an agent in your checkout too: set `git config user.name` and `user.email` where it runs.

## Signed commits

Every commit that reaches `main` or a `release/*` branch must be **cryptographically signed** (the ruleset "main and release branches" requires it). This is separate from the DCO trailer above: `-s` says *you may contribute this*, a signature proves *the commit came from you*. Pull requests are squash-merged on GitHub, and GitHub signs that commit itself; your own commits should be signed too, so the history you push is verifiable end to end.

Sign with an SSH key (the simplest; any ed25519 key works, a dedicated one is cleaner):

```bash
ssh-keygen -t ed25519 -C "you@example.com (git signing)" -f ~/.ssh/id_ed25519_signing
git config --global gpg.format ssh
git config --global user.signingkey ~/.ssh/id_ed25519_signing.pub
git config --global commit.gpgsign true && git config --global tag.gpgsign true
```

Then add the **public** key on GitHub as a *signing* key (Settings › SSH and GPG keys › New SSH key › Key type: Signing key), or `gh auth refresh -s admin:ssh_signing_key && gh ssh-key add ~/.ssh/id_ed25519_signing.pub --type signing`. The email on your commits must be a verified email of your GitHub account.

Check locally: put `you@example.com <the public key line>` in `~/.ssh/allowed_signers`, set `git config --global gpg.ssh.allowedSignersFile ~/.ssh/allowed_signers`, and `git log --show-signature -1` prints `Good "git" signature`. On GitHub the commit shows **Verified**. GPG keys work the same way (`gpg.format openpgp`).

A branch you already made: `git rebase --exec 'git commit --amend --no-edit -S -s' main` signs (and signs off) every commit, then push with `--force-with-lease` to **your own branch** only.

## License of contributions

Unless you say otherwise, any contribution you submit is dual-licensed as MIT or Apache-2.0, at the user's option, without additional terms (the same as the project).

## AI-assisted contributions

AI tools are fine to use; the rules protect reviewers' time and the codebase.

- **A human is accountable.** You must understand every line you submit, be able to explain it in review, and have run it. "The model wrote it" is not an answer to a review comment.
- **No autonomous PRs.** Pull requests opened by an agent without a person driving, reading and standing behind the change are closed. Disclose substantial AI assistance in the pull request description (tool and what it did); you do not need to mark autocomplete.
- **Do not paste unverified output**: invented APIs, fabricated test results, or issue/PR text generated at volume. Low-effort, unreviewed AI submissions are closed without detailed review and repeat ones lead to a block.
- **Licensing and secrets.** Do not submit code you cannot license under the terms above (for example, output that reproduces copyleft code verbatim) and never put secrets or private data into a prompt or into the diff. The DCO sign-off still applies and is yours, never the tool's.
- **Open an issue first** for anything non-trivial, as for any contribution.

[AGENTS.md](AGENTS.md) holds the notes coding agents need for this repo: the gate, how to deploy a local build, how to debug the desktop app without the mouse, and the pitfalls. Agents working in your checkout should follow it, and they follow [the same flow](#pull-request-flow-and-who-merges) as you: a branch and a pull request, and no merge unless a maintainer is running the agent and says so.
