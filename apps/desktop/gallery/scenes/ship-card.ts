import { scene } from "../scene.ts";
import { backend, hostd, loadProjects } from "./common.ts";

/** What git and gh answer on this computer, encoded as hostd sends it. */
const said = (argv: string[]) => {
	if (argv[0] === "gh")
		return argv[2] === "view"
			? { code: 1, out: "" }
			: { code: 0, out: "https://github.com/acme/shop/pull/7\n" };
	const out: Record<string, string> = {
		branch: "main\n",
		remote: "origin\tgit@github.com:acme/shop.git (fetch)\n",
		"symbolic-ref": "origin/main\n",
		status: " M src/m.ts\0?? new.txt\0",
	};
	return { code: 0, out: out[argv[1]!] ?? "" };
};

/** Under the changes of a worktree on main: what one press does, the branch it makes first. */
export default scene({
	component: () => import("#lib/components/ShipCard.svelte"),
	props: { worktreeId: "shop", changed: "main", onran: () => {} },
	backend: {
		...backend,
		commit_msg_provider: { state: "none" },
		host_call: ({ cmd, args }: { cmd: string; args: { argv: string[] } }) => {
			if (cmd !== "exec") return hostd({})({ cmd });
			const r = said(args.argv);
			return { code: r.code, stdout: btoa(r.out), stderr: "" };
		},
	},
	setup: loadProjects,
});
