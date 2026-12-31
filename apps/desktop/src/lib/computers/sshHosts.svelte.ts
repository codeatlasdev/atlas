/**
 * The SSH hosts a person saved: read once for the page, shared by the cards of the machines they are and by the list of
 * the ones that are nothing else.
 */
import { toast } from "@codeatlasdev/ui";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { api, errText } from "#lib/api.ts";
import { dedupeBy } from "#lib/dedupe.ts";
import { m } from "#lib/i18n/m.ts";
import { confirmDialog } from "#lib/stores/ask.svelte.ts";
import { store } from "#lib/stores/projects.svelte.ts";

export const ssh = $state({
	saved: [] as string[],
	status: {} as Record<string, string>,
	/** What the last connection test of a host said. */
	tests: {} as Record<string, string>,
	error: null as string | null,
});

async function savedHosts(): Promise<string[]> {
	const s = await api.settings();
	return Array.isArray(s.sshHosts) ? dedupeBy((s.sshHosts as { alias: string }[]).map((h) => h.alias)) : [];
}

export async function loadHosts() {
	try {
		ssh.saved = await savedHosts();
		ssh.status = await invoke<Record<string, string>>("ssh_status");
		ssh.error = null;
	} catch (e) {
		ssh.error = errText(e);
	}
}

/** Follows the state of the connections until the returned function is called. */
export function followHosts(): () => void {
	const off = listen<{ alias: string; status: string }>(
		"remote://status",
		(e) => (ssh.status[e.payload.alias] = e.payload.status),
	);
	return () => void off.then((u) => u());
}

export async function testHost(alias: string) {
	ssh.tests[alias] = "…";
	try {
		const r = await invoke<{ home: string; arch: string; os: string; atlas: string | null }>("ssh_test", {
			alias,
		});
		ssh.tests[alias] = r.atlas
			? m.settings_agents_ssh_test_result({ system: r.os, arch: r.arch, atlas: r.atlas })
			: m.settings_agents_ssh_test_atlas_missing({ system: r.os, arch: r.arch });
	} catch (e) {
		ssh.tests[alias] = errText(e);
	}
}

export async function removeHost(alias: string) {
	const names = store.projects.filter((p) => p.host === `ssh:${alias}`).map((p) => p.name);
	const ok = await confirmDialog(m.settings_agents_ssh_remove_title({ host: alias }), {
		description: names.length
			? m.settings_agents_ssh_remove_body({ names: names.join(", ") })
			: m.settings_agents_ssh_remove_body_empty(),
		confirmLabel: m.common_action_remove(),
		destructive: true,
	});
	if (!ok) return;
	await invoke("ssh_remove", { alias }).catch((e) => toast.error(errText(e)));
	await loadHosts();
}
