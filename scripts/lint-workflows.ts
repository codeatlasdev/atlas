// lint-workflows.ts: actionlint (syntax, expressions, shellcheck of `run:` blocks) and zizmor (security
// audit; config .github/zizmor.yml) over .github/. Used by `bun run check` and the CI "Workflow lint" job.
// Install: `bun run setup` (brew/cargo locally), taiki-e/install-action in CI.
import { resolve } from "node:path";
import { must, which } from "./lib/proc";

const cwd = resolve(import.meta.dir, "..");
for (const tool of ["actionlint", "zizmor"])
  if (!which(tool)) {
    console.error(`lint-workflows: ${tool} is missing; run bun run setup`);
    process.exit(1);
  }

must(["actionlint"], { cwd });
// --offline: the audits that need the GitHub API (known-vulnerable actions, impostor commits) are covered
// by dependabot and the SHA pins; offline keeps the gate deterministic and free of token/rate limits.
must(["zizmor", "--offline", "--quiet", ".github"], { cwd });
