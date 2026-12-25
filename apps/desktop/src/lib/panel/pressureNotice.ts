import { invoke } from "@tauri-apps/api/core";
import { toast } from "@codeatlasdev/ui";
import { m } from "#lib/i18n/m.ts";
import { machine } from "./machine.svelte.ts";
import { pressureWarning, type PressureEvent, type PressureSettings } from "./pressure.ts";

/** Says what `atlas hostd` says about memory pressure: one warning when it starts, one quiet note when it is over. */
export class PressureNotice {
	/** The start of the current episode was said. */
	private warned = false;
	/** Its toast, which stays until the person or the end of the episode takes it down. */
	private toastId: string | undefined;

	handle(e: PressureEvent, settings: PressureSettings, focused: boolean) {
		const w = pressureWarning(e, settings, { focused, warned: this.warned });
		this.warned = e.state === "started" && !!w;
		// Whatever the settings say by now: "running out of memory" must not outlive the episode.
		if (e.state === "over" && this.toastId) toast.remove(this.toastId);
		if (!w) return;
		const show = { label: m.panel_pressure_show(), onClick: () => machine.show() };
		// A system banner has no click to hear on the desktop: the toast is where Show lives, on return too.
		if (e.state === "started")
			this.toastId = toast.warning(w.title, { description: w.body, sticky: true, action: show });
		else toast.success(w.title);
		if (w.banner)
			void invoke("agent_notify", { title: w.title, body: w.body, sound: w.sound }).catch(() => {});
	}
}
