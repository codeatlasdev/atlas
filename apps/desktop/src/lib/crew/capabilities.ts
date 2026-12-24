/**
 * The capability registry of a crew server (#704, `capability_list` and the commands next to it): which tools of
 * hostd's own MCP server a crewmate has, which external MCP servers the owner registered, and the grants that say who
 * may use what. Pure, no Svelte/Tauri, so the rules are bun-testable against the serializer's own reply
 * (`__fixtures__/capability_list.json`).
 *
 * The grants are entries of per-scope files (`crew`, `project`, `team`, `crewmate`); a switch on a crewmate's own page
 * writes and removes entries of the crewmate's file only. The most restrictive entry wins, so a tool that a wider scope
 * denies cannot be switched back on here ({@link ToolView.locked}).
 */
import { dedupeBy } from "#lib/dedupe.ts";

/** `info.caps` has `crew_capabilities`: the commands below exist on this server. */
export const CAPABILITIES_CAP = "crew_capabilities";

export function hasCapabilities(caps: unknown): boolean {
	return Array.isArray(caps) && caps.includes(CAPABILITIES_CAP);
}

export type Scope = "crew" | "project" | "team" | "crewmate";

/** One entry of a grants file, as hostd stores it. */
export interface GrantEntry {
	id: string;
	effect: "allow" | "deny";
	server?: string;
	tools?: string[];
	reason?: string;
}

export interface ToolView {
	name: string;
	group: string;
	/** `approve`, `ask_user` and `my_capabilities` cannot be revoked. */
	core: boolean;
	granted: boolean;
	/** Why it is not granted: `revoked` (a deny entry) or `unreadable` (a grants file cannot be read). */
	code?: string;
	/** The scope that decided: the narrowest `allow`, or the `deny`. */
	scope?: Scope;
	reason?: string;
	/** Not switchable here: core, or refused by a scope wider than the crewmate's own. */
	locked: boolean;
}

export interface ExternalToolView {
	name: string;
	class: "read" | "external";
	granted: boolean;
}

/** A secret a server needs (R8's broker leases it when the server starts) and whether this crewmate can lease it now. */
export interface ServerSecret {
	name: string;
	available: boolean;
}

export interface ServerView {
	name: string;
	label: string;
	granted: boolean;
	/** Handed to the engine at the next turn. */
	rendered: boolean;
	/** `not_granted`, `revoked`, `unreadable`, `definition`, `engine` or `secret`. */
	code?: string;
	scope?: Scope;
	/** The secrets the server needs, by name; never a value. */
	secrets: ServerSecret[];
	tools: ExternalToolView[];
	locked: boolean;
}

export interface Effective {
	engine: string;
	engineSupportsServers: boolean;
	tools: ToolView[];
	servers: ServerView[];
}

/** A server definition, without its warnings. */
export interface ServerDef {
	name: string;
	label: string;
	command: string;
	args: string[];
	env: Record<string, string>;
	/** Names of the secrets the server needs; hostd leases each one when the server starts. */
	secrets: string[];
	tools: Record<string, "read" | "external">;
	trustedOutput: boolean;
	/** Said by hostd (`unpinned_version`). */
	warnings: string[];
	/** The file cannot be used. */
	error?: string;
}

export interface GrantFile {
	scope: Scope;
	id?: string;
	entries: GrantEntry[];
	error?: string;
}

export interface CapabilityList {
	servers: ServerDef[];
	grants: GrantFile[];
	errors: { file: string; error: string }[];
	effective?: Effective;
}

type Obj = Record<string, unknown>;
const obj = (v: unknown): Obj => (v && typeof v === "object" && !Array.isArray(v) ? (v as Obj) : {});
const str = (v: unknown): string => (typeof v === "string" ? v : "");
const arr = (v: unknown): unknown[] => (Array.isArray(v) ? v : []);
const SCOPES: Scope[] = ["crew", "project", "team", "crewmate"];
const scopeOf = (v: unknown): Scope | undefined => SCOPES.find((s) => s === v);

function parseEntry(raw: unknown): GrantEntry | null {
	const o = obj(raw);
	const effect = o.effect === "allow" || o.effect === "deny" ? o.effect : null;
	if (!str(o.id) || !effect) return null;
	const e: GrantEntry = { id: str(o.id), effect };
	if (str(o.server)) e.server = str(o.server);
	const tools = arr(o.tools).filter((t): t is string => typeof t === "string");
	if (tools.length) e.tools = tools;
	if (str(o.reason)) e.reason = str(o.reason);
	return e;
}

