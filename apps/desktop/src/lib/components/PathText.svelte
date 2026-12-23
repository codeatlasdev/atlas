<script lang="ts">
	/**
	 * A path clipped at its START (the file name stays visible). `direction: rtl` on the clipping box moves the
	 * ellipsis to the left, but in an RTL paragraph the bidi algorithm also moves the neutral punctuation at the
	 * string's edges (`.logs/` read `/logs.`, incident #29), so the text is embedded left-to-right. The embedding is a
	 * pair of generated characters and not a child element: WebKit drew the ellipsis of an isolate over the path.
	 */
	let { path, title }: { path: string; title?: string } = $props();
</script>

<span class="path" dir="rtl" {title}>{path}</span>

<style>
	.path {
		display: block;
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		text-align: left;
	}
	.path::before {
		content: "\202A";
	}
	.path::after {
		content: "\202C";
	}
</style>
