<script lang="ts">
	import { onMount } from "svelte";
	import { Terminal } from "@xterm/xterm";
	// xterm's own stylesheet loads with the terminal, not with the shell (#288).
	import "@xterm/xterm/css/xterm.css";
	import { FitAddon } from "@xterm/addon-fit";
	import { SearchAddon } from "@xterm/addon-search";
	import { WebLinksAddon } from "@xterm/addon-web-links";
	import { WebglAddon } from "@xterm/addon-webgl";
	import { Unicode11Addon } from "@xterm/addon-unicode11";
	import { toast } from "@codeatlasdev/ui";
	import { host } from "#lib/host.ts";
	import { errText } from "#lib/api.ts";
	import { openPtyStream } from "#lib/ptyChannel.ts";
	import { themes } from "#lib/stores/theme.svelte.ts";
	import { prefs } from "#lib/stores/prefs.svelte.ts";
	import { imeStagingKey, keepTextareaAtRest, seenHistory } from "#lib/xtermInput.ts";
	import { copyText, keyAction, pasteClipboard, pasteEvent } from "./terminal/clipboardKeys.ts";
	import { browserFontEnv, usableFamilies } from "./terminal/xtermFont.ts";
	import FindInput from "./FindInput.svelte";
	import { takeFocus } from "#lib/dom/node.ts";
	import { IS_MAC, kbd, primaryKey } from "#lib/keys.ts";
	import { fontStep, xtermKey, type XtermKey } from "#lib/termKeys.ts";
	import { runCommand } from "#lib/keymap.svelte.ts";
	import { termFocus } from "#lib/stores/termFocus.svelte.ts";
	import { ptyStream } from "#lib/ptyStream.ts";
	import { hostEvents } from "#lib/hostEventsApp.ts";
	import { m } from "#lib/i18n/m.ts";
	import { clock } from "#lib/clock.svelte.ts";

	let {
		pty,
		focused = false,
		readonly = false,
		visible = true,
		onLink,
	}: {
		pty: string;
		focused?: boolean;
		/** False while the space is parked (a neighbour): the WebGL context is released, WebKit caps them. */
		visible?: boolean;
		readonly?: boolean;
		onLink: (url: string, external: boolean) => void;
	} = $props();

	let el: HTMLDivElement;
	let term: Terminal | undefined = $state.raw();
	let fit: FitAddon | undefined;
	let search: SearchAddon | undefined;
	let webgl: WebglAddon | undefined;
	/** Hidden until the first frame is drawn at the fitted size: no 80x24 flash, no DOM-to-WebGL swap, no blank replay. */
	let drawn = $state(false);
	let searchOpen = $state(false);
	let query = $state("");
	/** Bumped when the webview finished loading fonts: the family list is resolved again and xterm re-measures. */
	let fontsLoaded = $state(0);

	/** Font size this terminal is at (⌘+ / ⌘− step it; a `terminal.font_size` change resets it). */
	let fontNow = prefs.value.terminal.font_size;

	/** The native terminal's ⌘ actions, done on xterm.js. */
	function run(t: Terminal, a: Extract<XtermKey, { run: unknown }>["run"]) {
		switch (a.kind) {
			// The alternate screen is the program's: clearing it would wipe a TUI.
			case "clear":
				return void (!readonly && t.buffer.active.type === "normal" && t.clear());
			case "font":
				fontNow = fontStep(fontNow, prefs.value.terminal.font_size, a.change);
				t.options.fontSize = fontNow;
				fit?.fit();
				return void host.ptyResize(pty, t.cols, t.rows).catch(() => {});
			case "split":
				return void runCommand(a.dir === "right" ? "pane::SplitRight" : "pane::SplitDown");
			case "scroll":
				if (a.to === "top") return t.scrollToTop();
				if (a.to === "bottom") return t.scrollToBottom();
				return t.scrollPages(a.to === "pageUp" ? -1 : 1);
		}
	}

	/** The user's font list reduced to families the webview can draw fixed-pitch, ending with `monospace` (#68). */
	function xtermFamily(css: string) {
		return usableFamilies(css, browserFontEnv());
	}

	const CURSOR_STYLE = { block: "block", bar: "bar", underline: "underline", hollow: "block" } as const;

	/** Theme colors over the surface/text vars (WebGL can't draw a transparent canvas, so bg is always real). */
	function xtermColors() {
		const css = getComputedStyle(el);
		const bg = css.getPropertyValue("--ca-surface-base").trim() || css.backgroundColor;
		const fg = css.getPropertyValue("--ca-text-primary").trim() || css.color;
		const themed = Object.fromEntries(Object.entries(themes.xterm).filter(([, v]) => v !== undefined));
		return { background: bg, foreground: fg, cursor: fg, ...themed };
	}

	/** Terminal background behind the padding: the theme's, else the surface. */
	const hostBg = $derived(themes.xterm.background ?? "var(--ca-surface-base)");

	$effect(() => {
		if (focused && visible && term) term.focus();
	});

	// A terminal that left the screen holds no keyboard, whether or not another one takes it (`GpuTerminal.svelte`).
	$effect.pre(() => {
		const held = document.activeElement;
		if (!visible && el && held instanceof HTMLElement && el.contains(held)) held.blur();
	});

	/**
	 * Dispose the WebGL addon and free its context now. xterm removes the renderer's canvas from the page and never loses
	 * the context: textures, the glyph atlas and GPU buffers live until a garbage collection finds the canvas, and WebKit
	 * caps live contexts, so closed and parked terminals piled up (study cause 6: 205 -> 1,134 MB, 725 MB after closing).
	 * The canvases are taken before `dispose` detaches them; a 2D canvas answers `null` to `webgl2`, so only the renderer's matches.
	 */
	function releaseWebgl(addon: WebglAddon) {
		const canvases = [...el.querySelectorAll("canvas")];
		addon.dispose();
		for (const c of canvases) {
			const gl = c.getContext("webgl2");
			if (gl && !gl.isContextLost()) gl.getExtension("WEBGL_lose_context")?.loseContext();
		}
	}

	/**
	 * WebGL renderer. Loaded before `open` so the very first paint is WebGL (loading it after `open` paints with the
	 * DOM renderer first, then swaps). A lost context (WebKit drops the oldest when too many are live) disposes the
	 * addon, which falls back to the DOM renderer instead of leaving a black terminal.
	 */
	function loadWebgl(t: Terminal) {
		if (webgl) return;
		try {
			const addon = new WebglAddon();
			addon.onContextLoss(() => {
				releaseWebgl(addon);
				if (webgl === addon) webgl = undefined;
			});
			t.loadAddon(addon);
			webgl = addon;
		} catch {
			// DOM renderer fallback
		}
	}

	// Each mounted space keeps its terminals: only the visible one holds a WebGL context.
	$effect(() => {
		if (!term) return;
		if (visible) loadWebgl(term);
		else if (webgl) {
			releaseWebgl(webgl);
			webgl = undefined;
		}
	});

	// A theme switch recolors open terminals; reads `themes.xterm` so the effect re-runs.
	$effect(() => {
		void themes.xterm;
		if (term) term.options.theme = xtermColors();
	});

	// `terminal.*` font and cursor settings apply live; the host refits to the new cell size.
	$effect(() => {
		const t = prefs.value.terminal;
		void fontsLoaded;
		if (!term) return;
		term.options.fontFamily = xtermFamily(t.font_family);
		term.options.fontSize = fontNow = t.font_size;
		term.options.fontWeight = t.font_thicken ? 500 : "normal";
		term.options.fontWeightBold = t.font_thicken ? 700 : "bold";
		term.options.cursorStyle = CURSOR_STYLE[t.cursor_shape];
		term.options.cursorBlink = t.blinking;
		void t.padding_x;
		void t.padding_y;
		if (fit && el.offsetWidth && el.offsetHeight) {
			fit.fit();
			void host.ptyResize(pty, term.cols, term.rows).catch(() => {});
		}
	});

	onMount(() => {
		const t = new Terminal({
			allowProposedApi: true,
			scrollback: prefs.value.terminal.max_scroll_history_lines,
			fontFamily: xtermFamily(prefs.value.terminal.font_family),
			fontSize: prefs.value.terminal.font_size,
			fontWeight: prefs.value.terminal.font_thicken ? 500 : "normal",
			fontWeightBold: prefs.value.terminal.font_thicken ? 700 : "bold",
			cursorBlink: prefs.value.terminal.blinking,
			cursorStyle: CURSOR_STYLE[prefs.value.terminal.cursor_shape],
			disableStdin: readonly,
			macOptionIsMeta: true,
			theme: xtermColors(),
		});
		term = t;
		const addon = new FitAddon();
		fit = addon;
		search = new SearchAddon();
		t.loadAddon(addon);
		t.loadAddon(search);
		t.loadAddon(new Unicode11Addon());
		t.unicode.activeVersion = "11";
		t.loadAddon(new WebLinksAddon((ev, url) => onLink(url, primaryKey(ev))));
		if (visible) loadWebgl(t);
		const offs: (() => void)[] = [];
		t.open(el);
		// Capture, on xterm's parent: its own paste handlers read the text only, so an image never arrived.
		const paste = (e: ClipboardEvent) => !readonly && pasteEvent(t, e);
		el.addEventListener("paste", paste, true);
		offs.push(() => el.removeEventListener("paste", paste, true));
		// macOS: a focused terminal keeps ⌘K, ⌘+ ⌘− ⌘0 and ⇧⌘D from the app and the menu, as the native one does
		// (`data-term-tab`, `termFocus`); Edit ▸ Select All arrives as an event.
		const sink = IS_MAC ? t.textarea : undefined;
		if (sink) sink.dataset.termTab = pty;
		const held = (on: boolean) => () => (termFocus.on = on);
		const focusIn = held(true);
		const focusOut = held(false);
		sink?.addEventListener("focus", focusIn);
		sink?.addEventListener("blur", focusOut);
		const selectAll = (e: Event) => {
			e.preventDefault();
			t.selectAll();
		};
		el.addEventListener("atlas:select-all", selectAll);
		offs.push(() => {
			if (sink && document.activeElement === sink) termFocus.on = false;
			sink?.removeEventListener("focus", focusIn);
			sink?.removeEventListener("blur", focusOut);
			el.removeEventListener("atlas:select-all", selectAll);
		});
		// `el` is laid out: fit now, not after the attach answers (that painted the first frames at 80x24, then reflowed).
		if (el.offsetWidth && el.offsetHeight) addon.fit();
		// A resting page (hidden, or blurred past the clock's grace) keeps parsing but draws nothing: xterm pauses its renderer
		// while its screen is not intersecting the viewport (`display: none` is not), and redraws once on the way back.
		const gate = (resting: boolean) => t.element?.style.setProperty("display", resting ? "none" : "");
		gate(clock.resting);
		offs.push(clock.onRest(gate));
		const firstRender = t.onRender(() => {
			firstRender.dispose();
			drawn = true;
		});
		// Linux dead keys: xterm re-sends its hidden textarea (issue #23), see `xtermInput.ts`.
		const input = keepTextareaAtRest(t);
		t.attachCustomKeyEventHandler((e) => {
			if (imeStagingKey(e, input.composing())) return false;
			// Linux clipboard keys: Ctrl+Shift+C/V, and Ctrl+C while text is selected (issue #28).
			const clip = keyAction(e, { mac: IS_MAC, hasSelection: t.hasSelection() });
			if (clip) {
				e.preventDefault();
				if (clip === "copy") void copyText(t.getSelection());
				else if (clip === "paste" && !readonly)
					void pasteClipboard(t, () => toast.error(m.workbench_term_paste_denied({ key: kbd("cmd-v") })));
				return false;
			}
			if (e.type !== "keydown") return true;
			const action = xtermKey(e, t.hasSelection(), IS_MAC);
			if (action && typeof action === "object") {
				e.preventDefault();
				if ("run" in action) run(t, action.run);
				else if (!readonly) void host.ptyWrite(pty, action.send).catch(() => {});
				return false;
			}
			switch (action) {
				case "search":
					searchOpen = true;
					return false;
				case "copy":
					void navigator.clipboard.writeText(t.getSelection());
					t.clearSelection();
					e.preventDefault();
					return false;
				// The browser's own paste follows; xterm's paste handler sends the text.
				case "paste":
				// App shortcuts (⌘T, ⌘W, ⌘\ …; Ctrl+Shift+P, Ctrl+Tab … off macOS) reach the window handler.
				case "app":
					return false;
				case "shiftEnter":
					void host.ptyWrite(pty, "\x1b[13;2u");
					return false;
			}
			return true;
		});
		let alive = true;
		// A webfont still loading was measured on its fallback: redo the list (and the cell) once they are ready.
		void document.fonts?.ready.then(() => {
			if (alive) fontsLoaded++;
		});
		// `terminal.copy_on_select`: selecting copies, as in the GPU terminal (the selection is not a DOM
		// selection, so the webview never puts it on the clipboard by itself).
		const sel = t.onSelectionChange(() => {
			if (!IS_MAC && prefs.value.terminal.copy_on_select && t.hasSelection()) void copyText(t.getSelection());
		});
		offs.push(() => sel.dispose());
		const history = seenHistory(t);
		const stream = ptyStream({
			open: (f) => openPtyStream(pty, f),
			attached: () => {
				fit?.fit();
				return host.ptyResize(pty, t.cols, t.rows);
			},
			write: (b, replay, done, seen) => {
				if (!replay) return history.write(b, seen, done);
				// Fresh buffer behind a hidden host: the reset's blank frame is never on screen.
				history.write(b, seen, () => {
					done();
					// xterm parses later, also after `dispose`, and `refresh` then crashes its DOM renderer.
					if (!alive) return;
					const render = t.onRender(() => {
						render.dispose();
						drawn = true;
					});
					t.refresh(0, t.rows - 1);
				});
			},
			reset: () => {
				drawn = false;
				t.reset();
			},
		});
		offs.push(() => stream.dispose());
		// One page-wide listener each (`hostEvents.ts`), not two per terminal.
		offs.push(hostEvents.onReconnected(() => stream.reattach()));
		// hostd stopped feeding this view because it did not read (a hidden webview): the replay redraws it.
		offs.push(hostEvents.onDropped(pty, () => stream.reattach()));
		if (!readonly)
			t.onData((d) => {
				if (!history.answersAgain(d)) void host.ptyWrite(pty, d).catch((e) => toast.error(errText(e)));
			});
		let timer: number | undefined;
		const ro = new ResizeObserver(() => {
			clearTimeout(timer);
			timer = window.setTimeout(() => {
				if (!el.offsetWidth || !el.offsetHeight) return;
				addon.fit();
				void host.ptyResize(pty, t.cols, t.rows).catch(() => {});
			}, 50);
		});
		ro.observe(el);
		return () => {
			alive = false;
			input.stop();
			ro.disconnect();
			clearTimeout(timer);
			offs.forEach((u) => u());
			void host.ptyDetach(pty).catch(() => {});
			if (webgl) releaseWebgl(webgl);
			webgl = undefined;
			t.dispose();
		};
	});

	function find(dir: 1 | -1) {
		if (!query) return;
		if (dir > 0) search?.findNext(query);
		else search?.findPrevious(query);
	}
</script>

<div class="wrap">
	{#if searchOpen}
		<div class="search">
			<FindInput
				{@attach takeFocus}
				placeholder={m.logs_search_bar_find()}
				bind:value={query}
				oninput={() => find(1)}
				onkeydown={(e) => {
					if (e.key === "Enter") find(e.shiftKey ? -1 : 1);
					if (e.key === "Escape") {
						searchOpen = false;
						search?.clearDecorations();
						term?.focus();
					}
				}}
			/>
		</div>
	{/if}
	<div
		class="xterm-host"
		bind:this={el}
		style:background={hostBg}
		style:visibility={drawn ? undefined : "hidden"}
		style:padding="{prefs.value.terminal.padding_y}px {prefs.value.terminal.padding_x}px"
	></div>
</div>

<style>
	.wrap {
		position: relative;
		flex: 1;
		min-height: 0;
		display: flex;
		background: var(--ca-surface-base);
	}
	.xterm-host {
		flex: 1;
		min-width: 0;
		min-height: 0;
	}
	.search {
		position: absolute;
		top: 6px;
		right: 14px;
		z-index: 5;
	}
</style>
