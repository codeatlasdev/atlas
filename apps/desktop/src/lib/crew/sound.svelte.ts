/** The Crew's chime preference on this computer (stored client-side) and the one player the store announces through. */
import { CrewSounds, readSoundPref, WebAudioChime, type SoundPref } from "./sound.ts";

const KEY = "atlas.crewSounds";

export const soundPref = $state<{ value: SoundPref }>({ value: readSoundPref(localStorage) });

export const crewSounds = new CrewSounds(new WebAudioChime(), soundPref.value);

export function setSoundPref(value: SoundPref): void {
	soundPref.value = value;
	crewSounds.pref = value;
	localStorage.setItem(KEY, value);
}
