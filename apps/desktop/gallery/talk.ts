/** A project whose crew sees the person's agents and talks with them: the answers of `mail_crew_sees` and of the mail. */
import { NOW } from "./crew.ts";
import { withTeam } from "./place.ts";

const at = (ago: number) => (NOW - ago) * 1000;
const entry = (name: string, engine: string, more: object) => ({ name, engine, state: "working", ...more });

const names = [
	entry("nami@harbor", "claude", { kind: "crewmate", computer: "harbor" }),
	entry("zoro@harbor", "claude", { kind: "crewmate", computer: "harbor" }),
	entry("release-5/claude", "claude", { kind: "agent", computer: "n-mac", tab: "p-asks" }),
];

const mail = [
	{
		id: "m1",
		from: "nami@harbor",
		to: "release-5/claude",
		kind: "ask",
		text: "Are you still editing cart.css? I need to change the button heights.",
		at: at(600),
		state: "answered",
		to_tab: "p-asks",
	},
	{
		id: "m2",
		from: "release-5/claude",
		to: "nami@harbor",
		kind: "say",
		text: "Not anymore, it is committed. Go ahead.",
		reply_to: "m1",
		at: at(540),
		state: "delivered",
		from_tab: "p-asks",
	},
	{
		id: "m3",
		from: "person",
		to: "zoro@harbor",
		kind: "say",
		text: "Run the cart tests again.",
		at: at(120),
		state: "waiting",
	},
];

const answer = (servers: object[]) => ({ project: "github.com/acme/shop", on: true, servers });
const seen = (name: string, why: string | null, on = true) => ({
	server: `atlas-crew@${name}`,
	name,
	on,
	why,
});

/** The team's project with what `mail_crew_sees` answers, and what was said when `talking`. */
export function withSight(servers: object[], talking = false) {
	const host = withTeam.backend.host_call;
	return {
		backend: {
			...withTeam.backend,
			host_call: (args: { cmd: string; args?: { host?: string } }) =>
				args.cmd === "mail_crew_sees" ? answer(servers) : host(args),
			agent_mail: talking ? mail : [],
			agent_names: names,
			agent_quiet: false,
		},
		setup: withTeam.setup,
	};
}

export const sight = {
	seen: [seen("harbor", null), seen("a-build-server-with-a-very-long-name.internal.example.com", null)],
	closed: [
		seen("harbor", "members"),
		seen("crew-02", "no_link"),
		seen("crew-03", "older"),
		seen("crew-04", "no_crewmate"),
		seen("crew-05", "unreachable"),
		seen("crew-06", "off", false),
	],
};
