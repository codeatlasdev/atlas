/**
 * AG-UI on a crew server (#706, #707), as the settings read it: where a crewmate's remote AG-UI agent is and how its
 * last run went (`crew_agui_engine_get` / `_set`), and the outbound endpoint with its tokens (`crew_agui_get` / `_set`,
 * `crew_agui_token_create` / `_revoke`). Replies are read defensively: an older crew server has none of these commands
 * (the cap is `agui` in `info.caps`). A token's secret is shown once, by `createToken`'s reply, and kept nowhere.
 */
import { dedupeBy } from "#lib/dedupe.ts";
import { hostCall } from "#lib/host.ts";

export type AguiScope = "read" | "act";

export interface AguiToken {
	id: string;
	name: string;
	/** The first characters of the token: what a list names it by. */
	prefix: string;
	scopes: AguiScope[];
	/** Crewmate ids, or `["*"]`. */
	crewmates: string[];
	trusted: boolean;
	/** The token is an app's: every request names the person it is for (#1317). */
	endUsers: boolean;
	/** One end user's open streams and run starts an hour, inside the token's (only on an end-users token). */
	endUserStreams?: number;
	endUserRuns?: number;
	createdAt: number;
	expiresAt?: number;
	lastUsed?: number;
	revoked: boolean;
}

export interface AguiListener {
	enabled: boolean;
	bind: string;
	port: number;
	/** The owner said the endpoint may listen on an address that is not this computer (it speaks plain HTTP). */
	allowRemote: boolean;
	running: boolean;
	addr?: string;
	error?: string;
}

export interface AguiEndpoint {
	listener: AguiListener;
	tokens: AguiToken[];
}

export interface AguiEngine {
	configured: boolean;
	url?: string;
	host?: string;
	/** The name of the crewmate secret sent as the credential. Never its value. */
	secret?: string;
	/** How the last run went: a short stable word (`ok`, `interrupt`, `unreachable`, `protocol`...). */
	status?: { at: number; ok: boolean; code: string };
}

const obj = (v: unknown): Record<string, unknown> =>
	v && typeof v === "object" ? (v as Record<string, unknown>) : {};
const str = (v: unknown): string | undefined => (typeof v === "string" && v !== "" ? v : undefined);
const num = (v: unknown): number | undefined => (typeof v === "number" ? v : undefined);

export function parseToken(v: unknown): AguiToken {
	const o = obj(v);
	const scopes = Array.isArray(o.scopes)
		? o.scopes.filter((s): s is AguiScope => s === "read" || s === "act")
		: [];
	return {
		id: str(o.id) ?? "",
		name: str(o.name) ?? "",
		prefix: str(o.prefix) ?? "",
		scopes,
		crewmates: Array.isArray(o.crewmates)
			? o.crewmates.filter((c): c is string => typeof c === "string")
			: [],
		trusted: o.trusted === true,
		endUsers: o.end_users === true,
		endUserStreams: num(o.end_user_streams),
		endUserRuns: num(o.end_user_runs),
		createdAt: num(o.created_at) ?? 0,
		expiresAt: num(o.expires_at),
		lastUsed: num(o.last_used),
		revoked: o.revoked === true,
	};
}

/** The `crew_agui_get` reply. */
export function parseEndpoint(r: unknown): AguiEndpoint {
	const o = obj(r);
	const l = obj(o.listener);
	return {
		listener: {
			enabled: l.enabled === true,
			bind: str(l.bind) ?? "127.0.0.1",
			port: num(l.port) ?? 4780,
			allowRemote: l.allow_remote === true,
			running: l.running === true,
			addr: str(l.addr),
			error: str(l.error),
		},
		tokens: Array.isArray(o.tokens)
			? dedupeBy(
					o.tokens.map(parseToken).filter((t) => t.id !== ""),
					(t) => t.id,
				)
			: [],
	};
}

/** The `crew_agui_engine_get` reply. */
export function parseEngine(r: unknown): AguiEngine {
	const o = obj(r);
	const s = obj(o.status);
	return {
		configured: o.configured === true,
		url: str(o.url),
		host: str(o.host),
		secret: str(obj(o.auth).secret),
		status: str(s.code) ? { at: num(s.at) ?? 0, ok: s.ok === true, code: str(s.code)! } : undefined,
	};
}

/** The tokens that still open something, newest first. */
export function liveTokens(tokens: AguiToken[]): AguiToken[] {
	return tokens.filter((t) => !t.revoked).sort((a, b) => b.createdAt - a.createdAt);
}

export async function loadEndpoint(hostKey: string): Promise<AguiEndpoint> {
	return parseEndpoint(await hostCall("crew_agui_get", { host: hostKey }));
}

/** Turn the endpoint on or off, or move it. Left-out fields stay as they are. */
export async function setListener(
	hostKey: string,
	patch: { enabled?: boolean; bind?: string; port?: number; allow_remote?: boolean },
): Promise<AguiEndpoint> {
	return parseEndpoint(await hostCall("crew_agui_set", { host: hostKey, ...patch }));
}

/** Mint a token; the reply's `secret` is the only time it is ever seen. */
export async function createToken(
	hostKey: string,
	args: {
		name: string;
		scopes: AguiScope[];
		crewmates: string[];
		trusted: boolean;
		/** An app's token (#1317): its requests are made for end users. */
		endUsers?: boolean;
	},
): Promise<{ token: AguiToken; secret: string }> {
	const { endUsers, ...rest } = args;
	const r = obj(
		await hostCall("crew_agui_token_create", {
			host: hostKey,
			...rest,
			...(endUsers ? { end_users: true } : {}),
		}),
	);
	return { token: parseToken(r.token), secret: str(r.secret) ?? "" };
}

export async function revokeToken(hostKey: string, id: string): Promise<boolean> {
	return obj(await hostCall("crew_agui_token_revoke", { host: hostKey, id })).revoked === true;
}

export async function loadEngine(hostKey: string, id: string): Promise<AguiEngine> {
	return parseEngine(await hostCall("crew_agui_engine_get", { host: hostKey, id }));
}

/** Point a crewmate at its agent. `secret` names a crewmate secret (`null` takes the credential off, `undefined` leaves it). */
export async function setEngine(
	hostKey: string,
	id: string,
	args: { url: string; secret?: string | null },
): Promise<AguiEngine> {
	const auth =
		args.secret === undefined
			? {}
			: {
					auth:
						args.secret === null ? null : { header: "Authorization", scheme: "Bearer", secret: args.secret },
				};
	return parseEngine(await hostCall("crew_agui_engine_set", { host: hostKey, id, url: args.url, ...auth }));
}

/** Make a crewmate run on a remote AG-UI agent: its engine becomes `agui` and its address is set. Its permission mode is
 *  left as it is: hostd cannot hold what the agent runs itself, which is why a task that is not the owner's waits for
 *  the crew's unattended-engine opt-in, whatever the mode says. */
export async function useAgent(
	hostKey: string,
	id: string,
	url: string,
	secret?: string,
): Promise<AguiEngine> {
	await hostCall("crewmate_update", { host: hostKey, id, engine: { kind: "agui" } });
	return setEngine(hostKey, id, { url, secret: secret || undefined });
}

/** Whether an address the endpoint is bound to is this computer: anything else needs `allow_remote` and an HTTPS proxy. */
export function isLoopback(bind: string): boolean {
	const b = bind.trim().toLowerCase();
	return b === "localhost" || b === "::1" || b === "[::1]" || /^127(\.\d{1,3}){3}$/.test(b);
}
