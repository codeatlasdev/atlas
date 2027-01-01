<!--
	Engine, model, effort and speed in one place (contract, amendment 1 §A). Search covers every model of every engine;
	the rail switches engine; a missing or signed-out engine stays there and says what to do. Arrows move, Enter picks,
	Escape closes, the shortcut opens it from anywhere in the chat.
-->
<script lang="ts">
	import { Check, ChevronDown, Download, Ellipsis, Lock, RefreshCw, Zap } from "@lucide/svelte";
	import { Button, Popover } from "@codeatlasdev/ui";
	import { tick } from "svelte";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { kbd, normalize, strokesOf } from "#lib/keys.ts";
	import { ownsKey } from "./ownKey.ts";
	import { effortName } from "./words.ts";
	import {
		choices,
		chosen,
		isStart,
		modelLabel,
		select,
		startOf,
		type Choice,
		type Engine,
		type Selection,
	} from "./picker.ts";

	let {
		engines,
		selection,
		onselect,
		onrefresh,
		onfix,
		starting = false,
	}: {
		engines: Engine[];
		selection: Selection;
		onselect: (next: Selection) => void;
		onrefresh?: (() => void) | undefined;
		/** Signs in to, or installs, an engine that cannot be used yet. */
		onfix?: ((engine: Engine) => void) | undefined;
		/** No conversation yet: an engine is chosen by its logo alone and runs what the person set up for it. */
		starting?: boolean | undefined;
	} = $props();

	const SHORTCUT = "cmd-shift-m";
	let open = $state(false);
	let query = $state("");
	let rail = $state("");
	let at = $state(0);
	let search = $state<HTMLInputElement>();
	let here = $state<HTMLSpanElement>();

	const current = $derived(engines.find((e) => e.id === selection.engine));
	const model = $derived(chosen(current?.models ?? [], selection.model));
	const label = $derived(modelLabel(current?.models ?? [], selection.model));
	/** The chosen entry only points to another: said as "default" when it is the default. */
	const points = $derived(!!model?.resolved && model.resolved !== model.id);
	const railed = $derived(engines.find((e) => e.id === rail));
	const list = $derived(open ? choices(engines, rail, query) : []);
	/** The engine under the cursor: the rail's, or of the highlighted result of a search. */
	const shown = $derived(query ? list[at]?.engine : railed);
	/**
	 * Room for the longest list, set when the popover opens and kept while it is open, so neither switching engine nor a
	 * list that arrives moves anything. A short list leaves no hole; one still being read gets the full height.
	 */
	let rows = $state(0);
	const effort = $derived(model?.efforts?.find((e) => e.id === selection.effort));

	const railTitle = (e: Engine) =>
		e.state === "missing"
			? m.chat_engine_missing({ engine: e.name })
			: e.state === "signed_out"
				? m.chat_signed_out({ engine: e.name })
				: e.state === "failed"
					? m.chat_engine_failed({ engine: e.name })
					: e.state === "loading"
						? `${e.name}: ${m.chat_loading_models()}`
						: e.name;

	export const show = () => void opened(true);
	async function opened(next: boolean) {
		open = next;
		if (!next) return;
		query = "";
		rail = selection.engine;
		rows = engines.some((e) => e.state === "loading" && !e.models.length)
			? 7
			: Math.min(7, Math.max(engines.length, ...engines.map((e) => e.models.length)));
		at = Math.max(
			0,
			list.findIndex((c) => c.model.id === model?.id),
		);
		await tick();
		search?.focus();
	}

	function pick(choice: Choice) {
		onselect(select(selection, choice.engine, choice.model));
		open = false;
	}

	function look(engine: Engine) {
		rail = engine.id;
		query = "";
		at = 0;
		if (starting && engine.state === "ready" && engine.id !== selection.engine) onselect(startOf(engine));
	}

	function onkeydown(e: KeyboardEvent) {
		if (e.isComposing || e.keyCode === 229) return;
		if (e.key === "ArrowDown" || e.key === "ArrowUp") {
			e.preventDefault();
			if (list.length) at = (at + (e.key === "ArrowDown" ? 1 : list.length - 1)) % list.length;
		} else if (e.key === "Enter" && list[at]) {
			e.preventDefault();
			pick(list[at]);
		}
	}

	function global(e: KeyboardEvent) {
		if (!strokesOf(e).includes(normalize(SHORTCUT)!)) return;
		// Open, its search box is outside the conversation: the popover is drawn over the whole window.
		if (!open && !ownsKey(e, here)) return;
		e.preventDefault();
		void opened(!open);
	}
	/** The engine's own choice, not the person's: said in the title, the pill says the model. */
	const unchosen = $derived(
		current?.starts?.model
			? !!model && isStart(current, model)
			: model?.id === "default" && (!!points || !selection.model),
	);
