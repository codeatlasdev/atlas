import { scene } from "../scene.ts";
import { HOST, mate } from "../crew.ts";
import { created } from "./code-invite.ts";
import { backend } from "./common.ts";
import byProject from "../../../../testdata/crew/member_list_projects.json" with { type: "json" };

const invite = { ...created.invite, projects: [{ group: "group-ac", name: "AC", role: "operator" }] };

/** The invite as the owner finds it, asked for from a project: what the person will see is said before the role. */
export default scene({
	component: () => import("#lib/crew/invite/InviteDialog.svelte"),
	props: { open: true, server: HOST, project: "group-ac" },
	backend: {
		system_info: backend.system_info,
		host_call: (a: { cmd?: string }) =>
			a.cmd === "info"
				? { caps: ["crew_people", "crew_invites", "project_members"] }
				: a.cmd === "member_list"
					? byProject.as_owner
					: { ...created, invite },
	},
	// Open from the start; Escape with words in it asks, and "no" leaves it open.
	open: () => {},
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
