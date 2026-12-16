<script lang="ts">
	/**
	 * BlobImg — an image from its bytes. The blob URL lives exactly as long as the image: made when the bytes arrive,
	 * revoked when they change or the image goes away.
	 */
	interface Props {
		bytes: Uint8Array;
		mime: string;
		alt: string;
	}

	let { bytes, mime, alt }: Props = $props();

	const src = $derived(URL.createObjectURL(new Blob([bytes as BlobPart], { type: mime })));

	$effect(() => {
		const url = src;
		return () => URL.revokeObjectURL(url);
	});
</script>

<img {src} {alt} />

<style>
	img {
		display: block;
		width: 100%;
		height: 100%;
		object-fit: inherit;
		object-position: inherit;
	}
</style>
