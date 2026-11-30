/**
 * Windows 11 shows the snap-layout flyout over a maximize button only when the window answers the hit test over it with
 * `HTMAXBUTTON`, and the page draws that button (`WindowControls.svelte`). So the page tells Rust where it is
 * (`snap_max_rect`, `crates/atlas-desktop/src/snap_win.rs`) and Rust puts a native window over it that answers. Why a
 * native window and not a WebView2 setting: docs/desktop.md, "Windows: the title bar and snap layouts".
 *
 * The rectangle is what the page measures (CSS px in the viewport, which is the window's client area) with the device
 * pixel ratio of that moment (page zoom and the monitor's scale both land in it); Rust converts, this file never scales.
 * No Tauri import: `invoke` is injected, so it is unit-testable.
 */

export type MaxRect = { x: number; y: number; w: number; h: number; dpr: number };

type Invoke = (cmd: string, args: { rect: MaxRect | null }) => Promise<unknown>;

export interface MaxWatch {
	/** The page's maximize button, or null while it is not rendered. */
	button: () => Element | null;
	invoke: Invoke;
	/** Full screen has no caption buttons at all. */
	fullscreen: () => Promise<boolean>;
}

/** The mouse over the native window, as the page draws it: that window takes every mouse event, so `:hover` never fires. */
export type MaxState = "none" | "hover" | "press";

/** What Rust's `snap://max` events do to the button's look. An event that is not one of these changes nothing. */
export function maxButtonState(state: MaxState, event: string): MaxState {
	switch (event) {
		case "enter":
			return "hover";
		case "down":
			return "press";
		// The release maximizes or restores; the pointer is still on the button.
		case "up":
			return "hover";
		case "leave":
			return "none";
		default:
			return state;
	}
}

/**
 * Report the button's rectangle now and every time it can change: the window resizing (a zoom or a move to a monitor
 * with another scale lands here too), the language (`<html lang dir>`: right-to-left moves the buttons), the button's own
 * box, and the ratio itself. A rectangle equal to the last one that reached Rust is not sent again; one that failed to
 * reach it is, on the next change. `null` = no button on screen (not rendered, empty box, full screen, stopped).
 * Returns the stop function.
 */
export function watchMaximizeRect(opts: MaxWatch): () => void {
	let stopped = false;
	let seq = 0;
	let last: string | undefined;

	const measure = (): MaxRect | null => {
		const r = opts.button()?.getBoundingClientRect();
		if (!r || r.width <= 0 || r.height <= 0) return null;
		return { x: r.x, y: r.y, w: r.width, h: r.height, dpr: window.devicePixelRatio || 1 };
	};

	async function report(): Promise<void> {
		const mine = ++seq;
		// Measured after the await: the layout the report describes is the one standing when it is sent.
		const full = await opts.fullscreen().catch(() => false);
		if (stopped || mine !== seq) return;
		await send(full ? null : measure());
	}

	async function send(rect: MaxRect | null): Promise<void> {
		const key = JSON.stringify(rect);
		if (key === last) return;
		last = key;
		try {
			await opts.invoke("snap_max_rect", { rect });
		} catch {
			// Rust did not get it (the window is not ready, or not Windows 11): ask again on the next change.
			last = undefined;
		}
	}

	const onChange = () => void report();
	window.addEventListener("resize", onChange);
	const lang = new MutationObserver(onChange);
	lang.observe(document.documentElement, { attributes: true, attributeFilter: ["lang", "dir"] });
	// Happy-dom (tests) and old engines may lack these; a missing one only loses its own trigger.
	const box = typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(onChange);
	const watched = opts.button();
	if (watched) box?.observe(watched);
	// A monitor with another scale changes the ratio, and a media query on the exact ratio is the event for it.
	let ratio: MediaQueryList | undefined;
	const onRatio = () => {
		onChange();
		listenRatio();
	};
	function listenRatio() {
		ratio?.removeEventListener("change", onRatio);
		ratio = window.matchMedia?.(`(resolution: ${window.devicePixelRatio}dppx)`);
		ratio?.addEventListener("change", onRatio);
	}
	listenRatio();

	void report();

	return () => {
		stopped = true;
		window.removeEventListener("resize", onChange);
		lang.disconnect();
		box?.disconnect();
		ratio?.removeEventListener("change", onRatio);
		void send(null);
	};
}
