/** Two crew servers: the second one is open, with the switcher in the header. */
import { mate } from "../crew.ts";
import { running, serverHome, SOUTH } from "../serverHome.ts";

export default serverHome([running(1), mate(4)], {
	hostKey: SOUTH,
	more: {
		crew_servers_list: [
			{ host: "atlas-crew@box", name: "box" },
			{ host: "atlas-crew@south", name: "south", admin: { target: "ubuntu@south" } },
		],
	},
});