function parseServerDef(raw: unknown): ServerDef {
	const o = obj(raw);
	const tools: ServerDef["tools"] = {};
	for (const [k, v] of Object.entries(obj(o.tools))) tools[k] = obj(v).class === "read" ? "read" : "external";
	const env: Record<string, string> = {};
	for (const [k, v] of Object.entries(obj(o.env))) if (typeof v === "string") env[k] = v;
	return {
		name: str(o.name),
		label: str(o.label) || str(o.name),
		command: str(o.command),
		args: arr(o.args).filter((a): a is string => typeof a === "string"),
		env,
		secrets: arr(o.secrets).filter((n): n is string => typeof n === "string"),
		tools,
		trustedOutput: o.trusted_output === true,
		warnings: dedupeBy(arr(o.warnings).filter((w): w is string => typeof w === "string")),
		error: str(o.error) || undefined,
	};
}

function parseEffective(raw: unknown, ownScope: Scope = "crewmate"): Effective {
	const o = obj(raw);
	const tools: ToolView[] = dedupeBy(arr(o.tools), (t) => str(obj(t).name)).map((t) => {
		const x = obj(t);
		const scope = scopeOf(x.scope);
		const core = x.core === true;
		const granted = x.granted === true;
		return {
			name: str(x.name),
			group: str(x.group),
			core,
			granted,
			code: str(x.code) || undefined,
			scope,
			reason: str(x.reason) || undefined,
			locked: core || (!granted && scope !== undefined && scope !== ownScope) || x.code === "unreadable",
		};
	});
	const servers: ServerView[] = dedupeBy(arr(o.servers), (s) => str(obj(s).name)).map((s) => {
		const x = obj(s);
		const scope = scopeOf(x.scope);
		const granted = x.granted === true;
		return {
			name: str(x.name),
			label: str(x.label) || str(x.name),
			granted,
			rendered: x.rendered === true,
			code: str(x.code) || undefined,
			scope,
			locked: (!granted && scope !== undefined && scope !== ownScope) || x.code === "unreadable",
			secrets: arr(x.secrets).map((n) => ({ name: str(obj(n).name), available: obj(n).available === true })),
			tools: dedupeBy(arr(x.tools), (t) => str(obj(t).name)).map((t) => {
				const y = obj(t);
				return {
					name: str(y.name),
					class: y.class === "read" ? "read" : "external",
					granted: y.granted === true,
				};
			}),
		};
	});
	return {
		engine: str(o.engine),
		engineSupportsServers: o.engine_supports_servers === true,
		tools,
		servers,
	};
}

/** Read a `capability_list` reply; anything it does not say is empty. `core` of a tool comes from `builtin`. */
export function parseCapabilities(raw: unknown): CapabilityList {
	const o = obj(raw);
	const core = new Set(
		arr(o.builtin)
			.map(obj)
			.filter((b) => b.core === true)
			.map((b) => str(b.name)),
	);
	const effective = o.effective === undefined ? undefined : parseEffective(withCore(o.effective, core));
	return {
		servers: dedupeBy(arr(o.servers).map(parseServerDef), (s) => s.name),
		grants: arr(o.grants).flatMap((g): GrantFile[] => {
			const x = obj(g);
			const scope = scopeOf(x.scope);
			if (!scope) return [];
			return [
				{
					scope,
					id: str(x.id) || undefined,
					entries: arr(obj(x.file).grants)
						.map(parseEntry)
						.filter((e): e is GrantEntry => e !== null),
					error: str(x.error) || undefined,
				},
			];
		}),
		errors: arr(o.errors).map((e) => ({ file: str(obj(e).file), error: str(obj(e).error) })),
		effective,
	};
}

/** `effective.tools` carry no `core`; the list's `builtin` does. */
function withCore(effective: unknown, core: Set<string>): unknown {
	const e = obj(effective);
	return { ...e, tools: arr(e.tools).map((t) => ({ ...obj(t), core: core.has(str(obj(t).name)) })) };
}

