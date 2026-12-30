/** A code of hostd that ended by itself (`pairing_ended` on `host://event`): too many wrong tries. */
import { listen } from "@tauri-apps/api/event";

interface Ended {
	ev?: string;
	/** `pair`: a phone, or a device of a crew server. A computer's own share is told apart by the shell. */
	kind?: string;
	reason?: string;
	/** The routing key of the hostd whose code it was (`local`: this computer), named by the shell. */
	host?: string;
}

/** `run` when the code shown for `host` (none: this computer) ended. Returns the stop. */
export function onPairingEnded(host: string | undefined, run: () => void): () => void {
	const off = listen<Ended>("host://event", ({ payload: p }) => {
		if (p.ev !== "pairing_ended" || p.kind !== "pair" || p.reason !== "tries") return;
		if ((p.host ?? "local") === (host || "local")) run();
	});
	return () => void off.then((u) => u());
}
