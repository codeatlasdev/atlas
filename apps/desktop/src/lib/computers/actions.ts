/** What a person does to computers, apart from the store so that nothing of it loads before it is shown. */
import { toast } from "@codeatlasdev/ui";
import { invoke } from "@tauri-apps/api/core";
import { api, errText } from "#lib/api.ts";
import { coded, unknownCommand } from "#lib/hostText.ts";
import { m } from "#lib/i18n/m.ts";
import { promptDialog } from "#lib/stores/ask.svelte.ts";
import { listen } from "@tauri-apps/api/event";
import { dedupeBy } from "#lib/dedupe.ts";
import { computers } from "./computers.svelte.ts";
import type { Remembered } from "./runOn.ts";
import type { AccessRequest, Computer } from "./types.ts";

/** Says why a command was refused. */
export const fail = (e: unknown) => void toast.error(errText(e));

let listening = false;

/** Reads the computers, and from the first time on again whenever the shell says they changed. */
export async function load() {
	if (!listening) {
		listening = true;
		void listen("computers://changed", () => void load());
		void listen<AccessRequest>("computers://request", (e) => computers.requests.push(e.payload));
		// The restarted host is current: what the old one refused is read again.
		void listen("host://reconnected", () => void (computers.hostOld && load()));
	}
	try {
		const [list] = await Promise.all([invoke<Computer[]>("computers_list").catch(coded), readRemembered()]);
		computers.list = dedupeBy(list, (c) => c.id);
		computers.error = undefined;
		computers.hostOld = false;
		computers.ready = true;
	} catch (e) {
		computers.error = errText(e);
		computers.hostOld = unknownCommand(e) !== "";
	}
}

export async function rename(c: Computer) {
	const name = await promptDialog(m.computers_rename_title(), {
		value: c.name,
		confirmLabel: m.common_action_rename(),
	});
	if (!name || name === c.name) return;
	await invoke("computer_rename", { id: c.id, name }).catch(coded).catch(fail);
	await load();
}

export function retry(id: string) {
	void invoke("computer_retry", { id }).catch(coded).catch(fail);
}

/** The person here says yes or no to the one that typed the code. */
export async function answer(request: string, allow: boolean) {
	computers.requests = computers.requests.filter((r) => r.request !== request);
	await invoke("computer_confirm", { request, allow });
}

/** What was chosen before, from the settings: there before `Run on` is shown, so nothing moves under it. */
async function readRemembered() {
	const kept = (await api.settings()).runOn as Partial<Remembered> | undefined;
	computers.remembered = { computer: kept?.computer ?? {}, same: kept?.same ?? {} };
}

async function remember(next: Remembered) {
	computers.remembered = next;
	await api.settingsPatch({ runOn: next });
}

export const choose = (key: string, computer: string) =>
	remember({
		computer: { ...computers.remembered?.computer, [key]: computer },
		same: { ...computers.remembered?.same },
	});

/** The person said the project there is the same as this one. */
export const confirmSame = (key: string, project: string) =>
	remember({
		computer: { ...computers.remembered?.computer },
		same: { ...computers.remembered?.same, [key]: project },
	});
