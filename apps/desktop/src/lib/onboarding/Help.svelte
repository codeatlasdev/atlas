<!--
  Help: what the screen in front of the person is for, what they left unfinished, and the ways to learn the rest (docs,
  tour, shortcuts, checklist, what's new, report a problem). It replays nothing by itself.
-->
<script lang="ts">
	import { Dialog, toast } from "@codeatlasdev/ui";
	import { BookOpen, Bug, Compass, Keyboard, ListChecks, Sparkles } from "@lucide/svelte";
	import { api, errText } from "#lib/api.ts";
	import { docsPage } from "#lib/crew/onboarding/docsLinks.ts";
	import PendingSetup from "#lib/crew/onboarding/PendingSetup.svelte";
	import { errors } from "#lib/errors/errors.svelte.ts";
	import { problemUrl } from "#lib/errors/report.ts";
	import { moreBelow } from "#lib/shell/moreBelow.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { updates } from "#lib/stores/updates.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { checklistItems, progress } from "./checklist.ts";
	import { screenHelp } from "./helpContext.ts";
	import { onboarding } from "./state.svelte.ts";

	const here = $derived(screenHelp());
	const done = $derived(progress(onboarding.state, checklistItems(store.projects)));

	const close = () => (onboarding.helpOpen = false);
	const open = (url: string) => api.openUrl(url).catch((e) => toast.error(errText(e)));
	function go(act: () => unknown) {
		close();
		void act();
	}
	async function report() {
		const version = await errors.version();
		await open(problemUrl(await errors.enrich({ message: "", stack: "", where: "help", version })));
	}
</script>

<Dialog open size="md" title={m.shell_commands_help()} onOpenChange={(o) => !o && close()}>
	<div class="help more-below" data-testid="help" {@attach moreBelow}>
		<section aria-labelledby="help-here">
			<h3 id="help-here">{m.onboarding_help_here()}</h3>
			<div class="here">
				<b>{here.title}</b>
				<p>{here.body}</p>
				<button class="link" onclick={() => open(docsPage(here.doc))}>
					<BookOpen size={14} aria-hidden="true" />{m.onboarding_help_docs_row()}
				</button>
			</div>
		</section>
		<PendingSetup onleave={close} />
		<section aria-labelledby="help-more">
			<h3 id="help-more">{m.onboarding_help_more()}</h3>
			<button class="row" onclick={() => go(() => onboarding.startTour())}>
				<Compass size={16} aria-hidden="true" /><span>{m.shell_commands_take_the_tour()}</span>
			</button>
			<button class="row" onclick={() => go(() => (onboarding.shortcutsOpen = true))}>
				<Keyboard size={16} aria-hidden="true" /><span>{m.onboarding_help_shortcuts_row()}</span>
				<kbd>?</kbd>
			</button>
			<button class="row" onclick={() => go(onboarding.showChecklist)}>
				<ListChecks size={16} aria-hidden="true" />
				<span>{m.onboarding_help_checklist_row({ done: done.done, total: done.total })}</span>
			</button>
			<button class="row" onclick={() => go(updates.showWhatsNew)}>
				<Sparkles size={16} aria-hidden="true" /><span>{m.shell_commands_whats_new()}</span>
			</button>
			<button class="row" onclick={() => go(report)}>
				<Bug size={16} aria-hidden="true" />
				<span>
					{m.onboarding_help_report_row()}
					<small>{m.onboarding_help_report_note()}</small>
				</span>
			</button>
		</section>
	</div>
</Dialog>

<style>
	.help {
		display: flex;
		flex-direction: column;
		gap: 16px;
		/* The headings sit on the dialog's edge; what is inside a card or a row sits one inset in. */
		--inset: 13px;
	}
	h3 {
		margin: 0 0 6px;
		font-size: 12px;
		font-weight: 600;
		color: var(--ca-text-secondary);
	}
	.here {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 4px;
		padding: 12px var(--inset);
		border-radius: 12px;
		background: var(--ca-surface-sunken);
		font-size: 13px;
	}
	.here p {
		margin: 0;
		line-height: 1.5;
		color: var(--ca-text-secondary);
	}
	.link,
	.row {
		display: flex;
		align-items: center;
		border: 0;
		background: none;
		font: inherit;
		text-align: left;
		cursor: pointer;
	}
	.link {
		gap: 6px;
		margin-top: 4px;
		padding: 0;
		color: var(--ca-brand-main);
	}
	.row {
		gap: 12px;
		width: 100%;
		padding: 9px var(--inset);
		border-radius: 8px;
		font-size: 13px;
		color: var(--ca-text-primary);
	}
	.row:hover {
		background: var(--ca-action-hover);
	}
	.row > :global(svg) {
		flex: none;
		color: var(--ca-text-secondary);
	}
	.row span {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
		gap: 2px;
	}
	small {
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	kbd {
		font: inherit;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
</style>
