/**
 * Owns: the commands about the crew, for ⌘K and the command palette. Their code (the crew store, the recruit flow, the
 * dialogs) loads when one is chosen: the first screen carries only their names.
 */
import { m } from "#lib/i18n/m.ts";
import { named, type Command } from "#lib/keymap.svelte.ts";
import { place } from "#lib/place/place.svelte.ts";
import { crewWaiting } from "#lib/stores/crewWaiting.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";

const actions = () => import("#lib/crew/workspace/actions.svelte.ts");
const nav = () => import("#lib/crew/workspace/navigate.svelte.ts");
const views = () => import("#lib/crew/crewViews.ts");
const hasCrew = () => crewWaiting.mates.length > 0;

/** Groups, the organization, integrations and the servers. */
const serverCommands = () =>
	named([
		{
			id: "atlas::NewCrewGroup",
			on: "anywhere",
			label: () => m.crew_workspace_sidebar_new_group(),
			run: () => void import("#lib/crew/org/groupActions.svelte.ts").then(({ newGroup }) => newGroup()),
			when: hasCrew,
		},
		{
			id: "atlas::CrewOrganization",
			on: "anywhere",
			label: () => m.crew_org_title(),
			run: () => void views().then(({ showView }) => showView("organization")),
			when: hasCrew,
		},
		{
			id: "atlas::CrewIntegrations",
			on: "anywhere",
			label: () => m.crew_workspace_integrations_catalog_integrations(),
			run: () => (place.catalog = { detail: null }),
		},
		{
			id: "atlas::CrewServerSettings",
			on: "anywhere",
			label: () => m.crew_workspace_sidebar_footer_crew_server_settings(),
			// With no server there is no page: the app's settings are where one is added.
			run: () =>
				void Promise.all([nav(), import("#lib/stores/crew.svelte.ts")]).then(([{ crewNav }, { crew }]) => {
					if (crew.servers.some((h) => h.key !== "")) crewNav.openSettings();
					else void import("#lib/stores/updates.svelte.ts").then(({ updates }) => updates.show("crew"));
				}),
		},
		{
			id: "atlas::AddCrewServer",
			on: "anywhere",
			label: () => m.crew_workspace_sidebar_footer_add_a_crew_server(),
			run: () =>
				void import("#lib/crew/crewOnboarding.svelte.ts").then(({ crewOnboarding }) =>
					crewOnboarding.openAt("connect"),
				),
		},
	]);

export const crewCommands = (): Command[] => [
	...named([
		{
			id: "atlas::Waiting",
			on: "anywhere",
			label: () => m.chat_decision_region(),
			run: () => (ws.view = "waiting"),
		},
		// The open crewmate's own, as ⌘K offered them beside it.
		...(["profile", "rename"] as const).map((action) => ({
			id: action === "profile" ? "atlas::CrewmateProfile" : "atlas::RenameCrewmate",
			on: ["crew" as const],
			label: () => (action === "profile" ? m.crew_nav_menu_profile() : m.common_action_rename()),
			run: () =>
				void Promise.all([actions(), import("#lib/stores/crew.svelte.ts")]).then(
					([{ handleContextAction }, { crew }]) => {
						const open = crew.selected;
						if (open) void handleContextAction(open.hostKey, open.crewmateId, action);
					},
				),
			when: hasCrew,
		})),
		{
			id: "atlas::Computers",
			on: "anywhere",
			label: () => m.place_computers_title(),
			run: () => (ws.view = "computers"),
		},
		{
			id: "atlas::NewCrewmate",
			on: "anywhere",
			label: () => m.crew_workspace_sidebar_header_new_crewmate(),
			run: () => void actions().then(({ recruit }) => recruit.start()),
		},
		{
			id: "atlas::NewCrewTask",
			on: "anywhere",
			label: () => m.crew_first_mate_new_task_title(),
			run: () => (place.newTask = true),
			when: hasCrew,
		},
	]),
	...serverCommands(),
];
