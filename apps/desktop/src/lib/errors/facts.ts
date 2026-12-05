/**
 * What the person was looking at when something broke: the screen and an open guided tour or setup, as short facts a
 * report carries (`Screen: crew`, `Tour: step 3 of 7 (panel-kpis)`). The owner of each piece of state registers a
 * reader once; the error path reads them all when it builds a report. A reader that throws or answers nothing is
 * skipped: the screen that asks is already showing because something broke.
 */
import { scrub } from "./report.ts";

const MAX_FACT = 120;

const readers = new Map<string, () => string | undefined>();

/** Register `read` under `name` (a later registration of the same name replaces it). Returns the function that removes it. */
export function registerFact(name: string, read: () => string | undefined): () => void {
	readers.set(name, read);
	return () => {
		if (readers.get(name) === read) readers.delete(name);
	};
}

/** Every registered fact that has something to say right now, scrubbed and bounded. */
export function readFacts(): Record<string, string> {
	const out: Record<string, string> = {};
	for (const [name, read] of readers) {
		try {
			const v = read();
			if (v) out[name] = scrub(v).slice(0, MAX_FACT);
		} catch {
			/* a reader that cannot answer is left out */
		}
	}
	return out;
}
