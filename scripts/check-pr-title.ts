// check-pr-title.ts: a pull request title must be a Conventional Commits subject
// (https://www.conventionalcommits.org/en/v1.0.0/): PRs are squash-merged and the title becomes the
// commit subject on main. GitHub's own `Revert "<title>"` is accepted.
// Usage: bun scripts/check-pr-title.ts "<title>"
const TYPES = "feat|fix|perf|refactor|docs|test|build|ci|chore|revert|style";
const CONVENTIONAL = new RegExp(`^(${TYPES})(\\([a-z0-9][a-z0-9._/-]*\\))?!?: [^\\s].*$`);
export const conventional = (title: string): boolean => CONVENTIONAL.test(title) || /^Revert ".+"$/.test(title);

if (import.meta.main) {
  const title = process.argv[2];
  if (title === undefined) {
    console.error("usage: bun scripts/check-pr-title.ts <title>");
    process.exit(1);
  }
  if (conventional(title)) console.log("PR title: ok");
  else {
    console.error(`::error::PR title is not a conventional commit subject: ${title}
Use "<type>(<optional scope>): <imperative summary>", type one of: ${TYPES.replaceAll("|", ", ")}.
Examples: "fix(desktop): keep the sidebar width", "feat!: drop the v1 config". See CONTRIBUTING.md.`);
    process.exit(1);
  }
}
