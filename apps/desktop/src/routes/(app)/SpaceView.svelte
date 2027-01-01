<script lang="ts">
	/**
	 * One space's page: header, drawers, banners and the workbench. Mounted for the current space
	 * and its neighbours; everything below reads its worktree/project from `useSpace()`.
	 */
	import { Button } from "@codeatlasdev/ui";
	import Contain from "#lib/errors/Contain.svelte";
	import Lazy from "#lib/components/Lazy.svelte";
	import ActivityDrawer from "#lib/panel/ActivityDrawer.svelte";
	import CornerNotice from "#lib/shell/CornerNotice.svelte";
	import LazyOpen from "#lib/components/LazyOpen.svelte";
	import { pending } from "#lib/actions.svelte.ts";
	import ProjectHeader from "./ProjectHeader.svelte";
	import Workbench from "./Workbench.svelte";
	import { builtinAgent } from "#lib/agentRegistry.ts";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { dismissedKey, promptFor } from "#lib/stores/agentIntegration.ts";
	import { useSpace } from "#lib/shell/spaceCtx.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	const space = useSpace();
	let p = $derived(space.project);
	// The Panel says it in its own top block and the config editor lists every problem: elsewhere, this banner does.
	let focused = $derived(space.worktree ? ws.focusedTab(space.worktree.id) : undefined);
	let tab = $derived(focused?.kind);
	// One agent's integration at a time. "Not now" hides it on this computer; Settings → Integrations → Agent hooks
	// still turns it on.
	let hidden = $state(new Set<string>());
	let offer = $derived(
		promptFor(
			agents.integrations,
			(id) => hidden.has(id) || localStorage.getItem(dismissedKey(id)) === "1",
			focused?.kind === "chat" ? (focused.agent ?? "") : undefined,
		),
	);
	/** Before the first words the screen asks one thing: the offer waits until something was said, or a terminal is up. */
	let asked = $derived(
		focused && !(focused.kind === "chat" && focused.label === builtinAgent(focused.agent ?? "")?.label),
	);
	function dismiss(id: string) {
		localStorage.setItem(dismissedKey(id), "1");
		hidden = new Set([...hidden, id]);
	}
</script>

{#if p?.missing}
	<!-- A folder that is gone and a broken atlas.yaml are not what a start draws: each loads when it shows. -->
	<Lazy load={() => import("./MissingProject.svelte")} props={{ p }} />
{:else if p}
	<Contain where="Project header" file={p.name} identity={p.id} variant="bar">
		<ProjectHeader {p} />
	</Contain>
	{#if space.current && p.kind !== "folder"}
		<Contain where="Drawers" identity={p.id} variant="overlay">
			<ActivityDrawer projectId={p.id} />
		</Contain>
	{/if}

	{#if p.error && tab !== "services" && tab !== "config"}
		<div class="banner">
			<Lazy load={() => import("#lib/panel/ConfigProblem.svelte")} props={{ project: p }}>
				{#snippet pending()}<div class="problem-pending"></div>{/snippet}
			</Lazy>
		</div>
	{/if}

	<div class="rule"></div>
	<!-- A suggestion in the corner column: it waits behind errors and toasts, one at a time, and sits in the column
	     instead of pushing the workbench (and the native terminal views laid over it) down. Only the space on screen
	     may offer it, or every mounted space adds its own copy (three projects open = three identical cards). -->
	{#if offer && asked && space.current}
		{@const o = offer}
		{#snippet act()}
			<Button size="sm" variant="ghost" onclick={() => dismiss(o.id)}>
				{m.shell_space_view_integration_not_now()}
			</Button>
			<Button size="sm" onclick={() => agents.enableIntegration(o.id)}>
				{m.shell_space_view_integration_enable()}
			</Button>
		{/snippet}
		<CornerNotice
			id="integration:{o.id}"
			kind="suggestion"
			tone="info"
			title={m.shell_space_view_integration_title({ label: o.label })}
			body={m.shell_space_view_integration_body({ label: o.label })}
			actions={act}
			mark={{ agent: o.id }}
			pair
			ondismiss={() => dismiss(o.id)}
		/>
	{/if}

	<Contain
		where="Workbench"
		file="workspace.json"
		identity={space.worktree && ws.home(space.worktree.id)}
		title={m.shell_space_view_title()}
		hint={m.shell_space_view_hint()}
		recover={space.worktree && {
			layout: true,
			run: async () => {
				const { resetLayout } = await import("#lib/stores/workspaceRepair.ts");
				resetLayout(ws.doc, space.worktree!.id);
			},
		}}
	>
		<Workbench />
	</Contain>
{/if}

{#if space.current}
	<LazyOpen when={!!pending.value} load={() => import("./ConfirmAction.svelte")} />
{/if}

<style>
	.banner {
		padding: 0 20px 10px;
	}
	/* The height of the card as it first draws (its line of detail comes later), so the workbench does not move. */
	.problem-pending {
		height: 87px;
	}
	.rule {
		border-bottom: 0.5px solid var(--ca-outline-subtle);
	}
</style>
