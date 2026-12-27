<script lang="ts">
	/**
	 * ActionTextAnswer — the free-text answer block of an action card: one input, Submit and Cancel. Written once
	 * for the secret (password), the labelled input and the generic "response needed" kinds.
	 */
	import { Button, TextField } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";

	interface Props {
		value: string;
		type?: "text" | "password";
		placeholder?: string;
		label: string;
		/** Enter in the field submits (the secret field does not: a stray Enter must not send a half-typed secret). */
		submitOnEnter?: boolean;
		submitting: boolean;
		onchange: (value: string) => void;
		onsubmit: (value: string) => void;
		oncancel: () => void;
	}

	let {
		value,
		type = "text",
		placeholder,
		label,
		submitOnEnter = false,
		submitting,
		onchange,
		onsubmit,
		oncancel,
	}: Props = $props();

	function submit() {
		const v = value.trim();
		if (v) onsubmit(v);
	}
</script>

<TextField
	{type}
	size="sm"
	aria-label={label}
	{placeholder}
	{value}
	oninput={onchange}
	onkeydown={(e) => {
		if (submitOnEnter && e.key === "Enter") submit();
	}}
/>
<div class="action-btns">
	<Button size="sm" disabled={!value.trim() || submitting} onclick={submit}>
		{m.crew_chat_action_text_answer_submit()}
	</Button>
	<Button variant="ghost" size="sm" onclick={oncancel}>{m.common_action_cancel()}</Button>
</div>
