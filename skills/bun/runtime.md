# Runtime

## Bun or Node, per tool

`bun run` starts a package's binary with the interpreter its shebang names: usually Node. `--bun` (or `[run] bun = true` in the project's `bunfig.toml`, or `bun --bun run`) makes it Bun ([bunfig](https://bun.com/docs/runtime/bunfig)). `[run]` in `~/.bunfig.toml` is not read by `bun run`: only package manager commands read the global file.

| Tool | Run on | Why |
|---|---|---|
| `vite dev`, `astro dev` | Bun works | less memory: 603 to 529 MB on a SvelteKit app, 254 to 216 MB on a small Astro site |
| `wrangler dev` | Node | answered 503 on Bun ([oven-sh/bun#39247](https://github.com/oven-sh/bun/issues/39247)) |
| `svelte-package --watch` | Node | 1,462 MB on Bun against 739 MB on Node |
| anything else | find out | run it both ways; compare the output, one real request or build, and the memory |

```jsonc
// package.json: the flag sits on the script that was tried
"scripts": { "dev": "bun --bun vite", "worker": "wrangler dev" }
```

## Child processes

A killed parent does not take its children with it: 2 of 2 survived. With this in the project's `bunfig.toml`, none did ([bunfig, `run.noOrphans`](https://bun.com/docs/runtime/bunfig)):

```toml
[run]
noOrphans = true
```

A child ended by a signal has no exit status: `Bun.spawnSync` gives `exitCode: null`, so `code > 1` is false and reads as success. Test for the codes that mean success.

## `Bun.serve`

Since 1.5 it runs in production mode unless started with `--hot` or `--watch`: no error page, and `NODE_ENV=development` does not turn it back on ([release](https://bun.com/blog/bun-v1.5)). Put `--hot` in the dev script.
