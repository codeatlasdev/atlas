/**
 * Findings that are not defects, each with the reason. This list only shrinks: one that matches nothing in a run of its
 * scene fails the run. `--no-waivers` shows everything (to compare with a tree from before a fix).
 */
export interface Waiver {
	scene: string;
	rule: string;
	/** The file the finding names. */
	file: string;
	/** The control or anchor, when the rule must stay on for the rest of the file. */
	selector?: string;
	reason: string;
}

export const WAIVERS: Waiver[] = [
	{
		scene: "changes",
		rule: "crash",
		file: "DiffView.svelte",
		reason: "`git_diff` answers one entry per path (`git_review::merge_by_path` and its tests)",
	},
	{
		scene: "sidebar",
		rule: "console",
		file: "",
		reason:
			"a native panel that refuses: the window's `unhandledrejection` handler shows the toast and logs it",
	},
	{
		scene: "settings-agents",
		rule: "crash",
		file: "AgentSettings.svelte",
		reason: "`agent_list` has one row per id (`agent::registry::customs` drops a repeated one, with tests)",
	},
	{
		scene: "machine",
		rule: "crash",
		file: "MachineDrawerBody.svelte",
		reason: "every list of `machine_report` is unique by construction (map keys and ids, `cmds::machine`)",
	},
	{
		scene: "checklist",
		rule: "dead-control",
		file: "Checklist.svelte",
		selector: "Add a project",
		reason: '"Add a project" runs a command the sidebar registers, and this scene does not mount it',
	},
	{
		scene: "settings-mobile",
		rule: "crash",
		file: "MobileSettings.svelte",
		reason: "`mobile_devices` answers one row per node id, the key of hostd's device table",
	},
	{
		scene: "settings-shell",
		rule: "crash",
		file: "ShellLinks.svelte",
		reason: "`shell_info` lists a fixed set of tools (`shell_env::info`), so none repeats",
	},
	{
		scene: "settings-shell",
		rule: "console",
		file: "",
		selector: "System browser",
		reason: "a refused save: the window's `unhandledrejection` handler shows the toast and logs it",
	},
	{
		scene: "settings-capture",
		rule: "way-out",
		file: "",
		reason:
			"the page alone says why it is empty; the Settings dialog around it has the navigation and the close button",
	},
	{ scene: "files", rule: "crash", file: "Explorer.svelte", reason: "a folder cannot list one name twice" },
];
