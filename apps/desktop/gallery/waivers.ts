import type { Finding } from "./run.ts";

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
	/** On screen only when its answer arrives in time: not finding it is no fault. */
	sometimes?: boolean;
}

export const WAIVERS: Waiver[] = [
	{
		scene: "pr-tab",
		rule: "spill",
		file: "PrTab.svelte",
		reason: "the space a wrapped line of `pre-wrap` leaves hanging past its edge draws nothing",
	},
	{
		scene: "group-settings",
		rule: "untranslated",
		file: "",
		selector: "Claude Code",
		reason: "a product's name",
	},
	{
		scene: "source-control",
		rule: "moved",
		file: "SourceControl.svelte",
		reason: "what git refused is said above the message box, when it answers",
	},
	{
		scene: "pr-tab",
		rule: "untranslated",
		file: "",
		reason: "the title, body, branch and check names are GitHub's own words",
	},
	{
		scene: "chat-next-everything",
		rule: "moved",
		file: "MessageText.svelte",
		sometimes: true,
		reason:
			"a diagram takes its own height once it is drawn, which nobody knows before; the newest words stay in sight",
	},
	{
		scene: "chat-next-everything",
		rule: "moved",
		file: "AnswerRow.svelte",
		sometimes: true,
		reason:
			"a diagram takes its own height once it is drawn, which nobody knows before; the newest words stay in sight",
	},
	{
		scene: "chat-next-everything",
		rule: "untranslated",
		file: "",
		reason: "the title of a tagged block is the agent's own name for it",
	},
	{
		scene: "sidebar-folders",
		rule: "moved",
		file: "WorkItem.svelte",
		sometimes: true,
		reason:
			'"Waiting for you" is there only when something waits: here it arrives with the crewmate that asks',
	},
	{
		scene: "sidebar-folder-menu",
		rule: "moved",
		file: "WorkItem.svelte",
		sometimes: true,
		reason:
			'"Waiting for you" is there only when something waits: here it arrives with the crewmate that asks',
	},
	{
		scene: "sidebar-folders",
		rule: "moved",
		file: "CrewmateListRow.svelte",
		sometimes: true,
		reason: "a crewmate's row slides in as it arrives",
	},
	{
		scene: "sidebar-folder-menu",
		rule: "moved",
		file: "CrewmateListRow.svelte",
		sometimes: true,
		reason: "a crewmate's row slides in as it arrives",
	},
	{
		scene: "channel-new",
		rule: "moved",
		file: "NewChannel.svelte",
		reason: "a dialog in the middle of the window grows once when the project's crewmates are first read",
	},
	{
		scene: "channel-members",
		rule: "moved",
		file: "NewChannel.svelte",
		reason: "a dialog in the middle of the window grows once when the project's crewmates are first read",
	},
	{
		scene: "sidebar-folder-menu",
		rule: "dead-control",
		file: "AddMenu.svelte",
		reason: "the open folder menu covers the rows under it, as a menu does",
	},
	{
		scene: "channel-new",
		rule: "text-lost",
		file: "NewChannel.svelte",
		reason: "leaving the dialog is Escape, which cancels it: the next one starts from its folder again",
	},
	{
		scene: "channel-members",
		rule: "text-lost",
		file: "NewChannel.svelte",
		reason: "leaving the dialog is Escape, which cancels it: the next one starts from its folder again",
	},
	{
		scene: "sidebar-folder-menu",
		rule: "dead-control",
		file: "CrewmateMore.svelte",
		reason: "the open folder menu covers the rows under it, as a menu does",
	},
	{
		scene: "sidebar-folder-menu",
		rule: "text-lost",
		file: "SearchField.svelte",
		reason: "leaving this scene is Escape, which is also how the filter is cleared",
	},
	{
		scene: "chat-queue",
		rule: "untranslated",
		file: "",
		reason: "the person's own words in the message box",
	},
	{
		scene: "chat-files",
		rule: "moved",
		file: "FileChip.svelte",
		reason:
			"a picture on disk has no known size before it is read: at the end, the lines above it go up once",
	},
	{
		scene: "chat-files",
		rule: "untranslated",
		file: "",
		reason: "the person's own words and the name of their file",
	},
	{
		scene: "chat-next-notices-crew",
		rule: "moved",
		file: "CornerNotice.svelte",
		reason:
			"a card already in the corner goes up once, when the message box that loads late appears under it",
	},
	{
		scene: "crewmate",
		rule: "untranslated",
		file: "",
		selector: "Claude Code",
		reason: "a product name, the same in every language",
		sometimes: true,
	},
	{
		scene: "first-run-agent",
		rule: "untranslated",
		file: "",
		selector: "Claude Code",
		reason: "a product name, the same in every language",
	},
	{
		scene: "new-chat",
		rule: "untranslated",
		file: "",
		selector: "Claude Code",
		reason: "a product name, the same in every language",
	},
	{
		scene: "notices-deck",
		rule: "way-out",
		file: "",
		reason:
			"the scene is toasts alone, which the runner leaves out of what can be pressed: each has its close button",
	},
	{
		scene: "code-invite",
		rule: "moved",
		file: "InviteDialog.svelte",
		reason: "the dialog grows from the form into the invite that the press asked for",
	},
	{
		scene: "sidebar-team",
		rule: "moved",
		file: "WorkItem.svelte",
		reason:
			"the first run of a project only: after it the room its crew takes is remembered (place/peopleRoom)",
	},
	{
		scene: "project-team",
		rule: "offscreen",
		file: "RowMore.svelte",
		reason: "the run presses a worktree's menu button while it is below the window, which a person cannot do",
		sometimes: true,
	},
	{
		scene: "project-crew-closed",
		rule: "offscreen",
		file: "RowMore.svelte",
		reason: "the run presses a worktree's menu button while it is below the window, which a person cannot do",
		sometimes: true,
	},
	{
		scene: "project-crew-off",
		rule: "offscreen",
		file: "RowMore.svelte",
		reason: "the run presses a worktree's menu button while it is below the window, which a person cannot do",
		sometimes: true,
	},
	{
		scene: "project-crew-sees",
		rule: "offscreen",
		file: "RowMore.svelte",
		reason: "the run presses a worktree's menu button while it is below the window, which a person cannot do",
		sometimes: true,
	},
	{
		scene: "project-talk",
		rule: "offscreen",
		file: "RowMore.svelte",
		reason: "the run presses a worktree's menu button while it is below the window, which a person cannot do",
		sometimes: true,
	},
	{
		scene: "jump",
		rule: "text-lost",
		file: "Palette.svelte",
		reason: "a search palette opens empty every time",
	},
	{
		scene: "chat-start",
		rule: "dead-control",
		file: "RecentSessions.svelte",
		selector: "Which currency for the invoice?",
		reason:
			"a chat of Atlas opens in a tab of its own (`lib/projectChat/sessions.test.ts`), which the panes mount and this scene does not",
		sometimes: true,
	},
	{
		scene: "chat-aside",
		rule: "moved",
		file: "CallRow.svelte",
		reason:
			"the press that opens the panel gives it its room under the thread, once; the answer moves nothing",
		sometimes: true,
	},
	{
		scene: "chat-where",
		rule: "untranslated",
		file: "",
		selector: "Add the coupon field to the cart and cover it with a test",
		reason: "the person's own draft, drawn a second time behind the box for its marks",
	},
	{
		scene: "chat-slash",
		rule: "dead-control",
		file: "AnswerRow.svelte",
		reason: "the open list stands over the end of the thread until the word is taken or Escape is pressed",
		sometimes: true,
	},
	{
		scene: "chat-slash",
		rule: "dead-control",
		file: "WhereChoice.svelte",
		reason: "the open list stands over what is above the box until the word is taken or Escape is pressed",
		sometimes: true,
	},
	{
		scene: "chat-slash-find",
		rule: "dead-control",
		file: "WhereChoice.svelte",
		reason: "the open list stands over what is above the box until the word is taken or Escape is pressed",
		sometimes: true,
	},
	{
		scene: "chat-mention",
		rule: "dead-control",
		file: "WhereChoice.svelte",
		reason: "the open list stands over what is above the box until the word is taken or Escape is pressed",
		sometimes: true,
	},
	{
		scene: "chat-mention",
		rule: "dead-control",
		file: "AnswerRow.svelte",
		reason: "the open list stands over the end of the thread until the word is taken or Escape is pressed",
		sometimes: true,
	},
	{
		scene: "chat-point",
		rule: "dead-control",
		file: "AnswerRow.svelte",
		reason: "the open list stands over the end of the thread until the word is taken or Escape is pressed",
		sometimes: true,
	},
	{
		scene: "ship-card",
		rule: "way-out",
		file: "",
		reason: "the card stands alone: in the app the changes around it say what git refused and hold the retry",
	},
	{
		scene: "new-tab-menu",
		rule: "untranslated",
		file: "",
		selector: "Pull request",
		reason: "a pull request has the same name in pt-BR (`i18n/style`)",
	},
	{
		scene: "crew-captures",
		rule: "dead-control",
		file: "CaptureViewer.svelte",
		selector: 'button ""',
		reason: "the backdrop is pressed beside the picture; the runner presses its middle, where the picture is",
	},
	{
		scene: "chat-next-mark",
		rule: "way-out",
		file: "",
		reason:
			"the first Escape leaves the marking and keeps the viewer, the next closes it (`live.test.ts` marks by keyboard)",
	},
	{
		scene: "notices",
		rule: "way-out",
		file: "",
		reason: "the cards stand alone: there is no refused screen behind them to retry or leave",
	},
	{
		scene: "changes",
		rule: "crash",
		file: "DiffView.svelte",
		reason: "`git_diff` answers one entry per path (`git_review::merge_by_path` and its tests)",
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
		scene: "checklist",
		rule: "dead-control",
		file: "Checklist.svelte",
		selector: "Adicionar um projeto",
		reason: "the same button in pt-BR (the narrow window)",
	},
	{
		scene: "settings-shell",
		rule: "crash",
		file: "ShellLinks.svelte",
		reason: "`shell_info` lists a fixed set of tools (`shell_env::info`), so none repeats",
	},
	{
		scene: "settings-capture",
		rule: "way-out",
		file: "",
		reason:
			"the page alone says why it is empty; the Settings dialog around it has the navigation and the close button",
	},
	{
		scene: "discover",
		rule: "text-lost",
		file: "SearchField.svelte",
		reason: "a search filter is not work to keep: reopening starts a new scan",
	},
	{
		scene: "file-go",
		rule: "text-lost",
		file: "SearchField.svelte",
		reason: "a search filter is not work to keep",
	},
	{
		scene: "file-compose",
		rule: "dead-control",
		file: "ComposeView.svelte",
		reason: "the empty state also empties the project list, so there is no worktree to run compose in",
	},
	{
		scene: "crew-recruit",
		rule: "dead-control",
		file: "QuestionCard.svelte",
		selector: "Something else",
		reason: '"Something else" puts the focus in the answer box, which already has it when the question opens',
	},
	{
		scene: "crew-recruit",
		rule: "dead-control",
		file: "QuestionCard.svelte",
		selector: "Outra coisa",
		reason: "the same button in pt-BR (the narrow window)",
	},
	{
		scene: "files",
		rule: "off-line",
		file: "Explorer.svelte",
		selector: '"src"',
		reason:
			"the icon theme's `folder-src` hangs a mark below the folder (to y=15 of 16); the folder itself is centred on the name",
	},
	{
		scene: "panel-broken",
		rule: "dead-control",
		file: "ConfigProblem.svelte",
		selector: "atlas.yaml",
		reason:
			"it opens the file's tab in the project's workspace (`lib/panel/configProblemView.test.ts`), which this scene does not mount",
	},
	{
		scene: "panel-broken",
		rule: "dead-control",
		file: "SetupRow.svelte",
		selector: "Run now",
		reason: "in the refused state the refusal's own notice sits over the bottom corner until it is closed",
	},
	{
		scene: "files",
		rule: "crash",
		file: "Explorer.svelte",
		reason: "a folder cannot list one name twice",
	},
];

