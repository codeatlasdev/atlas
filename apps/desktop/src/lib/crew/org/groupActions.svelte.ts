/**
 * Owns: making a crew group and moving a crewmate between groups from the desktop (`group_create`,
 * `crewmate_set_group`). Every entry point (the sidebar menu, the Organization view) calls these two; each asks what it
 * needs in a dialog, runs the hostd command and says the result in a toast. Nothing here loads at startup: the move
 * dialog is imported when it is first needed.
 */
import { toast } from "@codeatlasdev/ui";
import { mount, unmount } from "svelte";
import { errText } from "#lib/api.ts";
import { hostCall } from "#lib/host.ts";
import { m } from "#lib/i18n/m.ts";
import { promptDialog } from "#lib/stores/ask.svelte.ts";
import { crew } from "#lib/stores/crew.svelte.ts";

/** The `host` routing arg of `hostCall`: omitted for the local daemon. */
const route = (hostKey: string) => (hostKey ? { host: hostKey } : {});

/**
 * Ask for a name and make an (empty) group on `hostKey`'s crew server. Without a `hostKey` the server is the only one
 * that answers, or, with several, the one the person picks in the same dialog.
 */
export async function newGroup(hostKey?: string): Promise<void> {
	let target = hostKey;
	let name: string | null;
	if (target === undefined) {
		const servers = crew.servers.filter((h) => h.key !== "" && crew.connOf(h) === "ok");
		if (servers.length === 0) return;
		if (servers.length === 1) {
			target = servers[0].key;
		} else {
			const { default: NewGroupDialog } = await import("./NewGroupDialog.svelte");
			const answer = await new Promise<{ hostKey: string; name: string } | null>((done) => {
				const app = mount(NewGroupDialog, {
					target: document.body,
					props: {
						servers: servers.map((h) => ({ key: h.key, name: h.name })),
						onclose: (picked) => {
							// The dialog's own closing animation has its turn first.
							setTimeout(() => void unmount(app), 400);
							done(picked);
						},
					},
				});
			});
			if (!answer) return;
			await createGroup(answer.hostKey, answer.name);
			return;
		}
	}
	name = await promptDialog(m.crew_org_group_new_title(), {
		placeholder: m.crew_org_group_new_placeholder(),
		confirmLabel: m.crew_org_group_new_confirm(),
	});
	if (!name) return;
	await createGroup(target, name);
}

async function createGroup(hostKey: string, name: string): Promise<void> {
	try {
		await hostCall("group_create", { ...route(hostKey), name, projects: [] });
		await crew.refreshHost(hostKey);
		toast.success(m.crew_org_group_created({ name }));
	} catch (e) {
		toast.error(errText(e));
	}
}

/** Put a crewmate in `group` (`null`: the default group). Rejects with hostd's error. */
export async function setGroup(hostKey: string, crewmateId: string, group: string | null): Promise<void> {
	await hostCall("crewmate_set_group", { ...route(hostKey), id: crewmateId, group });
	await crew.refreshHost(hostKey);
}

/** Ask which group a crewmate goes to and move it there. Resolves once the dialog is closed. */
export async function moveToGroup(hostKey: string, crewmateId: string): Promise<void> {
	const { default: MoveGroupDialog } = await import("./MoveGroupDialog.svelte");
	await new Promise<void>((done) => {
		const app = mount(MoveGroupDialog, {
			target: document.body,
			props: {
				hostKey,
				crewmateId,
				onclose: () => {
					// The dialog's own closing animation has its turn first.
					setTimeout(() => void unmount(app), 400);
					done();
				},
			},
		});
	});
}
