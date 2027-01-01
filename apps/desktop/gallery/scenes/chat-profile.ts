import { scene } from "../scene.ts";
import { backend, hostd, loadProjects } from "./common.ts";

const answers = hostd({
	crew_host_start: { always_on: false },
	chat_to_crewmate: { crewmate: { id: "m1" } },
	crewmate_list: { crewmates: [] },
	crewmate_tasks: { tasks: [] },
	crew_settings_get: {},
});

/** What makes a chat the person's own, and the way to a crewmate that knows it. */
export default scene({
	component: () => import("../Profile.svelte"),
	props: {
		profile: {
			name: "Marina",
			instructions: "Answer in short sentences. Run the tests before you say it is done.",
		},
	},
	backend: {
		...backend,
		host_call: (call: { cmd: string; args?: Record<string, unknown> }) =>
			call.cmd === "chat_profile" ? { profile: call.args } : answers(call),
	},
	setup: loadProjects,
	open: () => void dispatchEvent(new Event("gallery:profile")),
});
