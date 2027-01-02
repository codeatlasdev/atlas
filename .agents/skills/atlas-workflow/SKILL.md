---
name: atlas-workflow
description: Committing, pushing, branching, fixing CI, or cutting a release in the atlas repo. Read before any git write or `bun run release`.
---

# Working on Atlas: branches, gate, commits, releases

## Branches

```text
main ── alpha ── alpha ──────────────▶  everything lands here first
   \
    release/X.Y ── beta ── fix(cherry-pick) ── beta ── stable ── patch
```

- `main` and `release/*` are protected by a GitHub ruleset ("main and release branches"): pull request required, 2 approving human reviews (stale ones dismissed, last push approved by someone else), threads resolved, three required checks (`CI` from `ci.yml`, `Signed-off-by` and `Conventional title` from `pr.yml`), branch up to date, no deletion, no force-push. **Only maintainers bypass** (team `atlas-maintainers`: mvilacad, luancoleto), which is how they merge without approvals and how `bun run release` pushes the release commit and tag. Everyone else, including write-access contributors who are not maintainers, goes through a pull request with 2 approvals.
- Tags `v*` are immutable (ruleset "release tags are immutable"), same single bypass. Never move or delete a tag; cut the next version instead.
- Fixes land on `main` first. For a soaking release: `git switch release/X.Y && git cherry-pick -x <sha>`, then a PR to `release/X.Y` by a maintainer. Never commit a fix only to `release/X.Y`.
- The flow for every change: branch `type/short-desc` (fork or branch), draft PR to `main`, CI green, 2 human approvals from people other than the author (external contributors only; maintainers need none), a maintainer merges (squash). The canonical text is [CONTRIBUTING.md](../../../CONTRIBUTING.md#pull-request-flow-and-who-merges); do not restate or soften it here.
- **Merging, when a maintainer is running you and asks for it, is `bun run pr:merge <pr>` and nothing else.** Run it with `--dry-run --json` first and act on `reasons` (each names its fix). Never type `gh pr merge`, `--admin`, `--subject` or a `Closes #N` yourself: the script builds the squash message from the PR's linked issues and refuses a stale, red or mis-titled PR, or one with any check of its head (not only `ci.yml`) pending, failed or missing. Details: [CONTRIBUTING.md](../../../CONTRIBUTING.md#pull-request-flow-and-who-merges).
- Bypass is for maintainers: merging their own PR without approvals, a release, or an emergency hotfix (with a note saying what was bypassed and why). An agent never pushes to `main`, merges a PR or uses the bypass unless a maintainer is running it and asks for exactly that. If you are not sure whom you are working for, open a PR.

## Batch flow (the default for agent work)

More than one agent or issue at once: one pull request and one full gate, not one per change (`main` must be up to date to merge, so N pull requests cost N CI rounds in series).

0. `bun run wt:new <type/short-desc>` makes the locked worktree ready to work in (dependencies, icons, messages, a cloned `target/`); `bun run wt:done <branch>` removes it, only with proof that nothing is lost. `bun run status` says what every worktree and pull request needs next (`--json`; `--mine`): run it after a restart instead of looping over git and gh.
1. Each agent owns a topic branch `type/short-desc` and its files. No pull request, no merge, no merging `main` just to be up to date. Commit and push after every working step; run its own tests while editing and `bun run check:changed` before handing over the branch and head sha.
2. One integrator owns the batch branch and runs `bun run batch <branch…> --dry-run`, then without `--dry-run`: it merges the topic branches, resolves the pt-BR `source_sha:` conflict, regenerates the generated files, and lists each branch it left out with the conflicted files. It resolves those by hand.
3. The integrator alone runs the full `bun run check` on the batch head and opens the one pull request. CI is off while Atlas is in alpha: that local run is the gate and the proof `pr:merge` demands.

## The gate

**CI is off (maintainer decision). Never start it: no `gh workflow run CI`, no `ci/mac-*` push, no waiting for a run.** `bun run check:changed` on the committed tree is the whole proof for a merge and for an alpha. Someone else's runs in the list (other branches, bots) are not yours to wait for. Only when the maintainer asks for a run by name: `gh workflow run CI --ref <branch>` (`-f macos=false` leaves the Macs out; such a run gates nothing).

1. `bun run check` on its own; read the exit code (`> /tmp/check.log 2>&1; echo rc=$?`). Never chain `git push` or a release after it with `;`.
   Every check runs, also after one failed; the summary names each failure with `bun run check --only <id>`. A plain rerun runs everything. While fixing, `--resume` skips what passed on the same bytes in the last 24 h, in any worktree, and says which one proved it (never the checks that read the network); the final gate of a batch never uses `--resume`.
2. Formatting failures: `bun run fmt`, never hand-format.
3. CI runs on PRs and on pushes to `main` and `release/**`. After a push, wait until the run is `completed` and read its `conclusion`. `gh run watch --exit-status` returns 1 on GitHub API 502s while the run is still in progress, so its exit code alone means nothing:
   ```bash
   id=$(gh run list -L 1 --workflow CI --branch main --json databaseId -q '.[0].databaseId')
   gh run view $id --json status,conclusion,jobs -q '.status,.conclusion,(.jobs[]|"\(.name) \(.conclusion)")'
   bun run ci:fails            # or: <run id> | --branch <b> | --pr <n>; --json. Failing tests, errors and the rerun commands, also while it runs
   ```
4. A red CI job is a bug: regression test first (skill `real-tests`), then the fix.
5. On `main`, a push whose tree its pull request already tested shows the non-Rust jobs as skipped and the Rust jobs as build-only (`scripts/ci-tested.ts`); that is expected, and `CI` is still green; the i18n job still runs on every push to `main` (merge skew shows only on the merged tree). Workflow changes: `bun run lint:workflows` (actionlint + zizmor) before pushing.

## Commits

- `git commit -s` (DCO) and **signed** (`commit.gpgsign=true` with an SSH or GPG key registered on GitHub as a signing key; the ruleset requires signed commits on `main` and `release/*`, `CONTRIBUTING.md` "Signed commits"). Conventional, imperative subject: `feat:`, `fix:`, `test:`, `docs:`, `chore:`, scoped when useful (`fix(desktop): …`).
- Land through a pull request squash-merged on GitHub (GitHub signs the squash commit), never a direct push to `main`. Check `git log --show-signature -1` before pushing.
- Identity: `git config user.email` must be the maintainer's real identity and `commit.gpgsign` must be `true`. A test or harness that needs another identity uses `git -c user.name=… -c user.email=…` or `env -u XDG_CONFIG_HOME GIT_CONFIG_GLOBAL=<tmpfile>`, never `git config --global` (with `XDG_CONFIG_HOME` exported, `HOME=/tmp/x git config --global` still writes the real `~/.config/git/config`: this put "First User" on two commits of `main` on 2026-11-15).
- Stage paths, not `git add -A`; check `git diff --cached --stat` for files you did not touch (other agents and the user work in the same tree).
- A change a person notices gets its note in the same commit: `bun run change:new --section fixed --areas desktop --text "**Title.** body"` (a file in `changes/`; format and Crew `--try` in `scripts/changes.ts`). Never edit `CHANGELOG.md`: the release writes it. A branch that already did: `git merge origin/main; bun run change:import`.

## Releases

Only maintainers cut releases. `bun run release alpha` (CI off: needs a local proof of HEAD's tree from `bun run check` or `check:changed`, and says nothing was tested on GitHub; other channels need a dispatched full CI; pushes the tag; watches the GitHub Release run, ~30–40 min; run with no timeout or a long one). Every other command, the flow per channel, recovery (`bun run release:publish vX.Y.Z`) and verification: `docs/release.md`; what the channels mean: `docs/versioning.md`.

Default choice: `alpha` from `main` for new work; `beta` once a feature set should become the next stable; `stable` only after the soak (avoid `--force-soak`). Always `--dry-run` first, and for beta, rc or stable run **`gh workflow run CI --ref main`** first and read every job (`docs/release.md`, Prerequisites).

**The daily release** (`docs/release.md`, "The daily release"; off until the variable `DAILY_RELEASE` is `on`) builds the next alpha into a draft from a release commit off `main`, with no tag. Publishing it is the owner's act: `bun run release:publish` (`--dry-run --json` checks it, any agent may run that). Never publish a draft, run `release:yank` without `--dry-run` or set `DAILY_RELEASE` unless the maintainer asks for that. Plan without writing: `gh workflow run daily-release.yml -f dry_run=true`.

**Atlas Mobile** has its own path: `bun run mobile:release X.Y.Z` on an up-to-date `main` tags `mobile-vX.Y.Z`; testers get it, and the stores only after a maintainer approves the `mobile-store` environment in the run. Never push a `mobile-v*` tag or approve that environment unless the maintainer asks for that release (`docs/mobile.md`, "Releases").

**GitHub "Latest" = the default channel.** While the default channel is Alpha (`crates/atlas-core/data/channels.json`), every alpha is published as a normal release and becomes GitHub's "Latest" (and `/releases/latest`); betas stay pre-releases. Clients built from 1.5.0-alpha.4 on resolve Stable as the newest release without a prerelease label, never from `/releases/latest`; 1.4.0 binaries follow `/releases/latest`, which moves them to Alpha on purpose. At GA, set the default back to `stable` in that one file (tests flag every copy that drifts) and the badge returns to Stable releases.

**Maintainer decision (2026-10-14), standing until he says otherwise: Alpha is the main channel and GitHub's "Latest".** Every release is `bun run release alpha` from `main`; each alpha is published as a normal release and becomes "Latest" (`crates/atlas-core/data/channels.json` `default: alpha` drives it). Do not cut beta/stable, set `make_latest=false`, mark alphas as pre-releases, or flip the default back to Stable unless the maintainer explicitly asks. 1.4.0 binaries follow "Latest" and so move to Alpha on purpose; newer clients that chose Stable still get the real Stable (newest release without a prerelease label).

## Never

- Force-push, rewrite published history, delete branches or tags.
- Merge a pull request (yours or anyone's), push to `main`, or use the ruleset bypass, unless a maintainer is running you and asks for it.
- Release from a red or still-running CI.
- `docker compose down`, port-based kills, or showing an Atlas window on the user's screen (see `AGENTS.md`).
