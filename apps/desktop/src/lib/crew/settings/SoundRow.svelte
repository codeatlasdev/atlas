<!-- The Crew's chimes on this computer: off, every chime, or only the one that asks for you. -->
<script lang="ts">
	import { Select } from "@codeatlasdev/ui";
	import Row from "#lib/settings/Row.svelte";
	import { setSoundPref, soundPref } from "#lib/crew/sound.svelte.ts";
	import type { SoundPref } from "#lib/crew/sound.ts";
	import { m } from "#lib/i18n/m.ts";
</script>

<Row id="crew-sounds" label={m.crew_settings_sounds()} description={m.crew_settings_sounds_hint()}>
	<div class="sounds-select">
		<Select
			size="sm"
			aria-label={m.crew_settings_sounds()}
			value={soundPref.value}
			options={[
				{ value: "off", label: m.crew_settings_sounds_off() },
				{ value: "all", label: m.crew_settings_sounds_all() },
				{ value: "needs_you", label: m.crew_settings_sounds_needs_you() },
			]}
			onchange={(v) => setSoundPref(v as SoundPref)}
		/>
	</div>
</Row>

<style>
	.sounds-select {
		width: 200px;
	}
</style>