/**
 * `findings` split into what is open and what a waiver covers; a waiver that matches nothing joins `failed`, except an
 * `off-line` one on a 1x screen, where that rule sees less (`layout.ts`).
 */
export function applyWaivers(
	findings: Finding[],
	scenes: string[],
	{ waive, retina }: { waive: boolean; retina: boolean },
	failed: string[],
) {
	const waived: (Finding & { reason: string })[] = [];
	const used = new Set<Waiver>();
	const open = findings.filter((f) => {
		const w =
			waive &&
			WAIVERS.find(
				(w) =>
					w.scene === f.scene &&
					w.rule === f.rule &&
					f.source.includes(w.file) &&
					f.selector.includes(w.selector ?? ""),
			);
		if (!w) return true;
		used.add(w);
		waived.push({ ...f, reason: w.reason });
		return false;
	});
	if (waive)
		for (const w of WAIVERS)
			if (scenes.includes(w.scene) && !used.has(w) && !w.sometimes && (retina || w.rule !== "off-line"))
				failed.push(`waiver ${w.scene}/${w.rule}/${w.file} matches nothing: delete it (gallery/waivers.ts)`);
	return { open, waived };
}

/** One scene's line of the run: what is open, and what a waiver covers apart from it. */
export function verdict(
	r: { findings: Finding[]; failed: string[] },
	how: { waive: boolean; retina: boolean },
) {
	const { open, waived } = applyWaivers(r.findings, [], how, []);
	const left = open.length + r.failed.length;
	return `${left ? `${left} to look at` : "clean"}${waived.length ? `, ${waived.length} waived` : ""}`;
}
