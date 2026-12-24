/**
 * `svelte-check` for `bun run check`. On a developer's machine it reuses its last results (`--incremental`, cached in
 * this worktree's ignored `.svelte-kit/.svelte-check`); a GitHub Actions runner checks every file from nothing.
 */
const incremental = process.env.GITHUB_ACTIONS === "true" ? [] : ["--incremental"];
const p = Bun.spawn(["bunx", "svelte-check", "--tsconfig", "./tsconfig.json", ...incremental], {
	stdio: ["inherit", "inherit", "inherit"],
});
process.exit(await p.exited);
