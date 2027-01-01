/**
 * Owns: what a click does inside what a crewmate wrote (replies and the message being written). A link opens in the
 * browser and never navigates the app window; a code block's copy button copies its code. Both are delegated from the row,
 * since the text is HTML the renderer made (`renderReply`). Nothing here trusts the text: a link the renderer let through is
 * http(s) or mailto, and the app's `open_url` accepts no other.
 */
import { toast } from "@codeatlasdev/ui";
import { marked } from "#lib/shell/notice.svelte.ts";
import { api, errText } from "#lib/api.ts";
import { m } from "#lib/i18n/m.ts";
import { tableCopy, writeClipboard } from "#lib/chat/copy.ts";

function onclick(e: MouseEvent): void {
	const from = e.target instanceof Element ? e.target : null;
	const link = from?.closest<HTMLAnchorElement>(".md-result a[href]");
	if (link) {
		e.preventDefault();
		api.openUrl(link.href).catch((err) => toast.error(errText(err)));
		return;
	}
	const wrap = from?.closest(".md-result :is(.code-wrap, .code-source)");
	if (wrap) {
		const turns = wrap.classList.contains("code-wrap") ? "wrapped" : "source";
		const on = wrap.closest(".code-block")!.classList.toggle(turns);
		wrap.setAttribute("aria-pressed", String(on));
		return;
	}
	const copy = from?.closest(".md-result :is(.code-copy, .table-copy)");
	if (!copy) return;
	e.preventDefault();
	const table = copy.parentElement!.querySelector("table");
	const what = copy.classList.contains("table-copy")
		? tableCopy(table!)
		: { plain: copy.closest(".code-block")!.querySelector("code")?.textContent ?? "" };
	writeClipboard(what)
		.then(() =>
			marked("copied").success(
				copy.classList.contains("table-copy") ? m.chat_answer_copied() : m.crew_chat_code_copied(),
			),
		)
		.catch((err) => toast.error(errText(err)));
}

/** `{@attach replyClicks}` on the row that holds the replies. */
export function replyClicks(root: HTMLElement): () => void {
	root.addEventListener("click", onclick);
	return () => root.removeEventListener("click", onclick);
}
