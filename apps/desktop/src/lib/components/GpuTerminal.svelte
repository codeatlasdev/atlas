<script lang="ts">
	/**
	 * Native GPU terminal tab: a DOM slot the native view is laid over, plus a hidden textarea
	 * that receives keys, IME and paste. Geometry, mouse and view sync live in `terminal/`.
	 */
	import { onMount } from "svelte";
	import { invoke } from "@tauri-apps/api/core";
	import { listen } from "@tauri-apps/api/event";
	import { Button, toast } from "@codeatlasdev/ui";
	import { ArrowDown } from "@lucide/svelte";
	import { host } from "#lib/host.ts";
	import { errText, api } from "#lib/api.ts";
	import { hostTextLoaded } from "#lib/hostText.ts";
	import type { Wire } from "#lib/hostText.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { themes } from "#lib/stores/theme.svelte.ts";
	import { prefs } from "#lib/stores/prefs.svelte.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";
	import { termFocus } from "#lib/stores/termFocus.svelte.ts";
	import { runCommand } from "#lib/keymap.svelte.ts";
	import {
		fontStep,
		keyToSend,
		nativeKey,
		producesInput,
		termAction,
		type TermAction,
	} from "#lib/termKeys.ts";
	import { IS_MAC } from "#lib/keys.ts";
	import { watchSlot } from "#lib/native/slot.ts";
	import { keepClearOfCorner } from "#lib/shell/cornerClear.ts";
	import { shellQuote } from "./terminal/geometry.ts";
	import { NativeView, listenFontFallback, termPrefs } from "./terminal/nativeView.ts";
	import { Pointer } from "./terminal/pointer.ts";
	import { SINK_REST, sinkBox, type CursorStats, type SinkBox } from "./terminal/ime.ts";
	import { restSink, sinkText } from "./terminal/sink.ts";
	import TermScrollbar from "./terminal/TermScrollbar.svelte";
	import { nearEdge } from "./terminal/scrollbar.ts";
	import TermSearchBar from "./terminal/TermSearchBar.svelte";
	import { m } from "#lib/i18n/m.ts";

	let {
		tab,
		pty,
		visible,
		focused = false,
		readonly = false,
		onLink,
		onFile,
		isFile,
		onStuck,
	}: {
		tab: string;
		pty: string;
		visible: boolean;
		focused?: boolean;
		/** Ended terminal: no keys, paste or drops reach the pty. */
		readonly?: boolean;
		onLink?: (url: string, external: boolean) => void;
		/** ⌘-click on a plain token: `true` when it named a file and was opened. */
		onFile?: (token: string) => boolean;
		/** Does this path-shaped token name a file of the worktree? Only those light up on ⌘-hover. */
		isFile?: (token: string) => boolean | Promise<boolean>;
		/** The view shows nothing new although the program runs, or shows again. */
		onStuck?: (stuck: boolean) => void;
	} = $props();

	let area: HTMLDivElement | undefined = $state();
	let input: HTMLTextAreaElement | undefined = $state();
	let searchBar: TermSearchBar | undefined = $state();

	let searchOpen = $state(false);
	let query = $state("");
	let useRegex = $state(false);
	let matchCase = $state(false);
	/** Where the viewport is up in the scrollback (`offset` lines from the bottom, 0 = at it). */
	let scroll = $state({ offset: 0, max: 0 });
	/** The pointer is on the right edge: the thumb shows there, ready to grab, at the live bottom too. */
	let onEdge = $state(false);
	/** The pointer is over a live link (⌘ held): the slot shows the pointer hand. */
	let overLink = $state(false);

	const quiet = () => {};
	const view = new NativeView(
		() => ({ tab, pty }),
		() => area,
		() => visible,
		undefined,
		undefined,
		// Never a hidden terminal: the page's focus rule hands the keyboard back to the one last pressed on.
		() => visible && input?.focus(),
	);
	const pointer = new Pointer({
		tab: () => tab,
		area: () => area,
		focusInput: () => input?.focus(),
		readonly: () => readonly,
		prefs: () => prefs.value.terminal,
		onLink: (url, external) => {
			if (onLink) onLink(url, external);
			else void api.openUrl(url).catch((err) => toast.error(errText(err)));
		},
		onFile: (token) => onFile?.(token) ?? false,
		isFile: (token) => isFile?.(token) ?? false,
		onLinkMode: (on) => (overLink = on),
	});

	onMount(() => {
		const off = listen<{ tab: string; reason: string }>("term://stuck", (e) => {
			if (e.payload.tab !== tab) return;
			// The page shows this pane and the native side had it parked: place it again.
			if (e.payload.reason === "parked") void view.sync();
			else onStuck?.(e.payload.reason !== "");
		});
		// Keys the host did not take are said, never just lost.
		const refused = listen<{ pty: string; error: Wire }>("term://input-failed", async (e) => {
			if (e.payload.pty === pty) toast.error(await hostTextLoaded(e.payload.error));
		});
		return () => [off, refused].forEach((l) => void l.then((u) => u()));
	});

	$effect(() => {
		if (focused && visible) {
			if (searchOpen) searchBar?.focus();
			else input?.focus();
		}
	});

	// A terminal that left the screen holds no keyboard, whether or not another one takes it: its view may still be
	// up for a moment (`native/handover.ts`), and what is typed must not reach the program behind it.
	$effect.pre(() => {
		if (!visible && input && document.activeElement === input) input.blur();
	});

	$effect(() => {
		void visible;
		void view.sync();
	});

	// A theme switch recolors this terminal live (reads `themes.current` so it re-runs).
	$effect(() => {
		void themes.current;
		view.recolor();
	});

	// The slot is painted with the terminal background from its very first paint (Ghostty `window-padding-color =
	// extend`; the same fallback as `termBg`, which needs the mounted element and so came a frame late). The native
	// view stays parked until its first frame is drawn (`Placement` in term/shared.rs), and the slot is all that shows until then:
	// it must be the terminal's own colour, not the webview behind it.
	const slotBg = $derived(themes.terminal?.bg ?? "var(--ca-surface-base)");

	// Padding moves the native rect: re-sync when it changes.
	$effect(() => {
		void prefs.value.terminal.padding_x;
		void prefs.value.terminal.padding_y;
		void view.sync();
	});

	// `terminal.*` settings apply live: scrollback, cursor, OSC 52.
	$effect(() => {
		void termPrefs();
		view.setPrefs();
	});

	/** Which ⌥ key is down (a chord's own event does not say), for `terminal.option_as_alt`. */
	let optionSide: "left" | "right" | null = null;

	function edge(on: boolean) {
		if (on === onEdge) return;
		onEdge = on;
		void invoke("term_thumb", { tab, held: on }).catch(quiet);
	}

	function onkeyup(e: KeyboardEvent) {
		if (e.key === "Meta") void pointer.metaChanged(false);
		if (e.code === "AltLeft" || e.code === "AltRight") optionSide = null;
		// A key the page did not take (a stray arrow) can collapse the sink's selection to a caret, which starts
		// WebKit's caret animator again (`terminal/sink.ts`).
		if (input && !e.isComposing) restSink(input);
	}

	/** Font size this terminal is at (⌘+ / ⌘− step it; a `terminal.font_size` change resets it). */
	let fontNow = prefs.value.terminal.font_size;
	$effect(() => {
		fontNow = prefs.value.terminal.font_size;
	});

	function runTermAction(a: TermAction) {
		switch (a.kind) {
			case "search":
				return openSearch();
			case "searchNext":
				return searchOpen ? searchBar?.next(a.forward) : openSearch();
			case "selectOutput":
				return void invoke("term_select_output", { tab }).catch(quiet);
			case "copy":
				return void invoke("term_copy", { tab }).catch(quiet);
			case "selectAll":
				return void invoke("term_select_all", { tab }).catch(quiet);
			case "jumpPrompt":
				return void invoke("term_jump_prompt", { tab, up: a.up }).catch(quiet);
			case "scroll":
				return void invoke("term_scroll_to", { tab, to: a.to }).catch(quiet);
			case "split":
				return runCommand(a.dir === "right" ? "pane::SplitRight" : "pane::SplitDown");
			case "font": {
				const next = fontStep(fontNow, prefs.value.terminal.font_size, a.change);
				fontNow = next;
				return void invoke("term_font", { tab, size: next }).catch(quiet);
			}
			case "clear":
				return void (!readonly && invoke("term_clear", { tab }).catch(quiet));
			case "key":
				if (!readonly)
					void invoke("term_key", {
						tab,
						key: a.name,
						shift: false,
						alt: false,
						ctrl: false,
						meta: a.meta,
					}).catch(quiet);
		}
	}

	function onkeydown(e: KeyboardEvent) {
		if (e.key === "Meta") void pointer.metaChanged(true);
		if (e.code === "AltLeft") optionSide = "left";
		else if (e.code === "AltRight") optionSide = "right";
		// ⌘ chords: Ghostty's terminal actions and the macOS line-editing keys. Other ⌘
		// chords belong to the app (menu / keymap) or arrive as paste events.
		const action = termAction(e);
		if (action) {
			e.preventDefault();
			return runTermAction(action);
		}
		// Linux: Ctrl+Shift+C / V / F (the view takes no input of its own; the page forwards).
		const chord = nativeKey(e, IS_MAC);
		if (chord) {
			e.preventDefault();
			if (chord === "search") return openSearch();
			if (chord === "copy") return runTermAction({ kind: "copy" });
			if (!readonly) void invoke("term_paste_clipboard", { tab }).catch(quiet);
			return;
		}
		if (readonly) return void (producesInput(e) && e.preventDefault());
		const send = keyToSend(e, prefs.value.terminal.option_as_alt, optionSide);
		if (!send) return;
		e.preventDefault();
		void invoke("term_key", { tab, ...send }).catch(quiet);
	}

	function oninput(e: Event) {
		if ((e as InputEvent).isComposing) return;
		const text = sinkText(input!.value);
		restSink(input!);
		if (text && !readonly)
			void invoke("term_key", { tab, key: "", text, shift: false, alt: false, ctrl: false }).catch(quiet);
	}

	/**
	 * An input method (fcitx5, ibus) is composing: WebKit runs the GTK IM context on the sink. The sink moves onto the
	 * cursor so the candidate window opens there, and the renderer draws the preedit at the cursor.
	 */
	async function oncompositionstart() {
		if (!input) return;
		const stats = await invoke<Record<string, CursorStats>>("term_stats").catch(
			() => ({}) as Record<string, CursorStats>,
		);
		const s = stats[tab];
		const box = sinkBox(s, prefs.value.terminal);
		if (box) placeSink(box);
	}

	function oncompositionupdate(e: CompositionEvent) {
		if (!readonly) void invoke("term_preedit", { tab, text: e.data ?? "" }).catch(quiet);
	}

	function oncompositionend() {
		void invoke("term_preedit", { tab, text: "" }).catch(quiet);
		placeSink(SINK_REST);
		oninput(new InputEvent("input"));
	}

	function placeSink(b: SinkBox) {
		if (!input) return;
		input.style.left = `${b.left}px`;
		input.style.top = `${b.top}px`;
		input.style.width = `${b.width}px`;
		input.style.height = `${b.height}px`;
	}

	/**
	 * Edit ▸ Copy (⌘C is a menu key equivalent: AppKit sends `copy:`, WebKit fires this event on
	 * the focused sink and the keydown never reaches the page). The selection lives in the
	 * renderer, not the DOM, so this is the one path that copies it on ⌘C.
	 */
	function oncopy(e: ClipboardEvent) {
		e.preventDefault();
		void invoke("term_copy", { tab }).catch(quiet);
	}

	/**
	 * Edit ▸ Paste: one `paste` event per ⌘V (the keydown is consumed by the menu). The event's
	 * clipboardData only has text, so a screenshot or a Finder file copy would arrive empty:
	 * the host reads the pasteboard itself (text, quoted file paths, or the image hand-off).
	 */
	function onpaste(e: ClipboardEvent) {
		e.preventDefault();
		if (!readonly) void invoke("term_paste_clipboard", { tab }).catch(quiet);
	}

	function ondragover(e: DragEvent) {
		if (!readonly && e.dataTransfer?.types.includes("text/plain")) e.preventDefault();
	}

	function ondrop(e: DragEvent) {
		const path = e.dataTransfer?.getData("text/plain");
		if (readonly || !path || e.dataTransfer?.types.includes("atlas/tab")) return;
		e.preventDefault();
		e.stopPropagation();
		void invoke("term_paste", { tab, text: shellQuote(path) }).catch(quiet);
	}

	function openSearch() {
		searchOpen = true;
		queueMicrotask(() => searchBar?.focus());
	}

	function closeSearch() {
		searchOpen = false;
		input?.focus();
	}

	onMount(() => {
		listenFontFallback();
		const focus = listen<string>("term://focus", (e) => {
			if (e.payload === tab) input?.focus();
		});
		const scrolled = listen<{ tab: string; offset: number; max: number }>("term://scrolled", (e) => {
			if (e.payload.tab !== tab) return;
			// At the bottom the scrollbar goes away: if it had the keyboard, the terminal takes it back.
			if (!e.payload.offset && area?.querySelector("[role=scrollbar]") === document.activeElement)
				input?.focus();
			scroll = { offset: e.payload.offset, max: e.payload.max };
		});
		// OSC 7: Restart reopens in the shell's current directory.
		// OSC 52 with `terminal.osc52: "ask"`: the program wants to set the clipboard.
		const osc52 = listen<{ tab: string; text: string }>("term://osc52", async (e) => {
			if (e.payload.tab !== tab) return;
			const t = e.payload.text;
			const preview = t.length > 80 ? `${t.slice(0, 80)}…` : t;
			const ok = await confirmDialog(m.workbench_term_clipboard_title(), {
				description: `${m.workbench_term_clipboard_description({ count: t.length })}\n\n${preview}`,
				confirmLabel: m.crew_chat_approval_prompt_allow(),
			});
			if (ok) void navigator.clipboard.writeText(t);
		});
		const cwd = listen<{ tab: string; cwd: string }>("term://cwd", (e) => {
			const t = e.payload.tab === tab ? ws.tab(tab) : undefined;
			if (t) t.cwd = e.payload.cwd;
		});
		const unwatch = watchSlot(area!, view.sync);
		// ⌘ pressed or released while another element has the keyboard (the sink only hears it when focused), and
		// switching away with ⌘ down (⌘-Tab never delivers the keyup): links must not stay lit.
		const meta = (down: boolean) => (e: KeyboardEvent) => e.key === "Meta" && void pointer.metaChanged(down);
		const metaDown = meta(true);
		const metaUp = meta(false);
		const blurred = () => pointer.clearHover();
		window.addEventListener("keydown", metaDown);
		window.addEventListener("keyup", metaUp);
		window.addEventListener("blur", blurred);
		// Title/exit events for the tab; bytes come over the raw stream.
		void host.ptyAttach(pty, false, false).catch(quiet);
		return () => {
			void focus.then((f) => f());
			void cwd.then((f) => f());
			void scrolled.then((f) => f());
			void osc52.then((f) => f());
			unwatch();
			window.removeEventListener("keydown", metaDown);
			window.removeEventListener("keyup", metaUp);
			window.removeEventListener("blur", blurred);
			pointer.dispose();
			if (document.activeElement === input) termFocus.on = false;
			void host.ptyDetach(pty).catch(quiet);
			void view.dispose();
		};
	});
