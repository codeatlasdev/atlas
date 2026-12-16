/**
 * The live moments of crewmates, shared by every face of one crewmate (its sidebar row, its chat header): a message
 * was sent (a nod), a task ended well (a celebration), a task failed (a sheepish face). One source per crewmate, so
 * the faces react at the same moment. Counters, not flags: a face plays a reaction when its counter moves and ignores
 * the value it mounted with.
 */
import { clock } from "#lib/clock.svelte.ts";
import type { Crewmate } from "#lib/crew.ts";
import { crewmateKey } from "#lib/crew/crewmateKey.ts";
import { reactionTo, SHEEPISH_MS } from "#lib/crew/life.ts";

const KEY = "atlas.crewCelebrations";

/** The saved switch: on unless it was turned off. Never depends on the UI language. */
export function readCelebrations(store: Pick<Storage, "getItem"> | undefined): boolean {
	try {
		return store?.getItem(KEY) !== "off";
	} catch {
		return true;
	}
}

const watching = () => typeof document !== "undefined" && !document.hidden && !clock.resting;

class CrewLife {
	/** The Celebrations switch of the desktop crew settings (per computer, default on). */
	celebrations = $state(readCelebrations(typeof localStorage === "undefined" ? undefined : localStorage));
	private acks = $state<Record<string, number>>({});
	private cheers = $state<Record<string, number>>({});
	private sheepish = $state<Record<string, true>>({});
	private timers = new Map<string, ReturnType<typeof setTimeout>>();

	setCelebrations(on: boolean): void {
		this.celebrations = on;
		try {
			localStorage.setItem(KEY, on ? "on" : "off");
		} catch {
			/* storage full */
		}
	}

	/** How many messages were sent to the crewmate; the faces nod when it moves. */
	ackOf(key: string): number {
		return this.acks[key] ?? 0;
	}

	/** How many tasks of the crewmate ended well in front of the app; the faces celebrate when it moves. */
	cheerOf(key: string): number {
		return this.cheers[key] ?? 0;
	}

	/** A task of the crewmate failed a moment ago and the person has not acted since. */
	sheepishOf(key: string): boolean {
		return this.sheepish[key] === true;
	}

	/** The person sent a message: the faces nod, and a sheepish crewmate is forgiven. */
	ack(key: string): void {
		this.acks[key] = this.ackOf(key) + 1;
		this.forgive(key);
	}

	/**
	 * A server's crewmates changed from `before` to `after`: play what a task that ended meanwhile calls for. Silent
	 * for crewmates `before` did not hold (the list arriving) and when `before` is not a live baseline.
	 */
	observe(hostKey: string, before: readonly Crewmate[], after: readonly Crewmate[], live = watching()): void {
		for (const c of after) {
			const key = crewmateKey(hostKey, c.id);
			const reaction = reactionTo(
				before.find((b) => b.id === c.id),
				c,
				{ watching: live, celebrations: this.celebrations },
			);
			if (reaction === "celebrate") this.cheers[key] = this.cheerOf(key) + 1;
			else if (reaction === "sheepish") this.shame(key);
		}
	}

	private shame(key: string): void {
		clearTimeout(this.timers.get(key));
		this.sheepish[key] = true;
		this.timers.set(
			key,
			setTimeout(() => this.forgive(key), SHEEPISH_MS),
		);
	}

	private forgive(key: string): void {
		clearTimeout(this.timers.get(key));
		this.timers.delete(key);
		delete this.sheepish[key];
	}
}

export const crewLife = new CrewLife();
