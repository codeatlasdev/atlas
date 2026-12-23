import { m } from "#lib/i18n/m.ts";
import { confirmDialog } from "#lib/stores/ask.svelte.ts";

/** Restarting a running service interrupts it: ask first and name it (the card's R and ⇧⌘R). */
export const confirmRestart = (name: string) =>
	confirmDialog(m.panel_service_grid_restart_title({ name }), {
		description: m.panel_service_grid_restart_description(),
		confirmLabel: m.panel_service_grid_restart(),
	});
