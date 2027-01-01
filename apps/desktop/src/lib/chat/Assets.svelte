<!--
	Everything the conversation has to look at, one press away from the message box: its pictures, the newest first, and
	the files it changed. The newest picture is its face, so what the agent saw last is always in sight and never in the way.
-->
<script lang="ts">
	import { Popover } from "@codeatlasdev/ui";
	import { FileText } from "@lucide/svelte";
	import { fileIcon } from "#lib/icons.ts";
	import { m } from "#lib/i18n/m.ts";
	import { changedFiles, conversationPictures, tileWidth } from "./pictures.ts";
	import { useFiles } from "./paths.ts";
	import { isAbsolute } from "./files.ts";
	import { usePictures } from "./pictureSource.ts";
	import PictureView from "./PictureView.svelte";
	import type { TurnData } from "./rows.ts";
	import type { PictureRef } from "./wire.ts";

	let { turns, folder }: { turns: readonly TurnData[]; folder?: string | undefined } = $props();

	const source = usePictures();
	const places = useFiles();
	let open = $state(false);
	const pictures = $derived(conversationPictures(turns).map((s) => s.picture));
	const files = $derived(changedFiles(turns, folder));
	const face = $derived(pictures.findLast((p) => !p.state));
	const words = $derived(
		[
			pictures.length && m.chat_pictures({ count: pictures.length }),
			files.length && m.chat_files({ count: files.length }),
		]
			.filter(Boolean)
			.join(" · "),
	);
	const newest = $derived(open ? pictures.toReversed() : []);

	function look(picture: PictureRef) {
		open = false;
		source.open(picture);
	}
	function show(path: string) {
		open = false;
		if (isAbsolute(path)) places?.openAny?.(path);
		else places?.open(path);
	}
</script>

{#if words}
	<Popover bind:open align="end" side="top" density="compact" class="chat-assets">
		{#snippet triggerChild(props)}
			<button {...props} type="button" class="assets" title={m.chat_picture_assets()}>
				{#if face}<PictureView picture={face} width={26} height={20} still />{:else}<FileText
						size={13}
						aria-hidden="true"
					/>{/if}
				{words}
			</button>
		{/snippet}
		<div class="all">
			{#if newest.length}
				<h3>{m.chat_pictures({ count: newest.length })}</h3>
				<div class="tiles">
					{#each newest as picture, i (`${newest.length - i}:${picture.hash}`)}
						<PictureView {picture} width={tileWidth(picture)} height={56} onopen={() => look(picture)} />
					{/each}
				</div>
			{/if}
			{#if files.length}
				<h3>{m.chat_files({ count: files.length })}</h3>
				<ul>
					{#each files as file (file.path)}
						<li>
							<button
								type="button"
								disabled={!places || file.op === "deleted"}
								title={file.path}
								onclick={() => show(file.path)}
							>
								<span class="ico" aria-hidden="true">{@html fileIcon(file.path.split(/[\\/]/).pop()!)}</span>
								<bdi>{file.path}</bdi>
								{#if file.op === "added"}<small>{m.chat_file_added()}</small>{/if}
								{#if file.op === "deleted"}<small>{m.chat_file_deleted()}</small>{/if}
							</button>
						</li>
					{/each}
				</ul>
			{/if}
		</div>
	</Popover>
{/if}

<style>
	.assets {
		display: inline-flex;
		flex: none;
		align-items: center;
		gap: 7px;
		margin-left: auto;
		padding: 2px 8px 2px 3px;
		min-height: 26px;
		border: 0;
		border-radius: 8px;
		background: none;
		font: inherit;
		font-size: 12px;
		white-space: nowrap;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.assets:is(:hover, [aria-expanded="true"]) {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.assets :global(.picture) {
		border-radius: 5px;
	}
	.assets :global(.picture img) {
		object-fit: cover;
	}
	:global(.chat-assets) {
		--ca-popover-max-width: min(440px, 92vw);
	}
	.all {
		box-sizing: border-box;
		width: 400px;
		max-width: 100%;
		max-height: min(460px, 60vh);
		overflow-y: auto;
		padding: 4px;
	}
	h3 {
		margin: 6px 2px;
		font-size: 12px;
		font-weight: 600;
		color: var(--ca-text-secondary);
	}
	.tiles {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
	}
	ul {
		margin: 0;
		padding: 0;
		list-style: none;
	}
	li button {
		display: flex;
		align-items: center;
		gap: 8px;
		width: 100%;
		min-height: 28px;
		padding: 0 6px;
		border: 0;
		border-radius: 7px;
		background: none;
		font: inherit;
		font-size: 12.5px;
		text-align: left;
		color: var(--ca-text-primary);
		cursor: default;
	}
	li button:hover:not(:disabled) {
		background: var(--ca-vibrancy-fill);
	}
	li button:disabled {
		color: var(--ca-text-secondary);
	}
	bdi {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	small {
		flex: none;
		color: var(--ca-text-secondary);
	}
	.ico {
		display: grid;
		flex: none;
		width: 16px;
	}
</style>
