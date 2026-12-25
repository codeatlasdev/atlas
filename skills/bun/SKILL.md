---
name: bun
description: Use only in a project that runs on Bun (bun.lock, bunfig.toml, a packageManager or engines entry naming bun) when touching bunfig.toml, package.json scripts, dependencies or the lockfile, bun test, or the Bun steps of a CI job. Covers Bun 1.5 and upgrading to it.
metadata:
  version: "1.0.0"
---

# Bun

Checked against Bun 1.5.0 on 2026-12-25. Run `bun --version` and read the project's `.bun-version` or `packageManager` first: on another version, confirm a claim before acting on it.

Numbers below come from one loaded Mac on 2026-12-23, Bun 1.5.0, single runs, five repositories. They show which way to look, not what you will get: measure the project in front of you.

## Rules

- Put project settings in the project's `bunfig.toml`. Never edit the user's `~/.bunfig.toml`: it is theirs, and `[run]` there does nothing for `bun run` ([bunfig](https://bun.com/docs/runtime/bunfig)).
- Give `--bun` to one script at a time, never to the whole repository while one tool needs Node ([runtime.md](runtime.md)).
- "Keep the current tool" is a valid result for `bun check`, `bun lint` and `bun fmt`.
- A workaround with a comment may be obsolete: check that its reason still holds before copying it.
- One version of Bun: `packageManager`, `engines`, `.bun-version`, `@types/bun` and CI say the same.
- Dev servers still start the way the project starts them. In an Atlas project that is skill `atlas`.

## Read before you touch

| Task | File |
|---|---|
| run a tool on Bun or Node, `bun run`, child processes, `Bun.serve` | [runtime.md](runtime.md) |
| add, update or audit dependencies, the lockfile, CI installs | [install.md](install.md) |
| write or fix tests, a test that only fails in the suite, test speed | [test.md](test.md) |
| move a project to 1.5 | [upgrade-1.5.md](upgrade-1.5.md) |

## Built-in `check`, `lint`, `fmt`

A `package.json` script of the same name wins: `bun check` then runs the project's `check` script, with your flags, and not the type checker. Say `bun check --no-script`, `bun lint --no-script`, `bun fmt --no-script` in anything another project runs ([check](https://bun.com/docs/runtime/check)).

Before replacing a tool:

1. `bun lint --doctor` shows which rules of the current config run natively ([lint](https://bun.com/docs/lint)).
2. Run the old and the new tool on the same tree and compare what each reports, not only how long it takes. On four trees `bun lint` went from the same result in half the time to 56 problems against 18, and slower.
3. For the formatter, diff the output: identical on one tree, 1 to 10 files different on three, an error on the largest ([format](https://bun.com/docs/format)).
4. `bun check` only type checks, without the framework's own diagnostics: a `.svelte` or `.vue` project needs a content mapper and `--runExternalCode`, and still loses the compiler's warnings.
