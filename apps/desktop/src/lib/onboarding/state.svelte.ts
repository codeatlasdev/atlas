/**
 * Onboarding state: first-run flag, tour and checklist, persisted under `onboarding`
 * in settings.json. Checklist items complete from real observed state (projects,
 * running stack, terminal/agent tabs) and from commands run through the keymap.
 */
import { toast } from "@codeatlasdev/ui";
import { api, errText } from "#lib/api.ts";
import { registerFact } from "#lib/errors/facts.ts";
import { recent } from "#lib/keymap.svelte.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import { m } from "#lib/i18n/m.ts";
import { firstRunReady, showWelcome, welcomeFinished } from "./flow.ts";
import { welcome } from "./firstRunState.svelte.ts";
import {
	complete,
	itemsFromRecent,
	stateFromSettings,
	EMPTY_STATE,
	type ChecklistId,
	type OnboardingState,
} from "./checklist.ts";

class Onboarding {
	state = $state<OnboardingState>(structuredClone(EMPTY_STATE));
	loaded = $state(false);
	tourOpen = $state(false);
	/** The step the open tour shows (set by the tour itself), for an error report: which step was up. */
	tourStep = $state<{ id: string; n: number; of: number } | null>(null);
	helpOpen = $state(false);
	shortcutsOpen = $state(false);
	/** The step the tour was left on: taking it again starts there. Null once it was finished. */
	tourFrom: string | null = null;
	/** Settings and the project list are in and the list is real: the first-run screens may decide. */
	ready = $derived(firstRunReady(this.loaded, store.loaded, store.listError));
	/** The welcome overlay is up: first run, and it stays through the guided flow after the first project is added. */
	firstRun = $derived(
		showWelcome(
			this.state,
			this.ready,
			store.projects.length,
			welcome.phase,
			welcome.adding,
			welcome.overlay,
		),
	);

	async init() {
		try {
			this.state = stateFromSettings({ settings: await api.settings() });
		} catch (e) {
			// Stay usable: `loaded` never turning true left the app with no overlay, hero or checklist for the session.
			this.state = stateFromSettings({ error: errText(e) });
			toast.error(m.onboarding_state_settings_unreadable({ error: errText(e) }));
		}
		this.loaded = true;
	}

	private async save() {
		await api.settingsPatch({ onboarding: $state.snapshot(this.state) });
	}

	/** Mark a checklist item done and persist, once. */
	async markDone(id: ChecklistId) {
		const next = complete(this.state, id);
		if (next === this.state) return;
		this.state = next;
		await this.save().catch(() => {});
	}

	/** First-run welcome finished or skipped. */
	async finishWelcome() {
		if (this.state.done) return;
		this.state = { ...this.state, done: true };
		await this.save().catch(() => {});
	}

	startTour() {
		this.tourOpen = true;
	}

	async endTour() {
		this.tourOpen = false;
		this.tourStep = null;
		this.state = { ...this.state, done: true, toured: true };
		await this.save().catch(() => {});
	}

	async dismissChecklist(dismissed = true) {
		this.state = { ...this.state, checklist: { ...this.state.checklist, dismissed } };
		await this.save().catch(() => {});
	}

	/** Bring the checklist back (Help menu / settings) with progress kept. */
	showChecklist = () => this.dismissChecklist(false);

	/** Start over: welcome is skipped (projects exist), tour and checklist reset. */
	async restart() {
		this.state = { ...structuredClone(EMPTY_STATE), done: true };
		await this.save().catch(() => {});
		this.startTour();
	}

	/** Observe real state and commands; returns the stop function. Call once. */
	observe(): () => void {
		let prevRecent = [...recent.ids];
		return $effect.root(() => {
			$effect(() => {
				if (!this.loaded) return;
				// The welcome is over once any project exists or the deck's flow added one. Saved HERE, in the observer
				// that is always mounted: the hand-off used to live in FirstRun, which the same state change unmounts
				// (a project makes `firstRun` false), so its effect never ran and `done` stayed false on disk. The deck
				// then came back whenever the project list was empty again (Windows user report, 1.5.0-alpha.24).
				if (store.projects.length || welcomeFinished(welcome.phase)) void this.finishWelcome();
				if (store.projects.length) void this.markDone("project");
				if (store.projects.some((p) => p.running)) void this.markDone("stack");
				if (ws.doc.tabs.some((t) => t.kind === "terminal" && !t.agent)) void this.markDone("terminal");
				if (ws.doc.tabs.some((t) => !!t.agent)) void this.markDone("agent");
			});
			$effect(() => {
				const next = [...recent.ids];
				const ids = itemsFromRecent(prevRecent, next);
				prevRecent = next;
				if (this.loaded) for (const id of ids) void this.markDone(id);
			});
		});
	}
}

export const onboarding = new Onboarding();

registerFact("Tour", () =>
	onboarding.tourOpen
		? onboarding.tourStep
			? `step ${onboarding.tourStep.n} of ${onboarding.tourStep.of} (${onboarding.tourStep.id})`
			: "open, no step shown"
		: undefined,
);