</script>

<svelte:window onkeydown={global} />
<span bind:this={here} hidden></span>

<Popover
	class="chat-picker"
	side="top"
	align="start"
	label={m.chat_model()}
	bind:open
	onOpenChange={(v) => void opened(v)}
>
	{#snippet triggerChild(props)}
		<button
			{...props}
			type="button"
			class="chat-pill"
			title={`${m.chat_model()}${unchosen ? `: ${m.chat_model_default()}` : ""} (${kbd(SHORTCUT)})`}
		>
			<AgentLogo agent={current?.id} size={13} />
			<span class="name">{label ?? current?.name ?? m.chat_model()}</span>
			{#if effort}<span class="extra">{effortName(effort)}</span>{/if}
			{#if selection.fast}<Zap size={11} aria-label={m.chat_fast()} />{/if}
			<span class="chevron" aria-hidden="true"><ChevronDown size={12} /></span>
		</button>
	{/snippet}
	<div class="picker">
		<div class="search">
			<input
				class="atlas-field query"
				type="search"
				placeholder={m.chat_model_search()}
				aria-label={m.chat_model_search()}
				aria-controls="chat-models"
				aria-activedescendant={list[at] ? `chat-model-${at}` : undefined}
				bind:this={search}
				bind:value={query}
				oninput={() => (at = 0)}
				{onkeydown}
			/>
			{#if onrefresh}
				<button
					type="button"
					class="refresh"
					aria-label={m.chat_refresh_models()}
					title={m.chat_refresh_models()}
					onclick={onrefresh}><RefreshCw size={14} /></button
				>
			{/if}
		</div>
		<!-- With another engine to go to, room for the sentence that says what going means. -->
		<div class="cols" style:height="{rows * 32 + 28 + (engines.length > 1 ? 52 : 0)}px">
			<div class="rail" role="toolbar" aria-orientation="vertical" aria-label={m.chat_engines()}>
				{#each engines as engine (engine.id)}
					<button
						type="button"
						title={railTitle(engine)}
						aria-label={railTitle(engine)}
						aria-pressed={!query && engine.id === rail}
						data-state={engine.state}
						onclick={() => look(engine)}
					>
						<AgentLogo agent={engine.id} size={18} />
						{#if engine.state === "loading"}
							<i class="loading" aria-hidden="true"><Ellipsis size={9} /></i>
						{:else if engine.state === "failed"}
							<i aria-hidden="true"><RefreshCw size={9} /></i>
						{:else if engine.state === "missing" || engine.state === "signed_out"}
							<i aria-hidden="true"
								>{#if engine.state === "missing"}<Download size={9} />{:else}<Lock size={9} />{/if}</i
							>
						{/if}
					</button>
				{/each}
			</div>
			<div class="side">
				{#if shown}
					<div class="engine">
						<b>{shown.name}</b>
						{#if shown.version}<span>{shown.version}</span>{/if}
					</div>
					{#if shown.id !== selection.engine && shown.state === "ready" && current}
						<p class="switch">{m.chat_switch_engine({ engine: shown.name })}</p>
					{/if}
				{/if}
				{#if !query && railed?.state === "failed"}
					<div class="fix">
						<p>{m.chat_engine_failed({ engine: railed.name })}</p>
						{#if onrefresh}<Button size="sm" onclick={onrefresh}>{m.common_action_retry()}</Button>{/if}
					</div>
				{:else if !query && railed && (railed.state === "missing" || railed.state === "signed_out")}
					<div class="fix">
						<p>
							{railed.state === "missing"
								? m.chat_engine_missing({ engine: railed.name })
								: m.chat_signed_out({ engine: railed.name })}
						</p>
						{#if onfix}
							<Button size="sm" onclick={() => (onfix(railed), (open = false))}>
								{railed.state === "missing" ? m.chat_install() : m.chat_sign_in()}
							</Button>
						{/if}
					</div>
				{:else}
					<ul id="chat-models" role="listbox" aria-label={m.chat_model()}>
						{#each list as choice, i (`${choice.engine.id}/${choice.model.id}`)}
							{@const chosen = choice.engine.id === selection.engine && choice.model.id === model?.id}
							<li role="presentation">
								<button
									type="button"
									role="option"
									id="chat-model-{i}"
									aria-selected={chosen}
									class:at={i === at}
									onpointermove={() => (at = i)}
									onclick={() => pick(choice)}
								>
									{#if query}<AgentLogo agent={choice.engine.id} size={13} />{/if}
									<span class="name">{choice.model.name}</span>
									{#if choice.showId}<span class="id">{choice.model.id}</span>{/if}
									{#if isStart(choice.engine, choice.model)}
										<span class="tag">{m.chat_model_yours()}</span>
									{/if}
									{#each choice.model.roles?.filter((r) => r !== "default") ?? [] as role (role)}
										<span class="tag role">{role}</span>
									{/each}
									{#if chosen}<Check size={13} aria-hidden="true" />{/if}
								</button>
							</li>
						{:else}
							<li class="none">
								{railed?.state === "loading" ? m.chat_loading_models() : m.chat_no_models()}
							</li>
						{/each}
					</ul>
				{/if}
			</div>
		</div>
		{#if model?.efforts?.length || model?.fast}
			<div class="foot">
				{#if model.efforts?.length}
					<span class="label">{m.chat_effort()}</span>
					<div class="steps" role="radiogroup" aria-label={m.chat_effort()}>
						{#each model.efforts as step (step.id)}
							<button
								type="button"
								role="radio"
								aria-checked={selection.effort === step.id}
								onclick={() => onselect({ ...selection, effort: step.id })}>{effortName(step)}</button
							>
						{/each}
					</div>
				{/if}
				{#if model.fast}
					<button
						type="button"
						class="fast"
						aria-pressed={selection.fast === true}
						onclick={() => onselect({ ...selection, fast: !selection.fast })}
						><Zap size={12} aria-hidden="true" />{m.chat_fast()}</button
					>
				{/if}
			</div>
		{/if}
	</div>
</Popover>

<style>
	/* The kit's popover is narrower than a model list needs. */
	:global(.ca-floating.chat-picker) {
		max-width: calc(100vw - 16px);
	}
	.picker {
		display: flex;
		flex-direction: column;
		gap: 8px;
		width: min(420px, calc(100vw - 48px));
		min-width: 0;
		font-size: 13px;
	}
	.search {
		display: flex;
		gap: 6px;
		align-items: center;
	}
	.chevron {
		position: relative;
		top: 1px;
		display: grid;
	}
	/* Quiet: the popover always opens focused, so the loud focus ring would be the loudest thing on screen. The box is
	   the theme's; only its focus colour is turned down. */
	.query {
		--ca-edge-focus: color-mix(in oklab, var(--ca-text-primary) 35%, transparent);
		flex: 1;
		min-width: 0;
	}
	.refresh {
		display: grid;
		place-items: center;
		flex: none;
		width: 28px;
		height: 28px;
		padding: 0;
		border-radius: 8px;
	}
	.refresh:hover {
		background: var(--ca-vibrancy-fill);
	}
	.engine {
		display: flex;
		align-items: baseline;
		gap: 8px;
		padding: 2px 8px 4px;
		font-size: 12px;
	}
	.engine span {
		font-size: 11px;
		color: var(--ca-text-secondary);
	}
	.cols {
		display: flex;
		gap: 8px;
		max-height: min(280px, 45vh);
	}
	.rail {
		display: flex;
		flex-direction: column;
		gap: 4px;
		overflow-y: auto;
		scrollbar-width: none;
	}
	.side {
		display: flex;
		flex-direction: column;
		flex: 1;
		min-width: 0;
		border-left: 0.5px solid var(--ca-outline-subtle);
		padding-left: 8px;
	}
	button {
		border: 0;
		background: none;
		font: inherit;
		color: var(--ca-text-primary);
		cursor: default;
	}
	.rail i {
		position: absolute;
		right: 1px;
		bottom: 1px;
		display: grid;
		place-items: center;
		width: 13px;
		height: 13px;
		border-radius: 50%;
		background: var(--ca-semantic-warning);
		color: var(--ca-surface-base);
	}
	.rail i.loading {
		background: var(--ca-text-secondary);
	}
	.rail button {
		position: relative;
		display: grid;
		place-items: center;
		width: 32px;
		height: 32px;
		flex: none;
		border-radius: 8px;
	}
	.rail button:hover,
	.rail button[aria-pressed="true"] {
		background: var(--ca-vibrancy-fill);
	}
	.rail button:is([data-state="missing"], [data-state="signed_out"], [data-state="failed"]) > :global(.logo) {
		opacity: 0.45;
	}
	ul {
		flex: 1;
		min-height: 0;
		overflow-y: auto;
		margin: 0;
		padding: 0;
		list-style: none;
	}
	li button {
		display: flex;
		align-items: center;
		gap: 8px;
		width: 100%;
		min-width: 0;
		padding: 6px 8px;
		border-radius: 8px;
		text-align: left;
	}
	li button.at {
		background: var(--ca-vibrancy-fill);
	}
	li .name {
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.id {
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
		font-family: var(--mono);
		font-size: 11px;
		color: var(--ca-text-secondary);
	}
	.tag {
		flex: none;
		padding: 0 6px 1px;
		border-radius: 999px;
		font-size: 11px;
		line-height: 16px;
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-secondary);
	}
	.role {
		background: none;
		border: 0.5px solid var(--ca-outline-subtle);
	}
	li button :global(svg:last-child:not(:first-child)) {
		margin-left: auto;
		flex: none;
	}
	.none,
	.fix p,
	.switch,
	.label {
		margin: 0;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.none {
		padding: 8px;
	}
	.fix {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 10px;
		padding: 8px;
	}
	.switch {
		margin: 0 0 4px;
		padding: 0 8px 6px;
		border-bottom: 0.5px solid var(--ca-outline-subtle);
	}
	.foot {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 8px;
		padding-top: 8px;
		border-top: 0.5px solid var(--ca-outline-subtle);
	}
	.steps {
		display: flex;
		flex-wrap: wrap;
		gap: 2px;
		padding: 2px;
		border-radius: 9px;
		background: var(--ca-surface-sunken);
	}
	.steps button {
		padding: 3px 9px;
		border-radius: 7px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.steps button[aria-checked="true"] {
		background: var(--ca-surface-raised);
		color: var(--ca-text-primary);
		box-shadow: var(--ca-shadow-sm);
	}
	.fast {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		margin-left: auto;
		padding: 3px 9px;
		border-radius: 7px;
		border: 0.5px solid var(--ca-outline-subtle);
		font-size: 12px;
	}
	.fast[aria-pressed="true"] {
		background: color-mix(in oklab, var(--chat-accent, var(--ca-brand-main)) 22%, transparent);
	}
	:global(.chat-pill) {
		display: inline-flex;
		align-items: center;
		gap: 5px;
		min-width: 0;
		max-width: 100%;
		height: 24px;
		padding: 0 9px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 999px;
		line-height: 16px;
		background: none;
		font: inherit;
		font-size: 12px;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	:global(.chat-pill:hover) {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	:global(.chat-pill .name) {
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	:global(.chat-pill .extra) {
		color: var(--ca-text-secondary);
	}
</style>
