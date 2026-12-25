/**
 * An Escape that a layer of a modal took must not also reach the webview's own close request. The kit stops the
 * keydown's propagation but does not prevent its default, so a Chromium webview (WebView2) then closes dialogs by
 * itself: the question just asked, and on a second press the dialog under it, with what was typed.
 *
 * `cancelBubble` is that "the kit took it". The listener joins the document after the kit's (both follow the layer
 * stack, and `layerchange` is announced after the kit listens), so it runs after it.
 */
const keep = (e: KeyboardEvent) => {
	if (e.key === "Escape" && e.cancelBubble) e.preventDefault();
};

if (typeof document !== "undefined")
	document.addEventListener("layerchange", (e) => {
		if ((e as CustomEvent<{ modal: boolean }>).detail.modal) document.addEventListener("keydown", keep, true);
		else document.removeEventListener("keydown", keep, true);
	});
