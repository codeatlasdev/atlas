<script lang="ts">
	import { Dialog, Button } from "@codeatlasdev/ui";
	import { Shuffle } from "@lucide/svelte";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import type { CrewmateState } from "#lib/crew/crewmateFace.ts";
	import {
		CREWMATE_COLORS,
		EYE_STYLES,
		FACES,
		HATS,
		OUTFITS,
		randomLook,
		TOOLS,
		type CrewmateLook,
	} from "#lib/crew/look.ts";
	import {
		EYE_LABELS,
		FACE_LABELS,
		HAT_LABELS,
		OUTFIT_LABELS,
		ROLE_KITS,
		TOOL_LABELS,
	} from "#lib/crew/lookLabels.ts";
	import type { EquipPart } from "#lib/crew/rig.ts";
	import { errText } from "#lib/api.ts";
	import { m } from "#lib/i18n/m.ts";

	interface Props {
		open?: boolean;
		look: CrewmateLook;
		seed: string;
		/** Save the look. A promise keeps the dialog open until it settles; a rejection stays on screen as the error. */
		onsave?: (look: CrewmateLook) => void | Promise<void>;
	}

	let { open = $bindable(false), look, seed, onsave }: Props = $props();

	// Internal draft — reset every time the modal opens.
	let draft = $state<CrewmateLook>({
		color: "#000000",
		eyes: "round",
		hat: "none",
		tool: "none",
		outfit: "none",
		face: "none",
	});
	let prevOpen = false;
	$effect(() => {
		if (open && !prevOpen) draft = { ...look };
		prevOpen = open;
	});

	const STATES: { id: CrewmateState; label: string }[] = $derived([
		{ id: "idle", label: m.crew_workspace_status_idle() },
		{ id: "working", label: m.crew_chat_header_working() },
		{ id: "needs_you", label: m.crew_chat_header_needs_you() },
		{ id: "offline", label: m.crew_workspace_status_offline() },
	]);
	let preview = $state<CrewmateState>("idle");

	// Every change to the look pings the preview: the crewmate hops and the new piece animates in.
	let react = $state<{ n: number; part: EquipPart }>({ n: 0, part: "kit" });
	function equip(part: EquipPart, next: Partial<CrewmateLook>) {
		draft = { ...draft, ...next };
		react = { n: react.n + 1, part };
	}

	const changed = $derived(
		draft.color !== look.color ||
			draft.eyes !== look.eyes ||
			draft.hat !== look.hat ||
			draft.tool !== look.tool ||
			draft.outfit !== look.outfit ||
			draft.face !== look.face,
	);

	let saving = $state(false);
	let saveError = $state("");
	$effect(() => {
		if (open) saveError = "";
	});

	/** The dialog closes once the look is saved, never before: a refused save keeps the edit and says why. */
	async function handleSave() {
		if (saving) return;
		saving = true;
		saveError = "";
		try {
			await onsave?.(draft);
			open = false;
		} catch (e) {
			saveError = errText(e);
		} finally {
			saving = false;
		}
	}
</script>

