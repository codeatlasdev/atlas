/**
 * The desktop's side of presence (#1316): the chat that is open says so to hostd (`crew_presence_set`), repeats it while it is
 * open, says "typing" as the person types, and says nothing at all when it closes; what hostd pushes about the other people of
 * a chat is kept by crewmate. Nothing is sent to a server that has one person, or one whose hostd has no presence.
 */
import { clock } from "#lib/clock.svelte.ts";
import { hostCall } from "#lib/host.ts";
import { isUnknownCommand } from "#lib/crew/voice/status.svelte.ts";
import { HEARTBEAT_MS, TYPING_EVERY_MS, TYPING_HOLD_MS, parseHere, type Here } from "./presence.ts";

class RoomPresence {
	/** Who is in the chat of each crewmate, as hostd last said (the people of every chat on every server this desktop reads). */
	rooms = $state<Record<string, Here[]>>({});
	/** Servers whose hostd has no presence: never asked again. */
	#none = new Set<string>();
	#open: { hostKey: string; crewmateId: string } | null = null;
	/** Stops the heartbeat. It rides the app's clock, so a window left behind stops saying it is here and hostd lets it go. */
	#beat: (() => void) | undefined;
	#lastTyping = 0;

	/** A `crew_presence` push. */
	set(crewmateId: string, people: Here[]) {
		const next = { ...this.rooms };
		if (people.length) next[crewmateId] = people;
		else delete next[crewmateId];
		this.rooms = next;
	}

	/** The chat of `crewmateId` on `hostKey` is open: tell hostd now and every few seconds. Returns what ends it. */
	open(hostKey: string, crewmateId: string): () => void {
		this.close();
		if (this.#none.has(hostKey)) return () => {};
		this.#open = { hostKey, crewmateId };
		this.#lastTyping = 0;
		void this.#say(false);
		const mine = this.#open;
		return () => {
			if (this.#open === mine) this.close();
		};
	}

	/** Said by a keystroke: hostd shows "typing" for a few seconds, so it is repeated while the person goes on. */
	typing() {
		const now = Date.now();
		if (!this.#open || now - this.#lastTyping < TYPING_EVERY_MS) return;
		this.#lastTyping = now;
		void this.#say(true);
	}

	/** The message left the box (or it was emptied): typing is over now, not in a few seconds. */
	stoppedTyping() {
		if (!this.#open || this.#lastTyping === 0) return;
		this.#lastTyping = 0;
		void this.#say(false);
	}

	close() {
		this.#beat?.();
		this.#beat = undefined;
		const was = this.#open;
		this.#open = null;
		if (was) void this.#leave(was);
	}

	async #leave(at: { hostKey: string; crewmateId: string }) {
		try {
			await hostCall("crew_presence_set", { ...(at.hostKey ? { host: at.hostKey } : {}), crewmate_id: null });
		} catch {
			// hostd drops a client that went away on its own.
		}
	}

	async #say(typing: boolean) {
		const at = this.#open;
		if (!at) return;
		try {
			const r = await hostCall<{ people?: unknown; heartbeat_s?: unknown }>("crew_presence_set", {
				...(at.hostKey ? { host: at.hostKey } : {}),
				crewmate_id: at.crewmateId,
				typing,
			});
			if (this.#open !== at) return;
			this.set(at.crewmateId, parseHere(r?.people));
			if (this.#beat === undefined) {
				const every =
					typeof r?.heartbeat_s === "number" && r.heartbeat_s > 0 ? r.heartbeat_s * 1000 : HEARTBEAT_MS;
				// A heartbeat in the middle of typing must not end it.
				this.#beat = clock.every(
					every,
					() => void this.#say(this.#lastTyping > 0 && Date.now() - this.#lastTyping < TYPING_HOLD_MS),
				);
			}
		} catch (e) {
			// A server that does not answer is not an error to show: presence is a courtesy.
			if (isUnknownCommand(e, "crew_presence_set")) this.#none.add(at.hostKey);
		}
	}
}

export const roomPresence = new RoomPresence();
