/**
 * The ONE primary action of the footer, for whatever step and state the setup is in. The footer never moves: only this
 * label, its busy spinner and `disabled` change, and `reason` is what the content says when it is disabled.
 */
import { m } from "#lib/i18n/m.ts";
import { engineStatusLabel } from "./engines.ts";
import type { Onboarding } from "./onboarding.svelte.ts";

/** The footer's primary button. */
export type Primary = { label: string; run: () => void; busy: boolean; disabled: boolean; reason: string };

export function primaryFor(ob: Onboarding): Primary {
	const go = (label: string, run: () => void, extra: Partial<Primary> = {}): Primary => ({
		label,
		run,
		busy: false,
		disabled: false,
		reason: "",
		...extra,
	});
	switch (ob.step) {
		case "connect":
			if (ob.mode === "join")
				return go(
					ob.join.busy ? m.crew_join_primary_busy() : m.crew_join_primary(),
					() => void ob.join.submit(),
					{ busy: ob.join.busy, disabled: !ob.join.canSubmit, reason: ob.join.reason },
				);
			if (ob.installDone && ob.browsersFailure !== null) return go(m.common_action_continue(), ob.advance);
			if (ob.needsSudo) {
				return go(
					ob.installRunning ? m.crew_onboarding_primary_installing() : m.common_action_continue(),
					() => void ob.launchServer(ob.sudoPassword),
					{
						busy: ob.installRunning,
						disabled: ob.installRunning || !ob.sudoPassword,
					},
				);
			}
			return go(
				ob.installRunning
					? ob.install.done.has("done")
						? m.crew_onboarding_connecting()
						: m.crew_onboarding_primary_installing()
					: m.crew_onboarding_primary_add_crew_server(),
				() => void ob.launchServer(),
				{
					busy: ob.installRunning,
					disabled: !ob.canSubmit,
				},
			);
		case "engine":
			if (ob.signinActive) return go(m.crew_onboarding_primary_back_to_engines(), () => ob.closeSignin());
			if (ob.readyEngine) return go(m.common_action_continue(), () => ob.continueWithReadyEngine());
			return go(m.common_action_continue(), () => {}, {
				busy: ob.installingAny,
				disabled: true,
				reason: m.crew_onboarding_primary_pick_engine_reason(),
			});
		case "ready":
			return go(m.crew_recruit_onboarding_primary(), () => ob.openChat(), {
				disabled: !ob.engineReady,
				reason: ob.engineReady
					? ""
					: ob.selectedEngine
						? m.crew_onboarding_primary_engine_not_ready({
								engine: ob.selectedEngine,
								status: ob.engineStatus[ob.selectedEngine]
									? engineStatusLabel(ob.engineStatus[ob.selectedEngine].phase).toLowerCase()
									: m.crew_onboarding_primary_not_checked(),
							})
						: m.crew_onboarding_primary_pick_engine_back(),
			});
		default:
			return go(m.common_action_continue(), ob.advance);
	}
}
