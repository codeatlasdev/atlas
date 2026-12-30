/**
 * The phones paired with one crew server (`mobile_devices` on that server's hostd), for its Devices block: the list,
 * the pairing of a new phone (QR and one-time code, the phone shows up by itself), replacing one phone with another and
 * signing out every phone. The computers of the list come from the desktop's registry, not from here.
 *
 * A server that does not answer keeps the last list it gave, marked with when that was: never an empty list.
 */
import { errText } from "#lib/api.ts";
import { hostCall } from "#lib/host.ts";
import { m } from "#lib/i18n/m.ts";
import { deviceTitle, secondsLeft, type Device, type PairStart } from "#lib/settings/mobile.ts";
import { inherits, livePhones, newcomer, parseDevices } from "./devices.ts";

export type DevicesEvent =
	| { kind: "paired"; title: string }
	| { kind: "replaced"; title: string; old: string }
	| { kind: "error"; message: string };

export class CrewDevices {
	/** Everything `mobile_devices` listed at `readAt`, revoked entries included. */
	all = $state<Device[]>([]);
	loaded = $state(false);
	/** Unix ms of the last read that worked: "Last known · …" when a later one failed. */
	readAt = $state<number | null>(null);
	/** Why the last read failed; cleared by the next one that works. */
	error = $state<string | null>(null);
	pairing = $state<{ p: PairStart; at: number } | null>(null);
	starting = $state(false);
	startError = $state<string | null>(null);
	/** The phone being replaced: the next one that pairs takes its place. */
	replacing = $state<Device | null>(null);
	/** The name of the phone that paired through the last code. */
	justPaired = $state<string | null>(null);
	/** Too many wrong tries ended the code on screen. */
	ended = $state(false);

	constructor(
		readonly hostKey: string,
		private readonly onEvent: (e: DevicesEvent) => void,
	) {}

	readonly phones = $derived(livePhones(this.all));
	/** The list on screen is an old one: the server did not answer the last read. */
	readonly stale = $derived(this.loaded && this.error !== null && this.readAt !== null);

	/** Seconds left on the live code, 0 when there is none. */
	left(now: number): number {
		return this.pairing ? secondsLeft(this.pairing.p, this.pairing.at, now) : 0;
	}

	/** A code of the pairing on screen can still be used: the short one outlives the long one. */
	alive(now: number): boolean {
		const p = this.pairing;
		if (!p) return false;
		return this.left(now) > 0 || now - p.at < (p.p.short_expires_in_s ?? 0) * 1000;
	}

	/** Read the list; a phone that was not there and is now ends the pairing in progress. */
	async load() {
		try {
			const before = new Set(this.phones.map((d) => d.node_id));
			const reply = await hostCall<{ devices?: Device[] }>("mobile_devices", { host: this.hostKey });
			// A reply with no list (a server too old, or answering something else) is a failed read, never "no phones".
			if (!Array.isArray(reply?.devices)) throw m.crew_access_bad_list();
			const next = parseDevices(reply.devices);
			const gained = this.loaded && this.pairing ? newcomer(before, next) : undefined;
			this.all = next;
			this.error = null;
			this.readAt = Date.now();
			if (gained) await this.#paired(gained);
		} catch (e) {
			this.error = errText(e);
		} finally {
			this.loaded = true;
		}
	}

	/** Start a code; with `replacing`, the phone that uses it takes that phone's place. */
	async startPair(replacing: Device | null = null) {
		this.starting = true;
		this.startError = null;
		this.justPaired = null;
		this.ended = false;
		this.replacing = replacing;
		try {
			this.pairing = {
				p: await hostCall<PairStart>("mobile_pair_start", { host: this.hostKey }),
				at: Date.now(),
			};
		} catch (e) {
			this.pairing = null;
			this.startError = errText(e);
		} finally {
			this.starting = false;
		}
	}

	/** The dialog was closed: no code is live and nothing is being replaced. */
	stopPair() {
		this.pairing = null;
		this.replacing = null;
		this.startError = null;
		this.justPaired = null;
		this.ended = false;
	}

	/** hostd ended the code: what was being replaced is still to be replaced by the next one. */
	codeEnded() {
		if (!this.pairing) return;
		this.pairing = null;
		this.ended = true;
	}

	async #paired(nu: Device) {
		const old = this.replacing;
		this.pairing = null;
		this.replacing = null;
		this.justPaired = deviceTitle(nu);
		if (!old) {
			this.onEvent({ kind: "paired", title: this.justPaired });
			return;
		}
		// Name and permissions first, the old phone last: a failure leaves both phones, never none.
		const keep = inherits(old);
		try {
			if (keep.name)
				await hostCall("mobile_rename", { host: this.hostKey, node_id: nu.node_id, name: keep.name });
			await hostCall("mobile_set_scopes", { host: this.hostKey, node_id: nu.node_id, scopes: keep.scopes });
			await hostCall("mobile_revoke", { host: this.hostKey, node_id: old.node_id });
			this.onEvent({ kind: "replaced", title: keep.name ?? deviceTitle(nu), old: deviceTitle(old) });
		} catch (e) {
			this.onEvent({ kind: "error", message: errText(e) });
		}
		await this.load();
	}

	/** Remove every phone of this server. Returns how many could not be removed. Computers are not touched. */
	async signOutAll(): Promise<{ count: number; failed: number }> {
		const targets = this.phones;
		const results = await Promise.allSettled(
			targets.map((d) => hostCall("mobile_revoke", { host: this.hostKey, node_id: d.node_id })),
		);
		await this.load();
		return { count: targets.length, failed: results.filter((r) => r.status === "rejected").length };
	}
}