</script>

<div class="wrap">
	{#if searchOpen}
		<TermSearchBar
			bind:this={searchBar}
			{tab}
			bind:query
			bind:useRegex
			bind:matchCase
			onclose={closeSearch}
		/>
	{/if}
	<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
	<div
		class="area"
		class:link={overLink}
		bind:this={area}
		onmousedown={pointer.mousedown}
		onmousemove={(e) => {
			if (area) edge(nearEdge(e.clientX, area.getBoundingClientRect().right));
			void pointer.mousemove(e);
		}}
		onmouseup={pointer.mouseup}
		onwheel={pointer.wheel}
		{ondragover}
		{ondrop}
		onmouseleave={() => {
			edge(false);
			pointer.clearHover();
		}}
	>
		<!-- The slot's own colour (padding around the native view); the core carves the view's hole out of it. -->
		<div class="fill" data-native-fill style:background={slotBg}></div>
		{#if scroll.offset > 0 || (onEdge && scroll.max > 0)}
			<TermScrollbar {tab} offset={scroll.offset} max={scroll.max} />
		{/if}
		{#if scroll.offset > 0}
			<div class="bottom" use:keepClearOfCorner={visible}>
				<Button
					variant="glass"
					size="sm"
					onmousedown={(e: MouseEvent) => {
						// The slot's handler would start a selection under the button, and take the keyboard.
						e.preventDefault();
						e.stopPropagation();
					}}
					onclick={() => runTermAction({ kind: "scroll", to: "bottom" })}
				>
					{#snippet leading()}<ArrowDown size={14} />{/snippet}
					{m.workbench_term_jump_bottom()}
				</Button>
			</div>
		{/if}
		<textarea
			id="term-{tab}"
			bind:this={input}
			class="sink"
			data-term-tab={tab}
			aria-label={m.crew_onboarding_engine_sign_in_terminal_input()}
			autocomplete="off"
			autocapitalize="off"
			spellcheck="false"
			{onkeydown}
			{onkeyup}
			{oninput}
			{oncompositionstart}
			{oncompositionupdate}
			{oncompositionend}
			onfocus={() => {
				termFocus.on = true;
				if (input) restSink(input);
				void invoke("term_focus", { tab, focused: true }).catch(quiet);
			}}
			onblur={() => {
				termFocus.on = false;
				void invoke("term_focus", { tab, focused: false }).catch(quiet);
			}}
			{oncopy}
			oncut={(e) => e.preventDefault()}
			{onpaste}></textarea>
	</div>
</div>

<style>
	.wrap {
		flex: 1;
		min-height: 0;
		display: flex;
		flex-direction: column;
	}
	/* The slot fills the pane in the terminal background; `terminal.padding_x/y` insets the native view inside it. */
	.area {
		position: relative;
		flex: 1;
		min-height: 0;
	}
	/* Ghostty: the hand only over a link while ⌘ is held (`Pointer` decides, per cell). */
	.bottom {
		position: absolute;
		right: 16px;
		bottom: 12px;
	}
	.fill {
		position: absolute;
		inset: 0;
		pointer-events: none;
	}
	.area.link {
		cursor: pointer;
	}
	/* Focus target for keys/IME/paste; the native view draws the terminal. It has NO area (xterm.js's helper textarea is
	   the same): a focused 1 px textarea still blinks its caret, which makes WebKit repaint and the compositor commit the
	   whole window twice a second (#774). Even with no area a focused collapsed caret keeps WebKit's caret animator and so
	   the display link running (~80 wakeups a second): the sink rests on a selected placeholder instead (`terminal/sink.ts`). */
	.sink {
		position: absolute;
		opacity: 0;
		width: 0;
		height: 0;
		padding: 0;
		border: 0;
		resize: none;
		pointer-events: none;
	}
</style>
