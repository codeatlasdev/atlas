/**
 * What each crew server says about dictation (`crew_voice_status`), loaded when a crewmate is selected and when the
 * settings page opens. A server that predates dictation rejects the command as unknown: its entry is `null`
 * ("unsupported"), so the composer shows the microphone off with the reason instead of guessing. Any other failure (the
 * server is offline, the call timed out) is not that: it is kept in `errors` with its reason, the last status stays,
 * and the screen offers a retry.
 */
import { errText } from "#lib/api.ts";
import { hostCall } from "#lib/host.ts";
import { parseVoiceStatus, type VoiceStatus } from "./wire.ts";

/** hostd rejects a command its build does not have with serde's `unknown variant` (an older server). */
export function isUnknownCommand(err: unknown, cmd: string): boolean {
	const text = err instanceof Error ? err.message : typeof err === "string" ? err : "";
	return text.includes(`unknown variant \`${cmd}\``);
}

const route = (hostKey: string) => (hostKey ? { host: hostKey } : {});

class VoiceStatusStore {
	/** Last status per host key ("" is this computer). `null`: the server cannot do dictation (or did not answer). */
	byHost = $state<Record<string, VoiceStatus | null>>({});
	/** Hosts whose first answer has arrived (a `null` entry then means "unsupported", not "not asked yet"). */
	loaded = $state<Record<string, true>>({});
	/** Why the last read of a host failed, when it did and the host is not simply older. */
	errors = $state<Record<string, string>>({});

	of(hostKey: string): VoiceStatus | null {
		return this.byHost[hostKey] ?? null;
	}

	async load(hostKey: string): Promise<void> {
		try {
			const next = parseVoiceStatus(await hostCall("crew_voice_status", route(hostKey)));
			this.byHost = { ...this.byHost, [hostKey]: next };
			this.loaded = { ...this.loaded, [hostKey]: true };
			const { [hostKey]: _gone, ...rest } = this.errors;
			this.errors = rest;
		} catch (e) {
			if (isUnknownCommand(e, "crew_voice_status")) {
				this.byHost = { ...this.byHost, [hostKey]: null };
				this.loaded = { ...this.loaded, [hostKey]: true };
				const { [hostKey]: _gone, ...rest } = this.errors;
				this.errors = rest;
			} else {
				this.errors = { ...this.errors, [hostKey]: errText(e) };
			}
		}
	}

	/** The owner's `crew_voice_set`; the reply is the new status. A refusal (not the owner) is thrown, coded. */
	async set(hostKey: string, patch: { enabled?: boolean }): Promise<void> {
		const r = await hostCall("crew_voice_set", { ...route(hostKey), ...patch });
		this.byHost = { ...this.byHost, [hostKey]: parseVoiceStatus(r) };
	}
}

export const voiceStatus = new VoiceStatusStore();
