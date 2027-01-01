<!-- What goes with the message being written: its pictures, opened large by a press, and the files it links. -->
<script lang="ts">
	import { Dialog } from "@codeatlasdev/ui";
	import { X } from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";
	import type { Attachment } from "./draft.ts";
	import FileChip from "./FileChip.svelte";
	import { chips } from "./files.ts";

	let {
		images = $bindable(),
		linked = $bindable(),
		onopen,
		onclosed,
	}: {
		images: Attachment[];
		linked: string[];
		onopen?: ((path: string) => void) | undefined;
		/** The large picture was closed: the keys go back to the box. */
		onclosed: () => void;
	} = $props();

	const remove = (image: Attachment) => (images = images.filter((x) => x.id !== image.id));
	/** The picture open large. */
	let seeing = $state<Attachment>();
</script>

<div class="images">
	{#each images as image (image.id)}
		{#if image.url && !image.url.startsWith("data:image/")}
			<FileChip path={image.name} name={image.name} onremove={() => remove(image)} />
		{:else}
			<span class="thumb">
				<button
					type="button"
					class="see"
					aria-label={m.chat_file_preview({ name: image.name })}
					title={image.name}
					onclick={() => (seeing = image)}><img src={image.url || undefined} alt={image.name} /></button
				>
				<button
					type="button"
					class="off"
					aria-label={m.chat_remove_image()}
					title={m.chat_remove_image()}
					onclick={() => remove(image)}><X size={11} /></button
				>
			</span>
		{/if}
	{/each}
	{#each chips(linked) as file (file.path)}
		<FileChip {...file} {onopen} onremove={() => (linked = linked.filter((path) => path !== file.path))} />
	{/each}
</div>
{#if seeing}
	<Dialog
		bind:open={() => true, (open) => !open && ((seeing = undefined), onclosed())}
		title={seeing.name}
		size="lg"
	>
		<img class="large" src={seeing.url} alt={seeing.name} />
	</Dialog>
{/if}

<style>
	.images {
		display: flex;
		flex-wrap: wrap;
		align-items: flex-end;
		gap: 8px;
		max-height: 168px;
		overflow-y: auto;
		padding: 4px 6px 4px 4px;
	}
	.large {
		display: block;
		max-width: 100%;
		max-height: 70vh;
		margin: 0 auto;
		object-fit: contain;
	}
	.thumb .see {
		display: block;
		padding: 0;
		border: 0;
		border-radius: 10px;
		background: none;
		cursor: zoom-in;
	}
	.thumb {
		position: relative;
	}
	.thumb img {
		display: block;
		width: 64px;
		height: 64px;
		object-fit: cover;
		border-radius: 10px;
		box-shadow: 0 0 0 0.5px var(--ca-outline-subtle);
	}
	.thumb .off {
		position: absolute;
		top: -4px;
		right: -4px;
		display: grid;
		place-items: center;
		width: 18px;
		height: 18px;
		padding: 0;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 50%;
		background: var(--ca-surface-raised);
		color: var(--ca-text-primary);
		cursor: default;
	}
</style>
