# Upgrading to 1.5

From the [release notes](https://bun.com/blog/bun-v1.5). Search the project for each before raising the pin, then run the tests.

| Changed | What to do |
|---|---|
| `Bun.serve` defaults to production | `--hot` or `--watch` in the dev script |
| `bun build` defaults to production, whatever `NODE_ENV` says | `--development` for a development build |
| `.rejects`, `.resolves`, async `toThrow` return a promise | `await` them ([test.md](test.md)) |
| `vi.mock` and `jest.mock` are hoisted | a factory that reads a variable defines it with `vi.hoisted`; `mock.module` is not hoisted |
| `"vitest"` imports behave like Vitest | the first test argument is the context, not `done` |
| a top-level `await` nothing can settle exits 13 | keep a process alive with a timer or a server |
| in Bun Shell `A=1 cmd` sets `A` for that command only | `export A=1` when later commands need it |
| `\` is part of a file name on macOS and Linux | `/` in import paths |
| `bun check`, `lint`, `fmt`, `compile` are commands | a script of that name still wins |

Then move every pin together: `packageManager`, `engines`, `.bun-version`, `@types/bun`, CI.
