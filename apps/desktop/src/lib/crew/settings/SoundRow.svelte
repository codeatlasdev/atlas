<!-- The Crew's chimes on this computer: off, every chime, or only the one that asks for you. -->
<script lang="ts">
	import Row from "#lib/settings/Row.svelte";
	import { setSoundPref, soundPref } from "#lib/crew/sound.svelte.ts";
	import type { SoundPref } from "#lib/crew/sound.ts";
	import { m } from "#lib/i18n/m.ts";
</script>

<Row id="crew-sounds" label={m.crew_settings_sounds()} description={m.crew_settings_sounds_hint()}>
	<select
		class="input sounds-select"
		value={soundPref.value}
		aria-label={m.crew_settings_sounds()}
		onchange={(e) => setSoundPref((e.currentTarget as HTMLSelectElement).value as SoundPref)}
	>
		<option value="off">{m.crew_settings_sounds_off()}</option>
		<option value="all">{m.crew_settings_sounds_all()}</option>
		<option value="needs_you">{m.crew_settings_sounds_needs_you()}</option>
	</select>
</Row>

<style>
	.sounds-select {
		flex: none;
		min-width: 0;
	}
</style>
