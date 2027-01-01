<script lang="ts">
	/**
	 * AuthorLine — who wrote the message under it, in a chat shared by several people (#1316): their face (initials), their
	 * name ("You" for the asker, "Eduardo (via Koatla)" for a person outside the crew) and, when it is an answer, where it was
	 * given from. Drawn only where the thread says the chat is shared: a one-person server never gets here.
	 */
	import { Avatar } from "@codeatlasdev/ui";
	import Speaker from "#lib/chat/Speaker.svelte";
	import type { People } from "#lib/crew/people/people.ts";
	import { m } from "#lib/i18n/m.ts";
	import { authorName, deviceName, isMe, type Author, type Device } from "./authors.ts";

	interface Props {
		author: Author;
		people: People | null;
		/** Where the person answered from, for an answer. */
		device?: Device;
		/** Which side of the thread the message sits on. */
		align?: "start" | "end";
		/** The line over a task's prompt: another person's reads "Asked by Luan" (the asker's own, "You"). */
		asked?: boolean;
	}

	let { author, people, device, align = "end", asked = false }: Props = $props();

	const name = $derived(authorName(author, people));
	const text = $derived(asked && !isMe(author, people) ? m.crew_chat_people_author_asked_by({ name }) : name);
</script>

<Speaker name={text} id={author.id} end={align === "end"} note={device ? deviceName(device) : undefined}>
	{#snippet face()}<Avatar alt={name} size="xs" decorative />{/snippet}
</Speaker>
