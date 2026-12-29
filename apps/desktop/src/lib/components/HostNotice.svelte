<script lang="ts">
	/**
	 * HostNotice — one line where the person would look for a part of the terminal host that is off (crew, chat, phone),
	 * or when it cannot write to disk: what is wrong and how to get it back. Nothing when all is well.
	 */
	import { TriangleAlert } from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";
	import { hostHealth } from "#lib/hostHealth.svelte.ts";
	import { keepClearOfCorner } from "#lib/shell/cornerClear.ts";

	interface Props {
		part: "crew" | "chat" | "phone" | "disk";
	}
	let { part }: Props = $props();

	$effect(() => hostHealth.watch());

	/** The line of the whole window takes a row of its own under everything (`.app`), so it covers no control. */
	function row(node: HTMLElement) {
		if (part !== "disk") return;
		const root = document.documentElement.style;
		const measure = () => root.setProperty("--bottom-line", `${node.offsetHeight}px`);
		const ro = new ResizeObserver(measure);
		ro.observe(node);
		measure();
		return () => {
			ro.disconnect();
			root.removeProperty("--bottom-line");
		};
	}

	const off = $derived(hostHealth.off.find((o) => o.part === part));
	const text = $derived.by(() => {
		if (part === "disk") return hostHealth.unwritable ? m.hostd_notice_unwritable() : "";
		if (!off) return "";
		const gone = {
			crew: m.hostd_notice_crew_off,
			chat: m.hostd_notice_chat_off,
			phone: m.hostd_notice_phone_off,
		}[part]();
		const back =
			off.code === "crash_loop"
				? m.hostd_notice_comes_back()
				: m.hostd_notice_bring_back({ command: "atlas hostd --upgrade" });
		return `${gone} ${back}`;
	});
</script>

{#if text}
	<div
		class="host-notice"
		class:bottom={part === "disk"}
		role="status"
		use:keepClearOfCorner={part === "disk"}
		{@attach row}
	>
		<TriangleAlert size={13} aria-hidden="true" />
		<span>{text}</span>
	</div>
{/if}

<style>
	.host-notice {
		flex: none;
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 6px 12px;
		font-size: 12px;
		color: var(--ca-text-secondary);
		background: var(--ca-surface-sunken);
		border-bottom: 0.5px solid var(--ca-outline-subtle);
		user-select: text;
	}
	/* The disk concerns every screen: its line is under whichever one is open. */
	.bottom {
		position: fixed;
		inset: auto 0 0;
		z-index: 40;
		border-top: 0.5px solid var(--ca-outline-subtle);
		border-bottom: 0;
	}
</style>
