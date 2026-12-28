<script lang="ts">
	import MessageText from "../MessageText.svelte";

	let text = $state("");
	export function say(next: string) {
		text = next;
	}
</script>

<MessageText {text} streaming />
