<script lang="ts">
	import LazyOpen from "#lib/components/LazyOpen.svelte";
	import Thrower from "./Thrower.svelte";

	let when = $state(true);
	export function open(next: boolean) {
		when = next;
	}
</script>

<p>the app</p>
<LazyOpen {when} load={async () => ({ default: Thrower })} />
