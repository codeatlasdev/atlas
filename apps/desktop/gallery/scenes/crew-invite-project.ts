import { scene } from "../scene.ts";
import { HOST, mate } from "../crew.ts";
import byProject from "../../../../testdata/crew/member_list_projects.json" with { type: "json" };

/** The invite as the owner finds it, asked for from a project: what the person will see is said before the role. */
export default scene({
	component: () => import("#lib/crew/invite/InviteDialog.svelte"),
	props: { open: true, server: HOST, project: "group-ac" },
	backend: {
		host_call: (a: { cmd?: string }) =>
			a.cmd === "info"
				? { caps: ["crew_people", "crew_invites", "project_members"] }
				: a.cmd === "member_list"
					? byProject.as_owner
					: {},
	},
	setup: async () => {
		const { crew } = await import("#lib/stores/crew.svelte.ts");
		crew.servers = [
			{
				key: HOST,
				name: "box",
				ok: true,
				conn: "ok",
				crewmates: [mate(0, { group: "group-ac", hook_task_unbound: true })],
				groups: [
					{ id: "group-ac", name: "AC", projects: [] },
					{ id: "group-blue", name: "Cofre Azul", projects: [] },
				],
			},
		] as never;
	},
});
