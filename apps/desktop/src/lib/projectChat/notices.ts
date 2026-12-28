/**
 * Owns: when a project conversation has news for a person who is elsewhere: it finished, it asks, or it needs a
 * decision. Each once. What was already so when the record was first read is not news. Pure.
 */
type NoticeKind = "finished" | "asks" | "decision";
interface Notice {
	kind: NoticeKind;
	said: string;
}

interface Now {
	synced: boolean;
	running: boolean;
	asks: { id: string; kind: "approval" | "question"; title?: string; tool: string }[];
	/** A message waits for the folder to be trusted. */
	trust: boolean;
	/** How the newest turn stands, and what it last said. */
	phase: string | undefined;
	said: string;
}

export function noticeTracker(): (now: Now) => Notice[] {
	const seen = new Set<string>();
	let running: boolean | undefined;
	let trusted = true;
	return (now) => {
		if (!now.synced) return [];
		const first = running === undefined;
		const out: Notice[] = [];
		for (const ask of now.asks) {
			if (seen.has(ask.id)) continue;
			seen.add(ask.id);
			out.push(
				ask.kind === "question"
					? { kind: "asks", said: ask.title ?? "" }
					: { kind: "decision", said: ask.title ?? ask.tool },
			);
		}
		if (now.trust && trusted) out.push({ kind: "decision", said: "" });
		trusted = !now.trust;
		// A turn the person stopped is not news to them.
		if (running && !now.running && !now.asks.length && now.phase !== "cancelled")
			out.push({ kind: "finished", said: now.said });
		running = now.running;
		return first ? [] : out;
	};
}
