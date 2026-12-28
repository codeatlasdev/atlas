<script lang="ts" module>
	/** The name of each piece kind, for the accessible names of its colour controls (a getter: it follows the language). */
	import { m } from "#lib/i18n/m.ts";
	const PART_NAMES = {
		get hat() {
			return m.crew_workspace_crewmate_editor_hat();
		},
		get face() {
			return m.crew_workspace_crewmate_editor_face();
		},
		get tool() {
			return m.crew_workspace_crewmate_editor_tool();
		},
		get outfit() {
			return m.crew_workspace_crewmate_editor_outfit();
		},
	};
</script>

<script lang="ts">
	import {
		Dialog,
		Button,
		IconButton,
		Tabs,
		TabsList,
		TabsTrigger,
		TabsContent,
		Tooltip,
	} from "@codeatlasdev/ui";
	import {
		Crown,
		Eye,
		Glasses,
		PackageOpen,
		Palette,
		Redo2,
		RotateCcw,
		Shirt,
		Shuffle,
		Sparkles,
		Undo2,
		WandSparkles,
		Wrench,
	} from "@lucide/svelte";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import type { CrewmateState } from "#lib/crew/crewmateFace.ts";
	import ColorControl from "#lib/crew/editor/ColorControl.svelte";
	import {
		applyKit,
		emptyHistory,
		PAINT_PARTS,
		record,
		redo,
		repaint,
		sameLook,
		slotsOf,
		undo,
		withPaintOf,
	} from "#lib/crew/editor/lookEdit.ts";
	import OptionGrid from "#lib/crew/editor/OptionGrid.svelte";
	import { harmonize, SWATCHES } from "#lib/crew/editor/palette.ts";
	import { roving } from "#lib/crew/editor/roving.ts";
	import {
		EYE_STYLES,
		FACES,
		HATS,
		isPainted,
		OUTFITS,
		randomLook,
		resolvePaint,
		TOOLS,
		type CrewmateLook,
		type PaintPart,
		type PaintSlot,
	} from "#lib/crew/look.ts";
	import {
		EYE_LABELS,
		FACE_LABELS,
		HAT_LABELS,
		OUTFIT_LABELS,
		previewStates,
		ROLE_KITS,
		TOOL_LABELS,
	} from "#lib/crew/lookLabels.ts";
	import type { EquipPart } from "#lib/crew/rig.ts";
	import { errText } from "#lib/api.ts";
	import { discardGuard } from "#lib/discardGuard.ts";
	import { IS_MAC, kbd, strokesOf } from "#lib/keys.ts";

	interface Props {
		open?: boolean;
		look: CrewmateLook;
		seed: string;
		/** Save the look. A promise keeps the dialog open until it settles; a rejection stays on screen as the error. */
		onsave?: (look: CrewmateLook) => void | Promise<void>;
	}

	let { open = $bindable(false), look, seed, onsave }: Props = $props();

	// The draft is replaced, never mutated (every edit goes through `edit`), so history keeps plain snapshots of it.
	// Reset every time the dialog opens.
	let draft = $state.raw<CrewmateLook>({
		color: "#000000",
		eyes: "round",
		hat: "none",
		tool: "none",
		outfit: "none",
		face: "none",
	});
	let history = $state.raw(emptyHistory());
	let tab = $state("kits");
	let prevOpen = false;
	$effect(() => {
		if (open && !prevOpen) {
			draft = { ...look };
			history = emptyHistory();
			hover = null;
			tab = "kits";
		}
		prevOpen = open;
	});

	const STATES = $derived(previewStates());
	let preview = $state<CrewmateState>("idle");

	// Hover (or a swatch under the pointer) shows an option on the stage without picking it; leaving restores the draft.
	let hover = $state.raw<{ look: CrewmateLook; name: string } | null>(null);
	const shown = $derived(hover?.look ?? draft);
	const resolved = $derived(resolvePaint(draft));

	// Every pick pings the stage: the crewmate hops and the piece animates in (`react`), and a ring of the colour that
	// changed spreads from behind it (`ping`).
	let react = $state<{ n: number; part: EquipPart }>({ n: 0, part: "kit" });
	let ping = $state<{ n: number; color: string }>({ n: 0, color: "#000000" });

	/**
	 * The one way a look changes. `key` names the kind of edit: a burst of the same kind (arrow keys, a picker being
	 * dragged) is one undo step. `part` and `splash` are the stage's reaction, left out while a drag is in progress.
	 */
	function edit(next: CrewmateLook, o: { key: string | null; part?: EquipPart; splash?: string }) {
		history = record(history, draft, o.key, performance.now());
		draft = next;
		hover = null;
		if (o.part) react = { n: react.n + 1, part: o.part };
		if (o.splash) ping = { n: ping.n + 1, color: o.splash };
	}

	/**
	 * A piece changed for another keeps the colours painted on its slots: a person who made "the hat" gold wants the
	 * next hat gold too, and each slot has the same meaning on every piece (main, accent). Kits and Randomize are the
	 * exceptions, they bring whole looks (lookEdit.applyKit).
	 */
	function pick(part: PaintPart | "eyes", id: string) {
		edit({ ...draft, [part]: id }, { key: `piece:${part}`, part, splash: draft.color });
	}

	function paint(slot: PaintSlot, hex: string | null, final: boolean, part: EquipPart) {
		const next = repaint(draft, slot, hex);
		edit(next, {
			key: `paint:${slot}`,
			part: final ? part : undefined,
			splash: final ? (hex ?? colorOf(next, slot)) : undefined,
		});
	}

	function colorOf(l: CrewmateLook, slot: PaintSlot): string {
		return resolvePaint(l)[slot] ?? "#000000";
	}

	function pickBody(hex: string, final: boolean) {
		edit(
			{ ...draft, color: hex },
			{
				key: "paint:body",
				part: final ? "color" : undefined,
				splash: final ? hex : undefined,
			},
		);
	}

	function applyRandom(next: CrewmateLook) {
		edit(next, { key: null, part: "kit", splash: next.color });
	}

	/** Fresh pieces, body colour and eyes, every piece in its own colours. */
	const randomize = () => applyRandom(randomLook());

	/** Fresh pieces and body colour, dressed in a harmonious set of colours. */
	function surprise() {
		const base = randomLook();
		applyRandom(withPaintOf(base, harmonize(base)));
	}

	/** A new harmonious set of colours for what is worn now. */
	const remix = () => applyRandom(withPaintOf(draft, harmonize(draft)));

	const resetColors = () => applyRandom(withPaintOf(draft, undefined));

	function stepBack() {
		const r = undo(history, draft);
		if (!r) return;
		history = r.history;
		draft = r.look;
		hover = null;
		react = { n: react.n + 1, part: "kit" };
	}

	function stepForward() {
		const r = redo(history, draft);
		if (!r) return;
		history = r.history;
		draft = r.look;
		hover = null;
		react = { n: react.n + 1, part: "kit" };
	}

	function onkeydown(e: KeyboardEvent) {
		if (!open || e.defaultPrevented) return;
		const strokes = strokesOf(e);
		if (strokes.includes("cmd-z")) stepBack();
		else if (strokes.includes("shift-cmd-z") || (!IS_MAC && strokes.includes("cmd-y"))) stepForward();
		else return;
		e.preventDefault();
	}

	const changed = $derived(!sameLook(draft, look));
	const dismiss = discardGuard(
		() => changed,
		(v) => (open = v),
	);
	const hasPaint = $derived(draft.paint !== undefined);

	/** Whether the piece of a tab wears colours the person changed: the tab shows a dot. */
	function tabPainted(id: string): boolean {
		if (id === "body") return isPainted(draft, "cheeks");
		if (id === "eyes") return isPainted(draft, "eyes");
		if (id === "hat" || id === "face" || id === "tool" || id === "outfit")
			return draft[id] !== "none" && slotsOf(id).some((s) => isPainted(draft, s));
		return false;
	}

	const TABS = $derived([
		{ id: "kits", label: m.crew_workspace_editor_tab_kits(), icon: PackageOpen },
		{ id: "body", label: m.crew_workspace_editor_tab_body(), icon: Palette },
		{ id: "eyes", label: m.crew_workspace_crewmate_editor_eyes(), icon: Eye },
		{ id: "hat", label: m.crew_workspace_crewmate_editor_hat(), icon: Crown },
		{ id: "face", label: m.crew_workspace_crewmate_editor_face(), icon: Glasses },
		{ id: "tool", label: m.crew_workspace_crewmate_editor_tool(), icon: Wrench },
		{ id: "outfit", label: m.crew_workspace_crewmate_editor_outfit(), icon: Shirt },
	]);

	const swatchName = (hex: string) => SWATCHES.find((s) => s.hex === hex.toLowerCase())?.label ?? hex;

	/** Preview `look` on the stage under `name`; `null` puts the draft back. */
	function peek(next: CrewmateLook | "" | null, name = "") {
		hover = next ? { look: next, name } : null;
	}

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

