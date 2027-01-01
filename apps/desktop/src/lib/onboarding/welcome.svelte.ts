/**
 * Glue between the pure first-run machine (flow.ts) and the app: runs the scan and adds what the
 * person picks. No rules live here; they are in flow.ts.
 */
import { toast } from "@codeatlasdev/ui";
import { api, errText } from "#lib/api.ts";
import { addPaths } from "#lib/components/sidebar/projects.ts";
import { discovery } from "#lib/stores/discovery.svelte.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { m } from "#lib/i18n/m.ts";
import { INITIAL, next, onboardingChoices, summarize, type Event, type Phase } from "./flow.ts";

class Welcome {
	phase = $state<Phase>(INITIAL);
	/** Paths the user ticked in the results. */
	picked = $state<Record<string, boolean>>({});
	/** Projects are being added (from the click until `added`); keeps the overlay up through that gap. */
	adding = $state(false);
	/** The first-run overlay is mounted and owns this flow. The same steps in the main pane share the store
	 * but are not the overlay: a returning user adding a folder there never gets it. */
	overlay = $state(false);

	/** The last step's own way on, for the Enter key (set by the screen that is up). */
	begin: (() => Promise<void>) | undefined;

	summary = $derived(summarize(discovery.found));
	/** Valid, not-yet-added folders, newest first: what the user can pick. Folders without an atlas.yaml count. */
	choices = $derived(onboardingChoices(discovery.found, discovery.registered));
	chosen = $derived(this.choices.filter((f) => this.picked[f.path] ?? true));
	send(ev: Event) {
		this.phase = next(this.phase, ev);
	}

	/** The primary action: run the machine-wide scan with results streaming in. */
	async scan() {
		this.send({ t: "scan" });
		await discovery.start();
		if (this.phase !== "scanning") return;
		if (discovery.error) this.send({ t: "scan-failed" });
		else if (discovery.done?.cancelled) this.send({ t: "cancel" });
		else this.send({ t: "scanned", projects: this.choices.length });
	}

	async cancelScan() {
		await discovery.cancel();
	}

	toggle(path: string) {
		this.picked[path] = !(this.picked[path] ?? true);
	}

	/** Add a single folder the user points at (secondary action). No atlas.yaml needed: the stack is detected. */
	async addFolder() {
		const dir = await api.pickPath({ directory: true, title: m.onboarding_welcome_add_folder_title() });
		if (typeof dir === "string") await this.#add([dir]);
	}

	/** Add the ticked projects. */
	async addChosen() {
		await this.#add(this.chosen.map((f) => f.path));
	}

	async #add(paths: string[]) {
		if (!paths.length) return;
		const before = new Set(store.projects.map((p) => p.id));
		this.adding = true;
		try {
			await addPaths(paths);
		} catch (e) {
			this.adding = false;
			toast.error(errText(e));
			return;
		}
		store.selected = (store.projects.find((p) => !before.has(p.id)) ?? store.sorted[0])?.id ?? null;
		this.send({ t: this.overlay ? "added" : "skip" });
		this.adding = false;
	}

	reset() {
		this.phase = INITIAL;
		this.picked = {};
	}
}

export const welcome = new Welcome();