<Dialog bind:open title={m.crew_workspace_crewmate_editor_customize_look()} size="xl">
	<!-- The kit Dialog leaves the page only after every animation inside it ends (presence waits on
	     getAnimations({subtree:true})). The faces breathe and blink forever, so the closed dialog never left and its
	     invisible backdrop swallowed every click. Closing turns those animations off so the exit can finish. -->
	<div class="editor" class:closing={!open}>
		<!-- ── Left: live preview ──────────────────────────────────────────── -->
		<div class="stage">
			<div class="face-wrap">
				<CrewmateFace {seed} look={draft} state={preview} size={180} track {react} />
			</div>
			<div class="states" role="radiogroup" aria-label={m.crew_workspace_crewmate_editor_preview_state()}>
				{#each STATES as s (s.id)}
					<button
						role="radio"
						aria-checked={preview === s.id}
						class:on={preview === s.id}
						onclick={() => (preview = s.id)}
					>
						{s.label}
					</button>
				{/each}
			</div>
			<Button
				variant="ghost"
				size="sm"
				onclick={() => {
					draft = randomLook();
					react = { n: react.n + 1, part: "kit" };
				}}
			>
				<Shuffle size={13} />
				{m.crew_workspace_crewmate_editor_randomize()}
			</Button>
		</div>

		<!-- ── Right: options ─────────────────────────────────────────────── -->
		<div class="options">
			<section>
				<h4>{m.crew_workspace_crewmate_editor_role_kits()}</h4>
				<div class="kits">
					{#each ROLE_KITS as k (k.id)}
						<button class="kit" onclick={() => equip("kit", k.kit)}>{k.label}</button>
					{/each}
				</div>
			</section>

			<section>
				<h4>{m.crew_workspace_crewmate_editor_color()}</h4>
				<div class="swatches" role="radiogroup" aria-label={m.crew_workspace_crewmate_editor_color()}>
					{#each CREWMATE_COLORS as c (c)}
						<button
							role="radio"
							aria-checked={draft.color === c}
							aria-label={c}
							class="swatch"
							class:on={draft.color === c}
							style:background={c}
							onclick={() => equip("color", { color: c })}
						></button>
					{/each}
					<label
						class="swatch custom"
						class:on={!CREWMATE_COLORS.includes(draft.color as never)}
						title={m.crew_workspace_crewmate_editor_custom_color()}
					>
						<input
							type="color"
							aria-label={m.crew_workspace_crewmate_editor_custom_color()}
							value={draft.color}
							oninput={(e) => equip("color", { color: e.currentTarget.value })}
						/>
					</label>
				</div>
			</section>

			<section>
				<h4>{m.crew_workspace_crewmate_editor_eyes()}</h4>
				<div class="grid" role="radiogroup" aria-label={m.crew_workspace_crewmate_editor_eyes()}>
					{#each EYE_STYLES as e (e)}
						<button
							role="radio"
							aria-checked={draft.eyes === e}
							class="tile"
							class:on={draft.eyes === e}
							onclick={() => equip("eyes", { eyes: e })}
						>
							<CrewmateFace
								{seed}
								look={{ ...draft, eyes: e, hat: "none", face: "none" }}
								state="idle"
								size={52}
							/>
							<span>{EYE_LABELS[e]}</span>
						</button>
					{/each}
				</div>
			</section>

			<section>
				<h4>{m.crew_workspace_crewmate_editor_hat()}</h4>
				<div class="grid" role="radiogroup" aria-label={m.crew_workspace_crewmate_editor_hat()}>
					{#each HATS as h (h)}
						<button
							role="radio"
							aria-checked={draft.hat === h}
							class="tile"
							class:on={draft.hat === h}
							onclick={() => equip("hat", { hat: h })}
						>
							<CrewmateFace {seed} look={{ ...draft, hat: h }} state="idle" size={52} />
							<span>{HAT_LABELS[h]}</span>
						</button>
					{/each}
				</div>
			</section>

			<section>
				<h4>{m.crew_workspace_crewmate_editor_face()}</h4>
				<div class="grid" role="radiogroup" aria-label={m.crew_workspace_crewmate_editor_face()}>
					{#each FACES as f (f)}
						<button
							role="radio"
							aria-checked={draft.face === f}
							class="tile"
							class:on={draft.face === f}
							onclick={() => equip("face", { face: f })}
						>
							<CrewmateFace {seed} look={{ ...draft, face: f }} state="idle" size={52} />
							<span>{FACE_LABELS[f]}</span>
						</button>
					{/each}
				</div>
			</section>

			<section>
				<h4>{m.crew_workspace_crewmate_editor_tool()}</h4>
				<div class="grid" role="radiogroup" aria-label={m.crew_workspace_crewmate_editor_tool()}>
					{#each TOOLS as x (x)}
						<button
							role="radio"
							aria-checked={draft.tool === x}
							class="tile"
							class:on={draft.tool === x}
							onclick={() => equip("tool", { tool: x })}
						>
							<CrewmateFace {seed} look={{ ...draft, tool: x }} state="idle" size={52} />
							<span>{TOOL_LABELS[x]}</span>
						</button>
					{/each}
				</div>
			</section>

			<section>
				<h4>{m.crew_workspace_crewmate_editor_outfit()}</h4>
				<div class="grid" role="radiogroup" aria-label={m.crew_workspace_crewmate_editor_outfit()}>
					{#each OUTFITS as x (x)}
						<button
							role="radio"
							aria-checked={draft.outfit === x}
							class="tile"
							class:on={draft.outfit === x}
							onclick={() => equip("outfit", { outfit: x })}
						>
							<CrewmateFace {seed} look={{ ...draft, outfit: x }} state="idle" size={52} />
							<span>{OUTFIT_LABELS[x]}</span>
						</button>
					{/each}
				</div>
			</section>
		</div>
	</div>

	{#snippet actions()}
		{#if saveError}<span class="save-error" role="alert">{saveError}</span>{/if}
		<Button variant="ghost" onclick={() => (open = false)} disabled={saving}>
			{m.common_action_cancel()}
		</Button>
		<Button disabled={!changed || saving} onclick={() => void handleSave()}>
			{saving ? m.common_state_saving() : m.common_action_save()}
		</Button>
	{/snippet}
</Dialog>

<style>
	.save-error {
		margin-right: auto;
		align-self: center;
		font-size: 12px;
		color: var(--ca-semantic-error, #ef4444);
	}
	.editor.closing :global(*) {
		animation: none !important;
		transition: none !important;
	}
	/* Inset from the dialog's edges: the kit Dialog body has no side padding at this size, and the preview and the
	   last tile column sat flush against the frame. */
	.editor {
		display: grid;
		grid-template-columns: 220px 1fr;
		gap: 28px;
		align-items: start;
		padding: 4px 24px 20px;
	}

	/* ── Stage (left) ──────────────────────────────────────────────────────── */
	.stage {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 16px;
		padding: 28px 16px 20px;
		border-radius: 14px;
		background: var(--ca-surface-sunken);
	}

	.face-wrap {
		/* Stable bounding box so the column doesn't jump between states */
		width: 180px;
		height: 180px;
		display: flex;
		align-items: center;
		justify-content: center;
	}

	.states {
		display: flex;
		flex-wrap: wrap;
		justify-content: center;
		gap: 4px;
	}

	.states button {
		font: inherit;
		font-size: 11px;
		padding: 3px 9px;
		border-radius: 999px;
		border: 1px solid var(--ca-outline-subtle);
		background: none;
		color: var(--ca-text-secondary);
		cursor: pointer;
		transition: border-color 100ms;
	}

	.states button.on {
		color: var(--ca-text-primary);
		border-color: var(--ca-brand-main);
	}

	/* ── Options (right) ───────────────────────────────────────────────────── */
	.options {
		display: flex;
		flex-direction: column;
		gap: 20px;
		min-width: 0;
	}

	section {
		display: flex;
		flex-direction: column;
		gap: 8px;
	}

	h4 {
		margin: 0;
		font-size: 12px;
		font-weight: 600;
		color: var(--ca-text-secondary);
	}

	/* Role kits */
	.kits {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
	}
	.kit {
		font: inherit;
		font-size: 12px;
		padding: 5px 12px;
		border-radius: 999px;
		border: 1px solid var(--ca-outline-subtle);
		background: var(--ca-surface-base);
		color: var(--ca-text-primary);
		cursor: pointer;
		transition:
			transform 120ms,
			border-color 120ms;
	}
	.kit:hover {
		transform: translateY(-1px);
		border-color: var(--ca-brand-main);
	}
	.kit:active {
		transform: scale(0.96);
	}

	/* Color swatches */
	.swatches {
		display: flex;
		flex-wrap: wrap;
		gap: 8px;
	}

	.swatch {
		width: 26px;
		height: 26px;
		border-radius: 50%;
		border: 2px solid transparent;
		outline: 2px solid transparent;
		padding: 0;
		cursor: pointer;
		transition: transform 120ms;
	}

	.swatch:hover {
		transform: scale(1.12);
	}

	.swatch.on {
		outline-color: var(--ca-brand-main);
		border-color: var(--ca-surface-base);
	}

	.custom {
		position: relative;
		overflow: hidden;
		background: conic-gradient(red, yellow, lime, cyan, blue, magenta, red);
		cursor: pointer;
	}

	.custom input {
		position: absolute;
		inset: 0;
		opacity: 0;
		cursor: pointer;
	}

	/* Eyes / Hat / Face / Tool / Outfit tile grids */
	.grid {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(76px, 1fr));
		gap: 8px;
		/* Each grid scrolls independently if it overflows; the modal never scrolls. The inner padding keeps a
		   selected tile's outline and its hover lift from being clipped by the scroll box. */
		overflow-y: auto;
		max-height: 200px;
		padding: 4px;
		margin: -4px;
	}

	.tile {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 4px;
		padding: 8px 4px 6px;
		border-radius: 10px;
		border: 1.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-base);
		color: var(--ca-text-secondary);
		font: inherit;
		font-size: 11px;
		cursor: pointer;
		transition:
			transform 120ms,
			border-color 120ms;
	}

	.tile:hover {
		transform: translateY(-2px);
	}

	.tile.on {
		border-color: var(--ca-brand-main);
		color: var(--ca-text-primary);
	}
</style>