{#snippet slotColor(part: PaintPart, slot: PaintSlot, label: string, name: string)}
	<ColorControl
		{label}
		{name}
		value={colorOf(draft, slot)}
		painted={isPainted(draft, slot)}
		onpick={(hex, final) => paint(slot, hex, final, part)}
		onreset={() => paint(slot, null, true, part)}
		onhover={(hex) => peek(hex && repaint(draft, slot, hex), hex ? swatchName(hex) : "")}
	/>
{/snippet}

<svelte:window {onkeydown} />

<Dialog
	bind:open={() => open, dismiss.set}
	title={m.crew_workspace_crewmate_editor_customize_look()}
	size="split"
	splitColumns="minmax(0, 1fr)"
>
	<!-- The kit Dialog leaves the page only after every animation inside it ends (presence waits on
	     getAnimations({subtree:true})). The faces breathe and blink forever, so the closed dialog never left and its
	     invisible backdrop swallowed every click. Closing turns those animations off so the exit can finish. -->
	<div class="editor" class:closing={!open}>
		<!-- ── Left: the stage ─────────────────────────────────────────────── -->
		<div class="stage-col">
			<div class="stage" style:--stage-c={shown.color}>
				<div class="caption" aria-live="polite">
					{hover ? m.crew_workspace_editor_previewing({ name: hover.name }) : ""}
				</div>
				<div class="spot" role="group" aria-label={m.crew_workspace_editor_stage()}>
					{#each [0, 1, 2, 3, 4, 5] as i (i)}<span class="mote" style:--i={i} aria-hidden="true"
						></span>{/each}
					{#if ping.n > 0}
						{#key ping.n}<span class="splash" style:--sc={ping.color} aria-hidden="true"></span>{/key}
					{/if}
					<span class="floor" aria-hidden="true"></span>
					<CrewmateFace {seed} look={shown} state={preview} size={210} track {react} />
				</div>
				<div
					class="states"
					role="radiogroup"
					aria-label={m.crew_workspace_crewmate_editor_preview_state()}
					use:roving
				>
					{#each STATES as s (s.id)}
						<button
							type="button"
							role="radio"
							aria-checked={preview === s.id}
							tabindex={preview === s.id ? 0 : -1}
							class:on={preview === s.id}
							onclick={() => (preview = s.id)}
						>
							{s.label}
						</button>
					{/each}
				</div>
			</div>

			<div class="tools">
				<div class="history">
					<Tooltip content={m.crew_workspace_editor_undo_tip({ key: kbd("cmd-z") })} side="top" delay={400}>
						{#snippet triggerChild(props)}
							<IconButton
								{...props}
								variant="ghost"
								size="sm"
								aria-label={m.common_action_undo()}
								disabled={history.past.length === 0}
								onclick={stepBack}
							>
								<Undo2 size={15} />
							</IconButton>
						{/snippet}
					</Tooltip>
					<Tooltip
						content={m.crew_workspace_editor_redo_tip({ key: kbd("shift-cmd-z") })}
						side="top"
						delay={400}
					>
						{#snippet triggerChild(props)}
							<IconButton
								{...props}
								variant="ghost"
								size="sm"
								aria-label={m.crew_workspace_editor_redo()}
								disabled={history.future.length === 0}
								onclick={stepForward}
							>
								<Redo2 size={15} />
							</IconButton>
						{/snippet}
					</Tooltip>
					<Button variant="ghost" size="sm" onclick={resetColors} disabled={!hasPaint}>
						{#snippet leading()}<RotateCcw size={13} />{/snippet}
						{m.crew_workspace_editor_reset_all()}
					</Button>
				</div>
				<div class="dice">
					<Button variant="outlined" size="sm" onclick={surprise}>
						{#snippet leading()}<Sparkles size={13} />{/snippet}
						{m.crew_workspace_editor_surprise()}
					</Button>
					<Button variant="ghost" size="sm" onclick={remix}>
						{#snippet leading()}<WandSparkles size={13} />{/snippet}
						{m.crew_workspace_editor_remix()}
					</Button>
					<Button variant="ghost" size="sm" onclick={randomize}>
						{#snippet leading()}<Shuffle size={13} />{/snippet}
						{m.crew_workspace_crewmate_editor_randomize()}
					</Button>
				</div>
			</div>
		</div>

		<!-- ── Right: one tab per part ─────────────────────────────────────── -->
		<div class="main">
			<Tabs bind:value={tab} variant="pill" class="tabs">
				<TabsList aria-label={m.crew_workspace_editor_tabs()}>
					{#each TABS as t (t.id)}
						<TabsTrigger value={t.id}>
							{#snippet icon()}<t.icon size={14} />{/snippet}
							{t.label}
							{#if tabPainted(t.id)}
								<span class="painted" aria-hidden="true"></span>
								<span class="sr">{m.crew_workspace_editor_custom_colors()}</span>
							{/if}
						</TabsTrigger>
					{/each}
				</TabsList>
				<TabsContent value={tab} class="panel">
					{#if tab === "kits"}
						<div class="kits" role="group" aria-label={m.crew_workspace_crewmate_editor_role_kits()}>
							{#each ROLE_KITS as k (k.id)}
								<button
									type="button"
									class="kit"
									onclick={() =>
										edit(applyKit(draft, k.kit), {
											key: null,
											part: "kit",
											splash: k.kit.color ?? draft.color,
										})}
									onpointerenter={(e) => e.pointerType === "mouse" && peek(applyKit(draft, k.kit), k.label)}
									onpointerleave={() => peek(null)}
								>
									<CrewmateFace {seed} look={applyKit(draft, k.kit)} state="idle" size={72} />
									<span>{k.label}</span>
								</button>
							{/each}
						</div>
					{:else if tab === "body"}
						<section class="card">
							<ColorControl
								label={m.crew_workspace_editor_tab_body()}
								name={m.crew_workspace_crewmate_editor_color()}
								value={draft.color}
								onpick={pickBody}
								onhover={(hex) => peek(hex && { ...draft, color: hex }, hex ? swatchName(hex) : "")}
							/>
						</section>
						<section class="card">
							<ColorControl
								label={m.crew_workspace_editor_cheek_color()}
								value={resolved.cheeks}
								painted={isPainted(draft, "cheeks")}
								onpick={(hex, final) => paint("cheeks", hex, final, "color")}
								onreset={() => paint("cheeks", null, true, "color")}
								onhover={(hex) => peek(hex && repaint(draft, "cheeks", hex), hex ? swatchName(hex) : "")}
							/>
						</section>
					{:else if tab === "eyes"}
						<section class="card">
							<ColorControl
								label={m.crew_workspace_editor_eye_color()}
								value={resolved.eyes}
								painted={isPainted(draft, "eyes")}
								onpick={(hex, final) => paint("eyes", hex, final, "eyes")}
								onreset={() => paint("eyes", null, true, "eyes")}
								onhover={(hex) => peek(hex && repaint(draft, "eyes", hex), hex ? swatchName(hex) : "")}
							/>
						</section>
						<OptionGrid
							label={m.crew_workspace_crewmate_editor_eyes()}
							options={EYE_STYLES}
							value={draft.eyes}
							names={EYE_LABELS}
							{seed}
							tile={(e) => ({ ...draft, eyes: e, hat: "none", face: "none" })}
							onpick={(e) => pick("eyes", e)}
							onhover={(e) => peek(e && { ...draft, eyes: e }, e ? EYE_LABELS[e] : "")}
						/>
					{:else}
						{@const part = tab as PaintPart}
						{@const [mainSlot, accentSlot] = slotsOf(part)}
						<section class="card" aria-label={m.crew_workspace_editor_colors()}>
							{#if draft[part] === "none"}
								<p class="hint">{m.crew_workspace_editor_nothing_worn()}</p>
							{:else}
								<div class="pair">
									{@render slotColor(
										part,
										mainSlot,
										m.crew_workspace_editor_main(),
										m.crew_workspace_editor_main_of({ part: PART_NAMES[part] }),
									)}
									{@render slotColor(
										part,
										accentSlot,
										m.crew_workspace_editor_accent(),
										m.crew_workspace_editor_accent_of({ part: PART_NAMES[part] }),
									)}
								</div>
							{/if}
						</section>
						{#if tab === "hat"}
							<OptionGrid
								label={m.crew_workspace_crewmate_editor_hat()}
								options={HATS}
								value={draft.hat}
								names={HAT_LABELS}
								{seed}
								tile={(h) => ({ ...draft, hat: h })}
								onpick={(h) => pick("hat", h)}
								onhover={(h) => peek(h && { ...draft, hat: h }, h ? HAT_LABELS[h] : "")}
							/>
						{:else if tab === "face"}
							<OptionGrid
								label={m.crew_workspace_crewmate_editor_face()}
								options={FACES}
								value={draft.face}
								names={FACE_LABELS}
								{seed}
								tile={(f) => ({ ...draft, face: f })}
								onpick={(f) => pick("face", f)}
								onhover={(f) => peek(f && { ...draft, face: f }, f ? FACE_LABELS[f] : "")}
							/>
						{:else if tab === "tool"}
							<OptionGrid
								label={m.crew_workspace_crewmate_editor_tool()}
								options={TOOLS}
								value={draft.tool}
								names={TOOL_LABELS}
								{seed}
								tile={(x) => ({ ...draft, tool: x })}
								onpick={(x) => pick("tool", x)}
								onhover={(x) => peek(x && { ...draft, tool: x }, x ? TOOL_LABELS[x] : "")}
							/>
						{:else}
							<OptionGrid
								label={m.crew_workspace_crewmate_editor_outfit()}
								options={OUTFITS}
								value={draft.outfit}
								names={OUTFIT_LABELS}
								{seed}
								tile={(x) => ({ ...draft, outfit: x })}
								onpick={(x) => pick("outfit", x)}
								onhover={(x) => peek(x && { ...draft, outfit: x }, x ? OUTFIT_LABELS[x] : "")}
							/>
						{/if}
					{/if}
				</TabsContent>
			</Tabs>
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

	/* The split Dialog fixes the panel's height (1100x720, less the viewport's margin) and its body stretches this to
	   it: the stage stays put on the left, only the panel of the open tab scrolls. */
	.editor {
		display: grid;
		grid-template-columns: 290px minmax(0, 1fr);
		grid-template-rows: minmax(0, 1fr);
		gap: 20px;
		height: 100%;
		min-height: 380px;
		min-width: 0;
	}

	/* ── Stage (left) ──────────────────────────────────────────────────────── */
	.stage-col {
		display: flex;
		flex-direction: column;
		gap: 10px;
		min-height: 0;
		position: sticky;
		top: 0;
		align-self: start;
	}
	@property --stage-c {
		syntax: "<color>";
		inherits: true;
		initial-value: #3d5bff;
	}
	.stage {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 8px;
		padding: 10px 10px 14px;
		border-radius: 16px;
		background:
			radial-gradient(
				ellipse 80% 60% at 50% 42%,
				color-mix(in srgb, var(--stage-c) 34%, transparent),
				transparent 72%
			),
			var(--ca-surface-sunken);
		transition: --stage-c 450ms;
		overflow: hidden;
	}
	.caption {
		min-height: 16px;
		font-size: 11px;
		color: var(--ca-text-secondary);
		text-align: center;
	}
	.spot {
		position: relative;
		width: 210px;
		height: 210px;
		display: flex;
		align-items: center;
		justify-content: center;
	}
	.floor {
		position: absolute;
		left: 50%;
		bottom: 6px;
		width: 120px;
		height: 14px;
		translate: -50% 0;
		border-radius: 50%;
		background: radial-gradient(closest-side, rgb(0 0 0 / 0.38), transparent);
	}
	.splash {
		position: absolute;
		inset: 20px;
		border-radius: 50%;
		border: 3px solid var(--sc);
		opacity: 0;
		animation: splash 650ms ease-out;
		pointer-events: none;
	}
	@keyframes splash {
		from {
			opacity: 0.85;
			transform: scale(0.55);
		}
		to {
			opacity: 0;
			transform: scale(1.35);
		}
	}
	.mote {
		position: absolute;
		left: calc(10% + var(--i) * 15%);
		bottom: 18%;
		width: 5px;
		height: 5px;
		border-radius: 50%;
		background: color-mix(in srgb, var(--stage-c) 75%, white);
		opacity: 0;
		animation: mote 5.5s ease-in-out infinite;
		animation-delay: calc(var(--i) * -0.9s);
		pointer-events: none;
	}
	@keyframes mote {
		0% {
			opacity: 0;
			transform: translateY(0) scale(0.6);
		}
		25% {
			opacity: 0.8;
		}
		100% {
			opacity: 0;
			transform: translateY(-120px) scale(1.1);
		}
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
		padding: 3px 10px;
		border-radius: 999px;
		border: 1px solid var(--ca-outline-subtle);
		background: var(--ca-surface-base);
		color: var(--ca-text-secondary);
		cursor: pointer;
		transition:
			border-color 120ms,
			background 120ms;
	}
	.states button:hover {
		border-color: var(--ca-brand-main);
	}
	.states button:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 2px;
	}
	.states button.on {
		color: var(--ca-text-primary);
		border-color: var(--ca-brand-main);
		background: color-mix(in srgb, var(--ca-brand-main) 14%, var(--ca-surface-base));
	}
	.tools {
		display: flex;
		flex-direction: column;
		gap: 4px;
		align-items: center;
	}
	.history,
	.dice {
		display: flex;
		flex-wrap: wrap;
		justify-content: center;
		align-items: center;
		gap: 2px;
	}

	/* ── Tabs and panel (right) ────────────────────────────────────────────── */
	.main {
		display: flex;
		flex-direction: column;
		min-width: 0;
		min-height: 0;
	}
	.main :global(.tabs) {
		display: flex;
		flex-direction: column;
		gap: 12px;
		min-height: 0;
		flex: 1;
	}
	.main :global(.panel) {
		display: flex;
		flex-direction: column;
		gap: 14px;
		min-height: 0;
		overflow-y: auto;
		/* Room on the right for the scrollbar and for the tile rings. */
		padding: 6px 8px 12px 6px;
	}
	.painted {
		display: inline-block;
		width: 6px;
		height: 6px;
		margin-left: 5px;
		border-radius: 50%;
		background: currentColor;
	}
	.sr {
		position: absolute;
		width: 1px;
		height: 1px;
		overflow: hidden;
		clip-path: inset(50%);
		white-space: nowrap;
	}
	.card {
		flex: none;
		padding: 12px 14px;
		border-radius: 12px;
		border: 1px solid var(--ca-outline-subtle);
		background: var(--ca-surface-sunken);
	}
	.pair {
		display: grid;
		grid-template-columns: repeat(2, minmax(0, 1fr));
		gap: 16px 20px;
	}
	.hint {
		margin: 0;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}

	/* Role kits */
	.kits {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(132px, 1fr));
		gap: 10px;
		padding: 4px;
		margin: -4px;
	}
	.kit {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 4px;
		padding: 10px 6px 8px;
		border-radius: 14px;
		border: 1.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-base);
		color: var(--ca-text-primary);
		font: inherit;
		font-size: 12px;
		cursor: pointer;
		transition:
			transform 140ms,
			border-color 140ms;
	}
	.kit:hover {
		transform: translateY(-2px);
		border-color: var(--ca-brand-main);
	}
	.kit:active {
		transform: scale(0.97);
	}
	.kit:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 2px;
	}

	@media (prefers-reduced-motion: reduce) {
		.mote,
		.splash {
			display: none;
		}
		.stage,
		.kit,
		.states button {
			transition: none;
		}
		.kit:hover {
			transform: none;
		}
	}

	/* Narrow windows: one column, the stage on top and the whole dialog scrolls. */
	@media (max-width: 899px) {
		.editor {
			grid-template-columns: minmax(0, 1fr);
			grid-template-rows: none;
			height: auto;
		}
		.stage-col {
			position: static;
		}
		.main :global(.panel) {
			overflow: visible;
		}
	}
</style>
