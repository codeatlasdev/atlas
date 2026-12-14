/**
 * State and saves of the selected crewmate's settings dialog: role, permission mode, short replies, memory, usage and
 * the automation list edits. The shell resets it on every open; sections read the fields and call the saves.
 * Fields autosave (selects on change, text on blur / Cmd+Enter); the provider form is crew/providerForm.svelte.ts.
 */
import { toast } from "@codeatlasdev/ui";
import { errText } from "#lib/api.ts";
import type { Crewmate, CrewmateEngine, PermissionMode, Trigger } from "#lib/crew.ts";
import { modeOf } from "#lib/crew/permissionMode.ts";
import { crew } from "#lib/stores/crew.svelte.ts";
import { AutosaveField } from "#lib/crew/settings/autosaveField.svelte.ts";
import { isDirty, syncField, updateSavedRef } from "#lib/crew/settings/autosave.ts";
import { engineWithModel, modelEditable } from "#lib/crew/profile/engine.ts";
import { checkName } from "#lib/crew/profile/name.ts";
import { upsertTrigger, withTriggerEnabled, withoutTrigger } from "#lib/crew/settings/triggers.ts";
import type { AuditEntry } from "#lib/crew/settings/audit.ts";
import type { VerifyReply } from "#lib/crew/settings/auditChain.ts";
import { EMPTY_USAGE_TOTALS, usageBuckets, usageTotals, weekCost } from "#lib/crew/settings/usage.ts";

export type ShortReplies = "crew" | "on" | "off";

/** What `crew.updateCrewmate` takes, plus `short_replies` (null = use the crew setting) and `engine` (the wire accepts both, the store type does not list them yet). */
type CrewmatePatch = Parameters<typeof crew.updateCrewmate>[2] & {
	short_replies?: boolean | null;
	engine?: CrewmateEngine;
};

const shortRepliesOf = (v: boolean | undefined): ShortReplies =>
	v === true ? "on" : v === false ? "off" : "crew";

export class CrewmateSettings {
	name = $state("");
	nameSaved = $state("");
	readonly nameField = new AutosaveField();

	model = $state("");
	modelSaved = $state("");
	readonly modelField = new AutosaveField();

	role = $state("");
	roleSaved = $state("");
	readonly roleField = new AutosaveField();

	mode = $state<PermissionMode>("ask");
	readonly modeField = new AutosaveField();

	shortReplies = $state<ShortReplies>("crew");
	readonly shortRepliesField = new AutosaveField();
	readonly containersField = new AutosaveField();

	memory = $state("");
	memorySaved = $state("");
	memoryLoading = $state(false);
	/** Why the last read of the memory failed; the notes are not shown (or editable) then, never as an empty list. */
	memoryError = $state("");
	/** Why the last read of the usage failed; the totals are not shown as zeros then. */
	usageError = $state("");
	/** True until the first read of the usage settles: zeros shown before it would read as the real totals. */
	usageLoading = $state(true);
	readonly memoryField = new AutosaveField();

	auditEntries = $state<AuditEntry[]>([]);
	auditLoading = $state(false);
	/** Set when the last load failed (an older crew server has no `crewmate_audit`): the section says so instead of "empty". */
	auditError = $state("");
	/** The last `crew_audit_verify` of this crewmate's log (null until Verify ran); `chainError` when it could not run. */
	chain = $state<VerifyReply | null>(null);
	chainBusy = $state(false);
	chainError = $state("");

	usageData = $state<number[]>([]);
	usageTotals = $state({ ...EMPTY_USAGE_TOTALS });
	/** What the last 7 days cost (USD). */
	usageWeekCost = $state(0);

	/** Fill every field from the crewmate and load memory + usage; called each time the profile opens a crewmate. */
	open(crewmate: Crewmate) {
		this.name = this.nameSaved = crewmate.name;
		this.model = this.modelSaved = crewmate.engine?.model ?? "";
		this.role = crewmate.role ?? "";
		this.roleSaved = crewmate.role ?? "";
		this.mode = modeOf(crewmate);
		this.shortReplies = shortRepliesOf(crewmate.short_replies);
		for (const f of [
			this.nameField,
			this.modelField,
			this.roleField,
			this.modeField,
			this.shortRepliesField,
			this.containersField,
			this.memoryField,
		])
			f.reset();
		this.memory = "";
		this.memorySaved = "";
		this.memoryError = "";
		this.usageError = "";
		this.usageLoading = true;
		this.usageData = [];
		this.usageTotals = { ...EMPTY_USAGE_TOTALS };
		this.usageWeekCost = 0;
		this.auditEntries = [];
		this.auditError = "";
		this.chain = null;
		this.chainError = "";
		void this.loadMemory();
		void this.loadUsage();
	}

	/**
	 * The record changed under the open profile (the agent's `set_profile`, a phone, Telegram): every text field that
	 * has not been typed into takes the new value, one that has keeps it. Called on each store refresh.
	 */
	sync(crewmate: Crewmate) {
		for (const [key, remote] of [
			["name", crewmate.name],
			["role", crewmate.role ?? ""],
			["model", crewmate.engine?.model ?? ""],
		] as const) {
			const next = syncField(this[key], this[`${key}Saved`], remote);
			this[key] = next.value;
			this[`${key}Saved`] = next.saved;
		}
	}

	/** Update one crewmate field through the crew store. No-op without a selection. */
	private update(crewmate: Crewmate, patch: CrewmatePatch): Promise<void> {
		const hostKey = crew.selected?.hostKey;
		return hostKey ? crew.updateCrewmate(hostKey, crewmate.id, patch) : Promise.resolve();
	}

