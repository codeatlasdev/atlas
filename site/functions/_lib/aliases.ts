// Docs addresses people and agents guess, and the page that answers. Pure.
const PAGE: Record<string, string> = {
	install: "installation",
	setup: "agents",
	"agent-setup": "agents",
	config: "configuration",
	"atlas.yaml": "atlas-yaml",
	yaml: "atlas-yaml",
	proxy: "local-urls",
	portless: "local-urls",
	ports: "local-urls",
	localhost: "local-urls",
	https: "local-urls",
	worktrees: "worktree-environments",
	commands: "cli",
	tools: "mcp",
	errors: "troubleshooting",
};

/** `/docs/install/` to `/docs/installation/`, keeping the language and `.md`; null when the address is not one of the guesses. */
export function aliasOf(pathname: string): string | null {
	const m = pathname.match(/^((?:\/pt-br)?\/docs\/)([a-z0-9.-]+?)(\.md|\/)?$/i);
	const page = m && Object.hasOwn(PAGE, m[2].toLowerCase()) ? PAGE[m[2].toLowerCase()] : undefined;
	return page ? `${m![1]}${page}${m![3] === ".md" ? ".md" : "/"}` : null;
}
export const ALIASED_PAGES = [...new Set(Object.values(PAGE))];
