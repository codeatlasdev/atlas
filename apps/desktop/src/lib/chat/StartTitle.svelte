<!-- The one question of a chat nothing was said in, over its message box. It stays at one height: what is known later comes under the box. -->
<script lang="ts">
	import { m } from "#lib/i18n/m.ts";
</script>

<div class="room"></div>
<h2>{m.chat_start_title()}</h2>

<style>
	.room {
		flex: 0 1 20%;
	}
	h2 {
		flex: none;
		width: 100%;
		max-width: 776px;
		box-sizing: border-box;
		margin: 0 auto;
		padding: 12px 32px 6px;
		font-size: 24px;
		font-weight: 600;
		letter-spacing: -0.015em;
		line-height: 1.3;
		color: var(--ca-text-primary);
	}
</style>