	async saveRole(crewmate: Crewmate) {
		if (!isDirty(this.role, this.roleSaved) || this.roleField.status === "saving") return;
		const attempted = this.role;
		const ok = await this.roleField.run(() => this.update(crewmate, { role: attempted }));
		this.roleSaved = updateSavedRef(this.roleSaved, attempted, ok);
	}

	revertRole() {
		this.role = this.roleSaved;
		this.roleField.reset();
	}

	/** Rename (1-40 characters, trimmed); a name hostd would refuse is never sent, the field shows why. */
	async saveName(crewmate: Crewmate) {
		if (!isDirty(this.name, this.nameSaved) || this.nameField.status === "saving") return;
		const typed = this.name;
		const check = checkName(typed);
		if (!check.ok) return;
		if (check.name === this.nameSaved) {
			this.name = check.name;
			return;
		}
		const ok = await this.nameField.run(() => this.update(crewmate, { name: check.name }));
		if (!ok) return;
		this.nameSaved = check.name;
		// Whitespace around the name is not kept; unless the person went on typing meanwhile.
		if (this.name === typed) this.name = check.name;
	}

	revertName() {
		this.name = this.nameSaved;
		this.nameField.reset();
	}

	/** Choose the model of an engine that takes one (blank = the engine's own default). */
	async saveModel(crewmate: Crewmate) {
		if (!modelEditable(crewmate) || this.modelField.status === "saving") return;
		const attempted = this.model.trim();
		if (attempted === this.modelSaved) {
			this.model = attempted;
			return;
		}
		const ok = await this.modelField.run(() =>
			this.update(crewmate, { engine: engineWithModel(crewmate, attempted) }),
		);
		if (ok) this.modelSaved = attempted;
	}

	revertModel() {
		this.model = this.modelSaved;
		this.modelField.reset();
	}

	/** Switch the mode (`crewmate_set_approval`); on a refusal the select goes back to the mode hostd still has. */
	async saveMode(crewmate: Crewmate) {
		const hostKey = crew.selected?.hostKey;
		if (!hostKey || this.mode === modeOf(crewmate)) return;
		const ok = await this.modeField.run(() => crew.setMode(hostKey, crewmate.id, this.mode));
		if (!ok) this.mode = modeOf(crewmate);
	}

	/** Turn the crewmate's containers on or off (`crewmate_limits_set`). */
	saveContainers(crewmate: Crewmate, on: boolean) {
		const hostKey = crew.selected?.hostKey;
		if (!hostKey) return Promise.resolve(false);
		return this.containersField.run(() => crew.setContainers(hostKey, crewmate.id, on));
	}

	saveShortReplies(crewmate: Crewmate) {
		const val = this.shortReplies === "on" ? true : this.shortReplies === "off" ? false : null;
		return this.shortRepliesField.run(() => this.update(crewmate, { short_replies: val }));
	}

	/** Read the memory. `quiet` (a refresh behind the open profile): no loading state, no error shown, and text being edited is left alone. */
	async loadMemory(quiet = false) {
		if (!quiet) this.memoryLoading = true;
		try {
			const text = await crew.getMemory();
			if (!quiet || !isDirty(this.memory, this.memorySaved)) {
				this.memory = text;
				this.memorySaved = text;
			}
			this.memoryError = "";
		} catch (e) {
			if (!quiet) this.memoryError = errText(e);
		}
		this.memoryLoading = false;
	}

	async saveMemory() {
		if (!isDirty(this.memory, this.memorySaved)) return;
		const attempted = this.memory;
		const ok = await this.memoryField.run(() => crew.setMemory(attempted));
		this.memorySaved = updateSavedRef(this.memorySaved, attempted, ok);
	}

	/** Load the audit; called when the Audit section opens (it can be long, so not with the dialog). */
	async loadAudit() {
		this.auditLoading = true;
		this.auditError = "";
		try {
			this.auditEntries = await crew.getAudit();
			// Every sync pins the head of what is shown (R14): a history the server changed since is reported at once.
			if (crew.selected) void crew.checkAuditChain(crew.selected.hostKey, true);
		} catch (e) {
			this.auditEntries = [];
			this.auditError = errText(e);
		}
		this.auditLoading = false;
	}

	/** Ask the server to verify the hash chain of this crewmate's audit (`crew_audit_verify`). */
	async verifyChain() {
		this.chainBusy = true;
		this.chainError = "";
		try {
			this.chain = (await import("#lib/crew/settings/auditChain.ts")).parseVerify(
				await crew.verifyAuditChain(),
			);
		} catch (e) {
			this.chain = null;
			this.chainError = errText(e);
		}
		this.chainBusy = false;
	}

	async loadUsage() {
		try {
			const { records } = await crew.getUsage();
			const now = Date.now();
			this.usageData = usageBuckets(records, now);
			this.usageTotals = usageTotals(records, now);
			this.usageWeekCost = weekCost(records, now);
			this.usageError = "";
		} catch (e) {
			this.usageError = errText(e);
		}
		this.usageLoading = false;
	}

	// ─── automations ────────────────────────────────────────────────────────

	/** Send the edited trigger list; resolves true on success, toasts and resolves false on failure. */
	private async setTriggers(list: Trigger[]): Promise<boolean> {
		try {
			await crew.setTriggers(list);
			return true;
		} catch (e) {
			toast.error(errText(e));
			return false;
		}
	}

	toggleTrigger(all: Trigger[], id: string, enabled: boolean) {
		return this.setTriggers(withTriggerEnabled(all, id, enabled));
	}

	saveTrigger(all: Trigger[], trig: Trigger) {
		return this.setTriggers(upsertTrigger(all, trig));
	}

	deleteTrigger(all: Trigger[], id: string) {
		return this.setTriggers(withoutTrigger(all, id));
	}
}
