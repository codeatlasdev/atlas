/**
 * Crew servers this computer joined over iroh (`crates/atlas-desktop/src/crew_iroh.rs`): the routing key, what a
 * paired device may do (its scopes), what a person pastes to join and what a failed join means. Pure: no Svelte, no
 * Tauri, bun-testable. The scopes are hostd's (`atlas_host::mobile::Scope`); hostd decides, this only says so before
 * the request goes out.
 */
import { m } from "#lib/i18n/m.ts";

/** How this computer reaches a crew server (`transport` of an entry of `crew-servers.json`). */
export type Transport = "ssh" | "iroh";

/** What a paired device may be granted (`Scope`, snake_case as hostd writes it). */
export type DeviceScope = "read" | "act" | "approve" | "term_read" | "term_write";

/** The record a server holds for this device (`crew://device`, `crew_servers_device`). */
export interface DeviceRecord {
	scopes: string[];
	name?: string;
	kind?: string;
}

/** The routing key of a registry entry: `ssh:<host>`, or `iroh:<node id>` (the entry's `host` is the node id). */
export function serverKey(h: { host: string; transport?: Transport }): string {
	return `${h.transport === "iroh" ? "iroh" : "ssh"}:${h.host}`;
}

/** The registry `host` of a routing key. */
export function hostOfKey(key: string): string {
	return key.replace(/^(ssh|iroh):/, "");
}

export function transportOf(key: string): Transport {
	return key.startsWith("iroh:") ? "iroh" : "ssh";
}

/**
 * Whether the device holds `scope`. A server reached over ssh (the owner) and a server whose record is not read yet are
 * not limited here: hostd refuses a request that is out of scope, and the answer says which scope.
 */
export function holds(device: DeviceRecord | undefined, scope: DeviceScope): boolean {
	return device === undefined || device.scopes.includes(scope);
}

/** `making changes`, `viewing`…: the scope as a sentence says it. */
export function scopeWords(scope: string): string {
	switch (scope) {
		case "read":
			return m.crew_join_scope_read();
		case "act":
			return m.crew_join_scope_act();
		case "approve":
			return m.crew_join_scope_approve();
		case "term_read":
			return m.crew_join_scope_term_read();
		case "term_write":
			return m.crew_join_scope_term_write();
		default:
			return scope;
	}
}

/** The reason an action the device is not granted is off: names what is missing and who can grant it. */
export function missingScopeReason(scope: DeviceScope): string {
	return m.crew_join_scope_missing({ scope: scopeWords(scope) });
}

/** What the join field holds: a pairing link, six digits (which need the server's id too), nothing, or something else. */
export type InputKind = "empty" | "link" | "code" | "invite_code" | "other";

export function inputKind(text: string): InputKind {
	const t = text.trim();
	if (t === "") return "empty";
	if (t.includes("://")) return "link";
	if (/^\d{3}\s?\d{3}$/.test(t)) return "code";
	// An invite's code (`ABCD-EFGH-JKMN-PQRS`): 16 letters and digits, the way a person says it. It needs the server's id too.
	if (/^[0-9a-z]{4}([\s-]?[0-9a-z]{4}){3}$/i.test(t)) return "invite_code";
	return "other";
}

/** Rust `DialKind`, snake_case as serialized. */
export type JoinKind =
	| "bad_link"
	| "unreachable"
	| "bad_code"
	| "code_expired"
	| "removed"
	| "not_crew"
	| "invite_invalid"
	| "invite_expired"
	| "invite_used"
	| "invite_revoked"
	| "invite_locked"
	| "invite_github"
	| "invite_newer"
	| "other";

/** Rust `DialError`: `kind` for the screen, `detail` what the transport or the server said. */
export interface JoinError {
	kind: JoinKind;
	detail: string;
	/** What the server's coded refusal carried (`crew.invite.expired`: `server`, `owner`). */
	args?: Record<string, unknown>;
}

/** Whatever a rejected `invoke` carried: the Rust object, a plain string, or an `Error`. */
export function parseJoinError(e: unknown): JoinError {
	if (e && typeof e === "object" && "kind" in e && typeof (e as { kind: unknown }).kind === "string") {
		const o = e as { kind: string; detail?: unknown; args?: unknown };
		const args = o.args && typeof o.args === "object" ? (o.args as Record<string, unknown>) : undefined;
		return { kind: o.kind as JoinKind, detail: typeof o.detail === "string" ? o.detail : "", args };
	}
	return { kind: "other", detail: e instanceof Error ? e.message : String(e) };
}

/** The words of a failed join: what happened, what to do, and whether trying again as it is can work. */
export interface JoinFailure {
	title: string;
	body: string;
	detail: string;
	retry: boolean;
}

/**
 * `typed` is what the field held: a refused pairing is worded by it. A link that is refused is wrong, used or past its
 * two minutes, and the person asks for a new link; six digits that are refused are mistyped (five wrong tries cancel).
 */
export function describeJoinError(err: JoinError, typed: InputKind = "code"): JoinFailure {
	const detail = err.detail;
	if (typed === "link" && (err.kind === "bad_code" || err.kind === "code_expired")) {
		return {
			title: m.crew_join_error_link_title(),
			body: m.crew_join_error_link_body(),
			detail,
			retry: false,
		};
	}
	switch (err.kind) {
		case "bad_link":
			return {
				title: m.crew_join_error_bad_link_title(),
				body: m.crew_join_error_bad_link_body(),
				detail,
				retry: false,
			};
		case "bad_code":
			return {
				title: m.crew_join_error_bad_code_title(),
				body: m.crew_join_error_bad_code_body(),
				detail,
				retry: false,
			};
		case "code_expired":
			return {
				title: m.crew_join_error_expired_title(),
				body: m.crew_join_error_expired_body(),
				detail,
				retry: false,
			};
		case "unreachable":
			return {
				title: m.crew_join_error_unreachable_title(),
				body: m.crew_join_error_unreachable_body(),
				detail,
				retry: true,
			};
		case "not_crew":
			return {
				title: m.crew_join_error_not_crew_title(),
				body: m.crew_join_error_not_crew_body(),
				detail,
				retry: false,
			};
		default:
			return {
				title: m.crew_join_error_other_title(),
				body: m.crew_join_error_other_body(),
				detail,
				retry: true,
			};
	}
}
