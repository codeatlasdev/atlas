// Every tool a harness can call is either decided by the guard or classified here with the reason it is not.
// `testdata/agent-tools.json` lists the tool names (with where they came from); `scripts/agent-guard.test.ts` fails when a
// listed tool is neither decided nor classified, so a new tool of a harness update cannot be silently unguarded.

/** omp tools `fromOmp` turns into a `Call`. */
export const OMP_DECIDED = ["bash", "write", "edit", "ast_edit", "notebook", "eval", "debug", "github"] as const;

/** omp tools the guard has no opinion on, and why. `mcp__*` tools run in their own server, outside the guard. */
export const OMP_CLASSIFIED: Record<string, string> = {
	ask: "asks the user a question",
	ast_grep: "read-only search",
	browser: "drives a browser tab; writes no repository files",
	checkpoint: "conversation state, not files",
	computer: "desktop UI automation; no file or shell API",
	context_notes: "the session's own notes, kept in its session state",
	dsm: "binary-analysis databases opened by eval helpers; checkouts are not touched",
	find: "read-only search",
	generate_image: "writes the image under the session's artifacts directory",
	gitlab: "acts on GitLab projects; this repository is on GitHub",
	glob: "read-only search",
	goal: "session bookkeeping",
	grep: "read-only search",
	learn: "long-term memory, kept in omp's own state",
	lsp: "queries and refactors inside the session's workspace; the tool's edits go through the workspace's own files",
	manage_skill: "managed skills, kept in omp's own state",
	memory_edit: "long-term memory, kept in omp's own state",
	new_context: "session bookkeeping",
	read: "read-only",
	recall: "long-term memory, read-only",
	reflect: "long-term memory, read-only",
	retain: "long-term memory, kept in omp's own state",
	rewind: "conversation state, not files",
	security_scan: "read-only scan",
	ssh: "runs on a remote host, not in this checkout",
	task: "subagents run through the same extension, so each of their calls is decided",
	think: "session bookkeeping",
	todo: "session bookkeeping",
	tts: "speaks text; writes no repository files",
	video_read: "read-only",
	wait: "waits for background jobs",
	web_search: "network read",
	yield: "ends a subagent's turn",
};

/** Claude Code tools the PreToolUse matcher in `.claude/settings.json` sends to the guard. */
export const CLAUDE_DECIDED = ["Bash", "PowerShell", "Monitor", "Write", "Edit", "MultiEdit", "NotebookEdit"] as const;

const NO_FILES = "no file or shell access";
const READ_ONLY = "read-only";
const SESSION = "session bookkeeping";
export const CLAUDE_CLASSIFIED: Record<string, string> = {
	Agent: "subagents run the same project hooks, so each of their calls is decided",
	Artifact: "publishes a file to claude.ai; changes nothing local",
	AskUserQuestion: NO_FILES,
	CodeHost: "acts on GitLab or Azure DevOps, not this GitHub repository",
	CronCreate: SESSION,
	CronDelete: SESSION,
	CronList: SESSION,
	EndConversation: SESSION,
	EnterPlanMode: SESSION,
	EnterWorktree: "creates its own worktree under .claude/worktrees (a scratch location)",
	ExitPlanMode: SESSION,
	ExitWorktree: "removes only the worktree Claude Code itself created under .claude/worktrees",
	Glob: READ_ONLY,
	Grep: READ_ONLY,
	ListAgents: READ_ONLY,
	ListMcpResourcesTool: READ_ONLY,
	ListPlugins: READ_ONLY,
	ListSkills: READ_ONLY,
	LSP: "code intelligence; its edits go through Write/Edit",
	McpEvents: NO_FILES,
	propose_skills: NO_FILES,
	PushNotification: NO_FILES,
	Read: READ_ONLY,
	ReadMcpResourceTool: READ_ONLY,
	RemoteTrigger: "cloud scheduled tasks on claude.ai",
	REPL: "Code Mode: every tool call its code makes passes through PreToolUse like any other",
	ReportFindings: NO_FILES,
	ScheduleWakeup: SESSION,
	SearchPlugins: READ_ONLY,
	SearchSkills: READ_ONLY,
	SendFeedback: NO_FILES,
	SendMessage: NO_FILES,
	SendUserFile: "delivers a file to the app; changes nothing local",
	ShareOnboardingGuide: "uploads a file; changes nothing local",
	Skill: "runs a skill, whose own tool calls pass through PreToolUse",
	SubagentHandback: SESSION,
	SuggestPluginInstall: NO_FILES,
	SuggestSkills: NO_FILES,
	TaskCreate: SESSION,
	TaskGet: SESSION,
	TaskList: SESSION,
	TaskOutput: SESSION,
	TaskStop: SESSION,
	TaskUpdate: SESSION,
	TodoWrite: SESSION,
	ToolSearch: READ_ONLY,
	WaitForMcpServers: NO_FILES,
	WebFetch: "network read",
	WebSearch: "network read",
	Workflow: "its subagents' tool calls pass through PreToolUse like any other",
};

/** Codex tools the PreToolUse matcher in `.codex/hooks.json` sends to the guard. */
export const CODEX_DECIDED = ["Bash", "apply_patch"] as const;
