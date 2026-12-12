/**
 * The registry of one crew server as a screen holds it: read with `capability_list`, written with the commands the
 * owner's clients use, read again when hostd says it changed (`capability_changed`, `crew.capabilitiesRev`). The rules
 * (which entry a switch writes) are `capabilities.ts`.
 */
import { errText } from "#lib/api.ts";
import { hostCall } from "#lib/host.ts";
import {
	parseCapabilities,
	serverEdit,
	toolEdit,
	definitionOf,
	type CapabilityList,
	type Edit,
	type ServerForm,
} from "#lib/crew/capabilities.ts";

const hostArgs = (key: string): Record<string, unknown> => (key === "" ? {} : { host: key });

export class CapabilitiesState {
	list = $state<CapabilityList | null>(null);
	loading = $state(false);
	/** The last failure, in words a person can read; empty when the last call worked. */
	error = $state("");
	/** Reads of overlapping loads: only the newest answers. */
	#seq = 0;

	constructor(
		private hostKey: string,
		/** The crewmate this state is about; `null` for the server's own page (every definition, the crew's grants). */
		private crewmateId: string | null,
	) {}

	async load(): Promise<void> {
		const seq = ++this.#seq;
		this.loading = true;
		try {
			const raw = await hostCall<unknown>("capability_list", {
				...hostArgs(this.hostKey),
				...(this.crewmateId ? { crewmate: this.crewmateId } : {}),
			});
			if (seq === this.#seq) {
				this.list = parseCapabilities(raw);
				this.error = "";
			}
		} catch (e) {
			if (seq === this.#seq) this.error = errText(e);
		} finally {
			if (seq === this.#seq) this.loading = false;
		}
	}

	/** Apply a switch to the crewmate's own grants. Returns false (and says why in `error`) when hostd refused. */
	async edit(edit: Edit): Promise<boolean> {
		if (!this.crewmateId) return false;
		return this.#run(() =>
			hostCall("crewmate_capability_set", {
				...hostArgs(this.hostKey),
				id: this.crewmateId,
				set: edit.set,
				remove: edit.remove,
			}),
		);
	}

	setTool(tool: string, on: boolean): Promise<boolean> {
		return this.edit(toolEdit(tool, on));
	}

	setServer(server: string, on: boolean): Promise<boolean> {
		return this.edit(serverEdit(server, on));
	}

	/** Give a server to, or take it from, every crewmate (the crew's grants: the owner's, on the computer). */
	setServerForCrew(server: string, on: boolean): Promise<boolean> {
		const e = serverEdit(server, on);
		// The crew's file only ever holds the allow: taking it back is removing it, never a deny for everyone.
		const edit: Edit = on ? { set: e.set.slice(0, 1), remove: [] } : { set: [], remove: [`allow:${server}`] };
		return this.#run(() =>
			hostCall("capability_set", {
				...hostArgs(this.hostKey),
				scope: "crew",
				set: edit.set,
				remove: edit.remove,
			}),
		);
	}

	saveServer(form: ServerForm): Promise<boolean> {
		return this.#run(() =>
			hostCall("capability_server_set", { ...hostArgs(this.hostKey), definition: definitionOf(form) }),
		);
	}

	deleteServer(name: string): Promise<boolean> {
		return this.#run(() => hostCall("capability_server_delete", { ...hostArgs(this.hostKey), name }));
	}

	async #run(call: () => Promise<unknown>): Promise<boolean> {
		try {
			await call();
			this.error = "";
			await this.load();
			return true;
		} catch (e) {
			this.error = errText(e);
			return false;
		}
	}
}