/** The entries of one crewmate's own file. */
export function crewmateEntries(list: CapabilityList, crewmateId: string): GrantEntry[] {
	return list.grants.find((g) => g.scope === "crewmate" && g.id === crewmateId)?.entries ?? [];
}

/** An edit of a grants file: entries merged in by id, ids removed. */
export interface Edit {
	set: GrantEntry[];
	remove: string[];
}

const toolEntryId = (tool: string) => `tool:${tool}`.slice(0, 64);
const allowEntryId = (server: string) => `allow:${server}`;
const denyEntryId = (server: string) => `deny:${server}`;

/** Switch a tool of hostd's own server off (a deny entry in the crewmate's file) or back on (the entry goes). */
export function toolEdit(tool: string, on: boolean): Edit {
	return on
		? { set: [], remove: [toolEntryId(tool)] }
		: { set: [{ id: toolEntryId(tool), effect: "deny", tools: [tool] }], remove: [] };
}

/** Switch an external server on (an allow entry) or off (a deny entry) for the crewmate. */
export function serverEdit(server: string, on: boolean): Edit {
	return on
		? { set: [{ id: allowEntryId(server), effect: "allow", server }], remove: [denyEntryId(server)] }
		: { set: [{ id: denyEntryId(server), effect: "deny", server }], remove: [allowEntryId(server)] };
}

/** The words of a server's state for a person, as a code to a message the screen picks (`not_granted`, ...). */
export type ServerNotice =
	"not_granted" | "revoked" | "unreadable" | "definition" | "engine" | "secret" | null;

export function serverNotice(s: ServerView): ServerNotice {
	switch (s.code) {
		case "not_granted":
		case "revoked":
		case "unreadable":
		case "definition":
		case "engine":
		case "secret":
			return s.code;
		default:
			return null;
	}
}

/** The tools of the group `group`, in the order hostd lists them. */
export function toolsByGroup(tools: ToolView[]): { group: string; tools: ToolView[] }[] {
	const out: { group: string; tools: ToolView[] }[] = [];
	for (const t of tools) {
		const g = out.find((x) => x.group === t.group);
		if (g) g.tools.push(t);
		else out.push({ group: t.group, tools: [t] });
	}
	return out;
}

/** A server definition as a form edits it: `args` one per line, `env` as `NAME=value` lines, tools as `name` or `name:read`. */
export interface ServerForm {
	name: string;
	label: string;
	command: string;
	args: string;
	env: string;
	/** Names of secrets, one per line. */
	secrets: string;
	tools: string;
	trustedOutput: boolean;
}

export const emptyForm = (): ServerForm => ({
	name: "",
	label: "",
	command: "",
	args: "",
	env: "",
	secrets: "",
	tools: "",
	trustedOutput: false,
});

export function formOf(d: ServerDef): ServerForm {
	return {
		name: d.name,
		label: d.label,
		command: d.command,
		args: d.args.join("\n"),
		env: Object.entries(d.env)
			.map(([k, v]) => `${k}=${v}`)
			.join("\n"),
		secrets: d.secrets.join("\n"),
		tools: Object.entries(d.tools)
			.map(([k, v]) => (v === "read" ? `${k}:read` : k))
			.join("\n"),
		trustedOutput: d.trustedOutput,
	};
}

const lines = (s: string) =>
	s
		.split("\n")
		.map((l) => l.trim())
		.filter(Boolean);

/** The `definition` of `capability_server_set` for a form; hostd checks it and says why when it is wrong. */
export function definitionOf(f: ServerForm): Record<string, unknown> {
	const env: Record<string, string> = {};
	for (const l of lines(f.env)) {
		const at = l.indexOf("=");
		if (at > 0) env[l.slice(0, at).trim()] = l.slice(at + 1);
	}
	const tools: Record<string, { class: "read" | "external" }> = {};
	for (const l of lines(f.tools)) {
		const read = l.endsWith(":read");
		tools[read ? l.slice(0, -5) : l] = { class: read ? "read" : "external" };
	}
	return {
		version: 1,
		name: f.name.trim(),
		label: f.label.trim() || f.name.trim(),
		transport: "stdio",
		command: f.command.trim(),
		args: f.args.split("\n").filter((a) => a.trim() !== ""),
		env,
		secrets: lines(f.secrets),
		tools,
		trusted_output: f.trustedOutput,
	};
}
