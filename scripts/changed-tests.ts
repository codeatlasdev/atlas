// The tests of what changed and of its direct callers, for `bun run check:changed` (scripts/checks/map.ts `changed`).
// The whole suites stay in `bun run check`. A caller reached only through a re-export or a trait is not found.
// Usage: bun scripts/changed-tests.ts rust|desktop <changed file…> [--dry-run]
import { existsSync, readFileSync } from "node:fs";
import { basename, join, relative } from "node:path";
import { reach } from "../apps/desktop/gallery/changed.ts";
import { EMBEDS } from "./checks/map.ts";
import { matches } from "./checks/plan.ts";

const SOURCE = /^crates\/([^/]+)\/src\/(.*)\.rs$/;
/** `a/b/mod.rs` and `a/b.rs` are module `a::b`; `lib.rs` and `main.rs` are the root, "". */
const moduleOf = (path: string) => path.replace(/(^|\/)(mod|lib|main)$/, "").replaceAll("/", "::");

/**
 * The nextest run of `files`: the tests of each changed module and of every module that names it (`leaf::`), a whole
 * integration test for a changed one, and the whole crate for anything else of it. `sources` is every `.rs` file of
 * `crates/<name>/src`, by path.
 */
export function nextestArgs(files: string[], sources: Map<string, string>): { packages: string[]; filter: string } {
  const packages = new Set<string>();
  const terms = new Set<string>();
  const add = (crate: string, term?: string) => {
    packages.add(crate);
    terms.add(term ? `(package(=${crate}) & ${term})` : `package(=${crate})`);
  };
  const module = (crate: string, name: string) => add(crate, `test(/^${name}(::|$)/)`);
  for (const file of files) {
    const source = SOURCE.exec(file);
    const test = /^crates\/([^/]+)\/tests\/([^/]+?)(?:\/(.*))?\.rs$/.exec(file);
    if (test) {
      const [, crate, binary, inner] = test;
      const name = inner && moduleOf(inner.replace(/^main$/, ""));
      add(crate!, name ? `binary(=${binary}) & test(/^${name}(::|$)/)` : `binary(=${binary!.replace(/\.rs$/, "")})`);
    } else if (source && moduleOf(source[2]!)) {
      const [, crate, path] = source;
      module(crate!, moduleOf(path!));
      const uses = new RegExp(`\\b${moduleOf(path!).split("::").at(-1)}::`);
      for (const [other, text] of sources) {
        const [, c, p] = SOURCE.exec(other) ?? [];
        // A root that declares or re-exports the module is not a caller: it would select the whole crate.
        if (c && other !== file && moduleOf(p!) && uses.test(text)) module(c, moduleOf(p!));
      }
    } else {
      const crate = EMBEDS.find(([glob]) => matches(glob, file))?.[1] ?? /^crates\/([^/]+)\//.exec(file)?.[1];
      if (crate) add(crate);
    }
  }
  return { packages: [...packages].sort(), filter: [...terms].sort().join(" | ") };
}

/** A change of these reaches tests no import names: the whole desktop suite runs (once, not sorted and reversed). */
const EVERY_TEST = /^apps\/desktop\/(test\/(setup|preflight)\.ts|bunfig\.toml|package\.json|bun\.lock|tsconfig\.json|vite\.config\.ts|svelte\.config\.js)$/;

/** The test files of `tests` (absolute) that import one of `files` (repo-relative), or name a changed data file. */
export function relatedTests(app: string, repo: string, tests: string[], files: string[]): string[] {
  const changed = new Set(files);
  const data = files.filter((f) => !/\.(ts|svelte)$/.test(f)).map((f) => basename(f));
  return tests.filter((t) => {
    if (data.length) {
      const text = readFileSync(t, "utf8");
      if (data.some((name) => text.includes(name))) return true;
    }
    return [...reach(app, t)].some((f) => changed.has(relative(repo, f).replaceAll("\\", "/")));
  });
}

async function sh(cwd: string, ...argv: string[]) {
  console.log(`+ ${argv.join(" ")}`);
  const code = await Bun.spawn(argv, { cwd, stdio: ["inherit", "inherit", "inherit"] }).exited;
  if (code !== 0) process.exit(code);
}

if (import.meta.main) {
  const repo = join(import.meta.dir, "..");
  const [kind, ...rest] = process.argv.slice(2);
  const dry = rest.includes("--dry-run");
  const files = rest.filter((f) => f !== "--dry-run");
  if (kind === "rust") {
    const sources = new Map<string, string>();
    for (const path of new Bun.Glob("crates/*/src/**/*.rs").scanSync({ cwd: repo })) {
      sources.set(path.replaceAll("\\", "/"), readFileSync(join(repo, path), "utf8"));
    }
    const { packages, filter } = nextestArgs(files, sources);
    const argv = ["cargo", "nextest", "run", ...packages.flatMap((p) => ["-p", p]), "--locked", "--no-fail-fast", "--no-tests=pass", "-E", filter];
    if (dry) console.log(argv.join(" "));
    else if (packages.length) await sh(repo, ...argv);
  } else if (kind === "desktop") {
    const app = join(repo, "apps/desktop");
    const all = files.some((f) => EVERY_TEST.test(f));
    const tests = [...new Bun.Glob("{src,test,gallery,scripts}/**/*.test.ts").scanSync({ cwd: app, absolute: true })];
    const related = all ? [] : relatedTests(app, repo, tests, files.filter((f) => existsSync(join(repo, f)))).map((t) => `./${relative(app, t).replaceAll("\\", "/")}`);
    console.log(all ? "every desktop test (a file every test depends on changed)" : `${related.length} of ${tests.length} test file(s) reach the change`);
    if (dry) console.log(related.join("\n"));
    else {
      await sh(app, "bun", "install", "--frozen-lockfile");
      await sh(app, "bun", "run", "icons");
      await sh(app, "bun", "run", "i18n:compile");
      await sh(app, "bunx", "svelte-kit", "sync");
      await sh(app, "bun", "scripts/typecheck.ts");
      await sh(app, "bun", "run", "lint");
      // "src" is every test once: `bun run test` alone would be the suite twice, sorted and reversed.
      if (all) await sh(app, "bun", "run", "test", "src", "test", "gallery", "scripts");
      else if (related.length) await sh(app, "bun", "run", "test", ...related);
    }
  } else {
    console.error("usage: bun scripts/changed-tests.ts rust|desktop <changed file…> [--dry-run]");
    process.exit(2);
  }
}
