# `bun test` in Bun 1.5

## Which mode

What one test file leaves for the next ([parallel and isolated runs](https://bun.com/docs/test/parallel)):

| Mode | `globalThis`, prototypes | module state | a built-in's exports (`fs.x = …`) | cost |
|---|---|---|---|---|
| `bun test` | leaks | leaks | leaks | one global, the cheapest |
| `--isolate` | fresh | fresh | fresh | every file evaluates its imports again |
| `--isolate=modules` | undone | fresh | **leaks** | keeps compiled code |
| `--parallel` | fresh | fresh | fresh | isolates, plus one process per worker |
| `--parallel --no-isolate` | leaks within a worker | leaks within a worker | leaks within a worker | the fastest wall time |

Isolation is not free: on a suite where many files import the same large graph, one shared global can beat every worker. Time both.

## Passes alone, fails in the suite

Run the suite with `--isolate`. If it passes, the leak is proved: fix the leak or adopt the mode, and say which you did.

## Await async assertions

`await expect(p).rejects…`, `.resolves…` and `await expect(async () => …).toThrow()`: since 1.5 they return a promise. Without `await` the lines after them run first ([release](https://bun.com/blog/bun-v1.5)). Check it with a type-aware lint (`@typescript-eslint/no-floating-promises`), not a text search: a promise inside `Promise.all` or returned to the caller is awaited.

## Shared resources

- Each worker gets `BUN_TEST_WORKER_ID` (1-based) under `--parallel`: one database or temporary folder per worker.
- Servers listen on port 0.

## Size

`--parallel` alone starts one worker per core: cap it (`--parallel=4`). Where `atlas` runs, put a whole suite behind the machine's queue: `atlas work run --heavy -- <command>`.

`--shard=i/n --timings=<file>` balances CI machines by time; `--update-timings` writes the file.

## `--changed`

It follows JavaScript and TypeScript imports. It does not read the imports inside a `.svelte` file, so a change to a module only a component imports selects no test: do not use it as the only run of a component project.
