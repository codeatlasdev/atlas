/**
 * Owns: the two opt-in chimes of the Crew (a task is done, a crewmate needs you): when one plays and what it sounds
 * like. Pure apart from `WebAudioChime`, the one place that touches the Web Audio API; `CrewSounds` talks to it through
 * the `Chime` interface so tests need no audio.
 */

/** Off (default), every chime, or only the one that asks for you. */
export type SoundPref = "off" | "all" | "needs_you";
export type ChimeKind = "done" | "needs_you";

export interface SoundEvent {
	kind: ChimeKind;
	/** What makes the event unique: task id + state, or the attention entry id. */
	key: string;
	/** True while the window is focused on that crewmate's own chat: the screen already says it. */
	watching?: boolean;
	/** Seconds the request had waited when it was read: an old one is history, not news. */
	ageS?: number;
}

/** A request older than this when first read happened while the person was away, not "just now". */
const FRESH_S = 30;

/** Whether `event` plays under `pref`, given the keys already announced. Pure; the caller records the key. */
export function shouldPlay(pref: SoundPref, event: SoundEvent, seen: ReadonlySet<string>): boolean {
	if (pref === "off") return false;
	if (pref === "needs_you" && event.kind !== "needs_you") return false;
	if (seen.has(event.key)) return false;
	if (event.watching) return false;
	if (event.ageS !== undefined && event.ageS > FRESH_S) return false;
	return true;
}

/** The saved preference; anything unknown is Off. */
export function readSoundPref(store: Pick<Storage, "getItem">): SoundPref {
	const v = store.getItem("atlas.crewSounds");
	return v === "all" || v === "needs_you" ? v : "off";
}

export interface ChimeSpec {
	gain: number;
	fadeInMs: number;
	fadeOutMs: number;
	/** Each note: frequency, start offset from the chime's start and length, in milliseconds. */
	notes: Array<{ hz: number; at: number; ms: number }>;
}

/** Done: E5 then E6, an octave up. Needs-you: A5 falling to E5. */
export function chimeNotes(kind: ChimeKind): ChimeSpec {
	return kind === "done"
		? {
				gain: 0.14,
				fadeInMs: 10,
				fadeOutMs: 50,
				notes: [
					{ hz: 659, at: 0, ms: 180 },
					{ hz: 1318, at: 280, ms: 180 },
				],
			}
		: {
				gain: 0.12,
				fadeInMs: 10,
				fadeOutMs: 50,
				notes: [
					{ hz: 880, at: 0, ms: 150 },
					{ hz: 659, at: 270, ms: 150 },
				],
			};
}

export interface Chime {
	play(kind: ChimeKind): void;
}

/** Synthesises the chimes with Web Audio: sine notes with a short fade-in and fade-out, no audio files. */
export class WebAudioChime implements Chime {
	#ctx: AudioContext | undefined;

	play(kind: ChimeKind): void {
		try {
			const ctx = (this.#ctx ??= new AudioContext());
			if (ctx.state === "suspended") void ctx.resume();
			const spec = chimeNotes(kind);
			const t0 = ctx.currentTime;
			for (const n of spec.notes) {
				const start = t0 + n.at / 1000;
				const end = start + n.ms / 1000;
				const osc = ctx.createOscillator();
				const amp = ctx.createGain();
				osc.type = "sine";
				osc.frequency.value = n.hz;
				amp.gain.setValueAtTime(0, start);
				amp.gain.linearRampToValueAtTime(spec.gain, start + spec.fadeInMs / 1000);
				amp.gain.setValueAtTime(spec.gain, end - spec.fadeOutMs / 1000);
				amp.gain.linearRampToValueAtTime(0, end);
				osc.connect(amp).connect(ctx.destination);
				osc.start(start);
				osc.stop(end);
			}
		} catch {
			/* no audio device: the chime is a courtesy */
		}
	}
}

const SEEN_CAP = 500;

/** Decides, once per event, whether to chime. Every key is recorded, played or not, so a later switch to All stays quiet about the past. */
export class CrewSounds {
	pref: SoundPref;
	#seen = new Set<string>();
	#chime: Chime;

	constructor(chime: Chime, pref: SoundPref = "off") {
		this.#chime = chime;
		this.pref = pref;
	}

	announce(event: SoundEvent): void {
		const play = shouldPlay(this.pref, event, this.#seen);
		this.remember([event.key]);
		if (play) this.#chime.play(event.kind);
	}

	/** Mark keys as heard without a chime: what was already waiting when a server was first read. */
	remember(keys: Iterable<string>): void {
		for (const k of keys) this.#seen.add(k);
		for (const k of this.#seen) {
			if (this.#seen.size <= SEEN_CAP) break;
			this.#seen.delete(k);
		}
	}
}
