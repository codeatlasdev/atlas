import { computerBackend, loadComputers } from "../computers.ts";
import { scene } from "../scene.ts";

const repo = (name: string, description: string | null, priv = false) => ({
	name,
	private: priv,
	description,
	url: `https://github.com/${name}.git`,
});

const answers: Record<string, unknown> = {
	info: { caps: ["clone"] },
	clone_repos: {
		state: "ok",
		repos: [
			repo("acme/shop", "The store front", true),
			repo("acme/api", "Orders, payments and the webhooks that feed the warehouse"),
			repo("acme/design-tokens", null),
			...["mobile", "docs", "infra", "billing", "emails"].map((n) => repo(`acme/${n}`, null)),
		],
	},
	clone_plan: {
		url: "https://github.com/acme/shop.git",
		name: "shop",
		parent: "/Users/ana/Projects",
		dest: "/Users/ana/Projects/shop",
		taken: false,
		existing: [],
	},
};

/** "Add project" > "Clone a repository", with the person's GitHub repositories. */
export default scene({
	component: () => import("#lib/computers/AddProject.svelte"),
	backend: {
		...computerBackend,
		settings_get: {},
		ssh_status: {},
		host_call: ({ cmd, args }: { cmd: string; args?: { source?: string } }) =>
			cmd === "clone_plan" && !args?.source ? { parent: "/Users/ana/Projects" } : (answers[cmd] ?? {}),
	},
	setup: async () => {
		await loadComputers();
		const { computers } = await import("#lib/computers/computers.svelte.ts");
		computers.addThere = { from: undefined, clone: true };
	},
});
