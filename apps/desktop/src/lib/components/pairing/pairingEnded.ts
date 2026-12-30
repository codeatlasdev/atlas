/** A code of hostd that ended by itself (`pairing_ended` on `host://event`): too many wrong tries. */
import { listen } from "@tauri-apps/api/event";

interface Ended {
	ev?: string;
	/** `pair`: a phone, or a device of a crew server. A computer's own share is told apart by the shell. */
	kind?: string;
	reason?: string;
	/** The routing key, when the shell says it: a push of hostd may name none. */
	host?: string;
}

/** `run` when the code shown for `host` (none: this computer) ended. Returns the stop. */
export function onPairingEnded(host: string | undefined, run: () => void): () => void {
	const off = listen<Ended>("host://event", ({ payload: p }) => {
		if (p.ev === "pairing_ended" && p.kind === "pair" && p.reason === "tries" && (!p.host || p.host === host))
			run();
	});
	return () => void off.then((u) => u());
}
