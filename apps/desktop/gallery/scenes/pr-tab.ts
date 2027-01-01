import view from "#lib/__fixtures__/gh/pr-view-open.json";
import checks from "#lib/__fixtures__/gh/pr-checks.json";
import status from "#lib/__fixtures__/git-status.json";
import { scene } from "../scene.ts";
import { backend, loadProjects } from "./common.ts";

const out = (stdout: string) => ({ code: 0, stdout, stderr: "", timed_out: false });

/** What git and gh say, by argv, as the Pull request tab asks. */
function exec(argv: string[]) {
	const line = argv.join(" ");
	if (line === "git remote -v") return out("origin\tgit@github.com:acme/web.git (fetch)\n");
	if (line.startsWith("git symbolic-ref")) return out("origin/main\n");
	if (line.startsWith("gh pr view")) return view.result;
	if (line.startsWith("gh pr checks")) return checks.result;
	return out("abc123\n");
}

/** hostd sends the output as base64. */
const encoded = (r: { code: number; stdout: string; stderr: string }) => ({
	...r,
	stdout: btoa(String.fromCharCode(...new TextEncoder().encode(r.stdout))),
	stderr: "",
});

/** The Pull request tab of a worktree whose branch has an open one. */
export default scene({
	component: () => import("#lib/components/PrTab.svelte"),
	props: { worktreeId: "shop" },
	backend: {
		...backend,
		git_status: { ...status, branch: "feat/cart", upstream: "origin/feat/cart" },
		host_call: ({ cmd, args }: { cmd: string; args: { argv?: string[] } }) =>
			cmd === "exec" ? encoded(exec(args.argv!)) : cmd === "info" ? { parts_off: [] } : {},
	},
	setup: loadProjects,
});
