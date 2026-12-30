import { m } from "#lib/i18n/m.ts";
import { confirmDialog } from "#lib/stores/ask.svelte.ts";
import { restartHost } from "#lib/stores/hostStatus.svelte.ts";

/** Restarts the terminal host after asking: every terminal ends, and the app connects to a new host. */
export async function askRestartHost() {
	const ok = await confirmDialog(m.settings_terminal_tab_restart_host_title(), {
		description: m.settings_terminal_tab_restart_host_body(),
		confirmLabel: m.settings_host_action_restart(),
		destructive: true,
	});
	if (ok) await restartHost();
}
