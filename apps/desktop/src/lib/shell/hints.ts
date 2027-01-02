/**
 * A tooltip never stays behind. The kit closes one when the pointer leaves, on blur and on Escape; a list scrolled by
 * the wheel, or a view changed by a shortcut, takes the control from under a resting pointer and none of those happen.
 * Loaded by `Tip`, once for every tooltip of the app.
 */
function closeAll(moved?: Node) {
	for (const hint of document.querySelectorAll(".ca-tooltip-content[id]")) {
		const control = document.querySelector(`[aria-describedby~="${hint.id}"]`);
		// A scroll somewhere else (a terminal, a log that follows) leaves this one where it is.
		if (control && (!moved || moved.contains(control)))
			control.dispatchEvent(new PointerEvent("pointerleave"));
	}
}

if (typeof document !== "undefined") {
	document.addEventListener("scroll", (e) => closeAll(e.target as Node), true);
	window.addEventListener(
		"keydown",
		(e) => {
			if ((e.metaKey || e.ctrlKey) && !["Meta", "Control", "Shift", "Alt"].includes(e.key)) closeAll();
		},
		true,
	);
}
