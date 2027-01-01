<script lang="ts">
	/** Settings ▸ Agent dock: where the bar is, what it lists and its hotkeys. */
	import { holdKeys } from "#lib/modalOpen.ts";
	import { Button, SegmentedControl, Switch, toast } from "@codeatlasdev/ui";
	import { X } from "@lucide/svelte";
	import { invoke } from "@tauri-apps/api/core";
	import IconAction from "#lib/components/IconAction.svelte";
	import { listen } from "@tauri-apps/api/event";
	import { onMount } from "svelte";
	import { errText } from "#lib/api.ts";
	import { useHold } from "#lib/settings/hold.ts";
	import type { DockPrefs } from "#lib/dock.ts";
	import { dockKeyFrom } from "#lib/dockKey.ts";
	import { IS_MAC, kbd } from "#lib/keys.ts";
	import LoadError from "#lib/settings/LoadError.svelte";
	import Group from "#lib/settings/Group.svelte";
	import Row from "#lib/settings/Row.svelte";
	import { m } from "#lib/i18n/m.ts";

	type Field = "summon" | "toggle";

	let prefs = $state<DockPrefs | null>(null);
	let recording = $state<Field | null>(null);
	let loadError = $state<string | null>(null);

	const load = () =>
		invoke<DockPrefs>("dock_prefs").then(
			(p) => ((prefs = p), (loadError = null)),
			(e) => (loadError = errText(e)),
		);

	const hold = useHold();
	onMount(() => {
		hold(load());
		// The bar was dragged, or hidden by its menu or key, while this page is open.
		const off = listen<DockPrefs>("dock://prefs", (e) => (prefs = e.payload));
		return () => void off.then((f) => f());
	});

	/** Apply and save through Rust: it checks the key, registers it with the system, and only then writes it. */
	async function save(next: DockPrefs) {
		try {
			prefs = await invoke<DockPrefs>("dock_prefs_set", { prefs: next });
		} catch (e) {
			toast.error(errText(e));
		}
	}

	$effect(() => (recording ? holdKeys() : undefined));

	function record(e: KeyboardEvent) {
		if (!recording || !prefs) return;
		e.preventDefault();
		e.stopPropagation();
		const r = dockKeyFrom(e, IS_MAC);
		if (r.kind === "wait") return;
		if (r.kind === "refuse") return void toast.info(r.reason);
		const field = recording;
		recording = null;
		if (r.kind === "stroke") void save({ ...prefs, [field]: r.stroke });
	}
</script>

<svelte:window onkeydowncapture={record} />

{#snippet flag(label: string, key: "enabled" | "autoHide" | "listChats" | "listCrewmates")}
	<Switch
		aria-label={label}
		checked={prefs![key]}
		onchange={(on) => prefs && save({ ...prefs, [key]: on })}
	/>
{/snippet}

{#if loadError}<LoadError what="dock" error={loadError} onretry={load} />{/if}

<Group title={m.settings_general_dock_agent_dock()}>
	{#if prefs}
		<Row
			id="dock-enabled"
			label={m.settings_general_dock_show_the_dock()}
			description={m.settings_general_dock_keep_the_bar_on_screen()}
		>
			{@render flag(m.settings_general_dock_show_the_dock(), "enabled")}
		</Row>
		<Row
			id="dock-edge"
			label={m.settings_general_dock_edge()}
			description={m.settings_general_dock_edge_about()}
		>
			<SegmentedControl
				aria-label={m.settings_general_dock_edge()}
				size="sm"
				value={prefs.edge}
				items={[
					{ value: "left", label: m.settings_general_dock_edge_left() },
					{ value: "right", label: m.settings_general_dock_edge_right() },
					{ value: "bottom", label: m.settings_general_dock_edge_bottom() },
				]}
				onchange={(v) => prefs && save({ ...prefs, edge: v as DockPrefs["edge"] })}
			/>
		</Row>
		<Row
			id="dock-size"
			label={m.settings_general_dock_size()}
			description={m.settings_general_dock_size_about()}
		>
			<SegmentedControl
				aria-label={m.settings_general_dock_size()}
				size="sm"
				value={prefs.size}
				items={[
					{ value: "small", label: m.settings_general_dock_size_small() },
					{ value: "medium", label: m.settings_general_dock_size_medium() },
					{ value: "large", label: m.settings_general_dock_size_large() },
				]}
				onchange={(v) => prefs && save({ ...prefs, size: v as DockPrefs["size"] })}
			/>
		</Row>
		<Row
			id="dock-auto-hide"
			label={m.settings_general_dock_auto_hide()}
			description={m.settings_general_dock_auto_hide_about()}
		>
			{@render flag(m.settings_general_dock_auto_hide(), "autoHide")}
		</Row>
	{/if}
</Group>

<Group title={m.settings_general_dock_who()}>
	{#if prefs}
		<Row
			id="dock-lists-chats"
			label={m.settings_general_dock_list_chats()}
			description={m.settings_general_dock_list_chats_about()}
		>
			{@render flag(m.settings_general_dock_list_chats(), "listChats")}
		</Row>
		<Row
			id="dock-lists-crewmates"
			label={m.settings_general_dock_list_crewmates()}
			description={m.settings_general_dock_list_crewmates_about()}
		>
			{@render flag(m.settings_general_dock_list_crewmates(), "listCrewmates")}
		</Row>
	{/if}
</Group>

<Group title={m.settings_capture_group_hotkeys()}>
	{#if prefs}
		<Row
			id="dock-hotkey"
			label={m.settings_general_dock_message_an_agent()}
			description={m.settings_general_dock_opens_the_last_agent()}
		>
			<Button
				size="sm"
				variant={recording === "summon" ? "filled" : "outlined"}
				onclick={() => (recording = recording === "summon" ? null : "summon")}
			>
				{recording === "summon"
					? m.settings_capture_key_press()
					: prefs.summon
						? kbd(prefs.summon)
						: m.settings_capture_key_not_set()}
			</Button>
			{#if prefs.summon && recording !== "summon"}
				<IconAction
					label={m.settings_capture_key_clear()}
					icon={X}
					onclick={() => prefs && save({ ...prefs, summon: "" })}
				/>
			{/if}
		</Row>
		<Row
			id="dock-toggle-hotkey"
			label={m.settings_general_dock_hide_or_show_the_dock()}
			description={m.settings_general_dock_works_even_while_the_dock()}
		>
			<Button
				size="sm"
				variant={recording === "toggle" ? "filled" : "outlined"}
				onclick={() => (recording = recording === "toggle" ? null : "toggle")}
			>
				{recording === "toggle"
					? m.settings_capture_key_press()
					: prefs.toggle
						? kbd(prefs.toggle)
						: m.settings_capture_key_not_set()}
			</Button>
			{#if prefs.toggle && recording !== "toggle"}
				<IconAction
					label={m.settings_capture_key_clear()}
					icon={X}
					onclick={() => prefs && save({ ...prefs, toggle: "" })}
				/>
			{/if}
		</Row>
	{/if}
</Group>
