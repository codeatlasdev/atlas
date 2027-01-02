/**
 * The computers of this person, as the desktop shell knows them: state only, so little of it loads at startup.
 * `load` in `actions.ts` reads them. Somebody who typed the code of this one is `requests[0]` until answered.
 */
import type { Remembered } from "./runOn.ts";
import type { AccessRequest, Computer } from "./types.ts";

class Computers {
	list = $state.raw<Computer[]>([]);
	/** The first read is done: before it, nothing says "only this computer". */
	ready = $state(false);
	error = $state<string>();
	/** The read was refused because the terminal host still running is older than the app. */
	hostOld = $state(false);
	requests = $state<AccessRequest[]>([]);
	/** What was chosen before, per project. */
	remembered = $state<Remembered>();
	/**
	 * The one "Add project" dialog: where the project is (not said: it asks), and the project it is a copy of.
	 */
	addThere = $state<{ computer?: string; from: string | undefined; clone?: boolean } | null>(null);

	/** The others: with none there is nothing to say about where things are. */
	get several() {
		return this.list.length > 1;
	}

	/** The computer of `id`, when it is not this one: what a label names. */
	elsewhere(id: string | null | undefined): Computer | undefined {
		return this.list.find((c) => c.id === id && !c.here);
	}
}

export const computers = new Computers();
