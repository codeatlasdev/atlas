/**
 * What a crewmate is doing, in a few words, from the last step hostd recorded.
 *
 * A step is "<tool> <first string argument>" (crates/atlas-host/src/crewmates/runner.rs, from the agent's hooks), e.g.
 * "Read /…/src/app.ts" or "bash git status". The working line shows it instead of a bare "Working", like the onboarding
 * story does.
 */
import { m } from "#lib/i18n/m.ts";

/** Last path segment; omp's hashline edits name the target "[path#TAG]", so the brackets and tag go first. */
const base = (p: string) => {
	const path = p.replace(/^\[([^#\]]*).*$/, "$1");
	return path.split("/").filter(Boolean).pop() ?? path;
};

const SHELL: [RegExp, () => string][] = [
	[
		/^(bun|npm|pnpm|yarn)\s+(run\s+)?test\b|^cargo\s+test\b|^pytest\b|^go\s+test\b|^flutter\s+test\b/,
		() => m.crew_workspace_step_running_tests(),
	],
	[
		/^(bun|npm|pnpm|yarn)\s+(install|add|i)\b|^cargo\s+(add|fetch)\b|^pip\s+install\b/,
		() => m.crew_workspace_step_installing_dependencies(),
	],
	[
		/^(cargo\s+(build|check)|bun\s+run\s+build|npm\s+run\s+build|tsc\b|svelte-check\b)/,
		() => m.crew_workspace_step_building(),
	],
	[/^gh\b/, () => m.crew_workspace_step_github()],
	[/^git\b/, () => m.crew_workspace_step_git()],
];

export function stepPhrase(step: string | undefined): string {
	const s = (step ?? "").trim();
	if (!s) return m.crew_chat_header_working();
	const space = s.indexOf(" ");
	const tool = (space < 0 ? s : s.slice(0, space)).toLowerCase();
	const arg = space < 0 ? "" : s.slice(space + 1).trim();

	switch (tool) {
		case "read":
			return arg ? m.crew_workspace_step_reading_file({ file: base(arg) }) : m.crew_workspace_step_reading();
		case "edit":
		case "multiedit":
			return arg ? m.crew_workspace_step_editing_file({ file: base(arg) }) : m.crew_workspace_step_editing();
		case "write":
			return arg ? m.crew_workspace_step_writing_file({ file: base(arg) }) : m.crew_workspace_step_writing();
		case "grep":
			return arg ? m.crew_workspace_step_searching_for({ query: arg }) : m.crew_workspace_step_searching();
		case "glob":
			return m.crew_workspace_step_looking_for_files();
		case "websearch":
		case "webfetch":
		case "web_search":
		case "web_fetch":
			return m.crew_workspace_step_web_searching();
		case "task":
		case "dispatch":
			return m.crew_workspace_step_delegating();
		// The engines' plan tools (claude, opencode, codex, omp): the checklist above the work is what they fill.
		case "todowrite":
		case "update_plan":
		case "todo":
			return m.crew_workspace_step_updating_plan();
		case "bash":
		case "shell":
		case "exec": {
			// "cd apps/store && bun test": the folder change is not what it is doing, the command after it is.
			const cmd = arg.replace(/^cd\s+\S+\s*(&&|;)\s*/, "");
			for (const [re, phrase] of SHELL) if (re.test(cmd)) return phrase();
			const program = cmd.split(/\s+/)[0];
			return program
				? m.crew_workspace_step_running_program({ program: base(program) })
				: m.crew_workspace_step_running_command();
		}
	}
	// Unknown tools (MCP and the like): the last segment of the id, as words.
	const name = tool.split("__").pop()!.replace(/[_-]+/g, " ");
	return m.crew_workspace_step_using_tool({ tool: name });
}

/** How long a recorded step stays on the line of a server that sends no run events; after that the line is the one honest word. */
const STEP_HOLD_MS = 4000;

/** The working line of a task from its legacy steps (a server without run events): the latest step while fresh, else "Thinking". */
export function workingLabel(step: string | undefined, stepAt: number | undefined, now: number): string {
	if (step && stepAt !== undefined && now - stepAt < STEP_HOLD_MS) return stepPhrase(step);
	return m.crew_chat_setup_conversation_thinking();
}

/** A tool's own name for a person: the last segment of an MCP id (`mcp__atlas__capture` is `capture`). */
export function toolName(tool: string): string {
	return tool.split("__").pop()!.replace(/[_-]+/g, " ");
}
