/**
 * The shared Rust toolchain of one crew server on its settings page. The status is hostd's (`crew_toolchain_status`: no
 * ssh, every client can read it); installing runs `atlas crew toolchain sync` with the ADMIN ssh address, like the
 * capture browsers (`sudo` creates the folder, the rest runs as the crew user), streamed into `log`. The address starts
 * from the registry's, which the browsers row keeps.
 */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { errText } from "#lib/api.ts";
import { hostCall } from "#lib/host.ts";
import { addressText } from "#lib/crew/browsers.ts";
import { needsSudoPassword } from "#lib/crew/onboarding/installProgress.ts";
import type { AdminAddress } from "#lib/crew.ts";
import { parseSSHTarget } from "#lib/crew/sshTarget.ts";
import { parseToolchainStatus, type Pin, type ToolchainStatus } from "./wire.ts";

type InstallLineEvent = { line: string; is_err: boolean };

/** Lines of the install log kept on screen. */
const LOG_LINES = 200;

/** One pin by what it asks for: two pins can share a channel and differ in components or targets. */
export const pinKey = (p: Pin): string => `${p.channel}\u0000${p.components.join()}\u0000${p.targets.join()}`;

export class CrewToolchain {
	/** `undefined` until asked; `null`: this server cannot say (an older hostd, or not reachable). */
	status = $state<ToolchainStatus | null | undefined>(undefined);
	address = $state("");
	installing = $state(false);
	/** The pin being installed (`pinKey`), so only its button shows the spinner. */
	installingPin = $state("");
	log = $state<string[]>([]);
	installError = $state("");
	needsPassword = $state(false);
	password = $state("");

	constructor(
		private readonly hostKey: string,
		private readonly admin: () => AdminAddress | undefined,
	) {
		this.address = addressText(admin());
	}

	readonly parsed = $derived(parseSSHTarget(this.address));

	/** Ask hostd. */
	async load(): Promise<void> {
		try {
			this.status = parseToolchainStatus(
				await hostCall("crew_toolchain_status", this.hostKey ? { host: this.hostKey } : {}),
			);
		} catch {
			this.status = null;
		}
	}

	canInstall(): boolean {
		return this.parsed.ok && !this.installing;
	}

	/** Install what `pin` names, streaming the CLI's output into `log`, then read the status again. */
	async install(pin: Pin): Promise<void> {
		const p = this.parsed;
		if (!p.ok || this.installing) return;
		this.installing = true;
		this.installingPin = pinKey(pin);
		this.installError = "";
		this.log = [];
		const unlisten = await listen<InstallLineEvent>("crew://install-line", (e) => {
			const line = e.payload.line.replace(/^step: \w+$/, "").trimEnd();
			if (line) this.log = [...this.log, line].slice(-LOG_LINES);
		});
		try {
			const identity = this.admin()?.identity;
			await invoke("crew_toolchain_sync", {
				target: p.target,
				port: p.port !== 22 ? p.port : null,
				...(identity ? { identity } : {}),
				...(this.needsPassword && this.password ? { sudoPassword: this.password } : {}),
				channel: pin.channel,
				components: pin.components,
				targets: pin.targets,
			});
			this.password = "";
			this.needsPassword = false;
		} catch (e) {
			const err = errText(e);
			this.installError = err;
			this.needsPassword = needsSudoPassword(err);
		} finally {
			unlisten();
			this.installing = false;
			this.installingPin = "";
		}
		if (!this.installError) await this.load();
	}
}
