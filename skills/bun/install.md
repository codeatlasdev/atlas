# Install

## Isolated linker

Packages can then import only what they declare ([isolated installs](https://bun.com/docs/pm/isolated-installs)). New workspaces get it by default; an older lockfile keeps hoisting until you set it:

```toml
# bunfig.toml
[install]
linker = "isolated"
```

A package that forgot to declare a dependency is fixed with `packageExtensions` in `package.json` ([package extensions](https://bun.com/docs/pm/package-extensions)), before turning the linker or a feature off.

## Release age

Refuse versions published minutes ago ([minimum release age](https://bun.com/docs/pm/cli/install#minimum-release-age)):

```toml
[install]
minimumReleaseAge = "3d"
minimumReleaseAgeExcludes = ["@types/bun"]
```

`bunx` does not apply the project's setting: on 1.5.0 `bunx` ran a version that `bun add` refused in the same folder. Give it the flag, `bunx --minimum-release-age 3d <package>`, or pin a version whose date you checked with `bun pm view <package> time`.

## Global store

`globalStore = true` links every checkout to one copy, so a new worktree installs almost instantly ([global virtual store](https://bun.com/docs/pm/global-store)). The risk: a package there cannot reach the project's hoisted fallback, so an undeclared import that works today fails; and a tool that compares real paths sees paths outside the project. Anything that empties Bun's cache then breaks every checkout at once.

## Audit

`bun audit` exits 1 on an advisory ([bun audit](https://bun.com/docs/pm/cli/audit)). Run it in CI. `--ignore` is a command line flag only, so put accepted advisories in a script, each with a date after which someone looks again:

```jsonc
// accepted until 2027-03-01: <why it cannot reach us>
"scripts": { "audit": "bun audit --audit-level=high --ignore GHSA-xxxx-xxxx-xxxx" }
```

## CI

`bun install --frozen-lockfile`. Since 1.4 an unknown flag is an error, so a flag copied from another package manager fails the job instead of being ignored.
