// The pure functions of the film's data (film-cuts.ts); the player component keeps only state and DOM.
import type { Locale } from "../lib/i18n";
import { m } from "../lib/paraglide/messages.js";

/** Everything the player needs of the film in the page's language: plain data, made at build time (`film-cuts.ts`). */
export interface FilmData {
	duration: number;
	thumb: { step: number; w: number; h: number; cols: number };
	chapters: { t: number; title: string }[];
	lang: Locale;
	/** the language of the voice and captions, in itself */
	captionsName: string;
	poster: string;
	mp4: string;
	webm: string;
	captions: string;
	thumbs: string;
	/** `m:ss` and its spoken form */
	clock: string;
	words: string;
}

/** The ONE rule for every display of the film's length (heading, button, aria-labels, the player's total): whole seconds, rounded. */
export const filmSeconds = (s: number) => (Number.isFinite(s) && s > 0 ? Math.round(s) : 0);

/** `m:ss` of a length. */
export const filmClock = (s: number) => {
	const n = filmSeconds(s);
	return `${Math.floor(n / 60)}:${String(n % 60).padStart(2, "0")}`;
};

/** "1 minute 18 seconds": the spoken form, for aria-labels and alt text. One message holds the plural of each part and the zero cases, which belong to the language; `locale` is for tests and pages that render both languages. */
export const filmWords = (s: number, locale?: Locale) => {
	const n = filmSeconds(s);
	return m.islands_film_duration({ minutes: Math.floor(n / 60), seconds: n % 60 }, locale && { locale });
};

/** `m:ss` of the playhead: floored, so the clock never shows the end before the picture does. */
export const fmt = (s: number) => {
	const n = Number.isFinite(s) && s > 0 ? Math.floor(s) : 0;
	return `${Math.floor(n / 60)}:${String(n % 60).padStart(2, "0")}`;
};

/**
 * What a phone gets. The film is 16:9; in a portrait phone's column it would play in a 360 px box, letterboxed, with
 * controls that do not fit. Until the whole film exists vertically, tapping play on a portrait phone (or small portrait
 * tablet) hands the video to the native fullscreen player (it rotates to landscape and has its own controls), and when
 * the browser cannot do that the player says "rotate your phone" instead of staying silent.
 */
export const mobileFilmUi = (e: { portrait: boolean; width: number; nativeFullscreen: boolean }) => {
	const phone = e.portrait && e.width <= 820;
	return { fullscreenOnPlay: phone && e.nativeFullscreen, rotateHint: phone };
};

/** A 16:9 film in a portrait fullscreen is letterboxed to a strip: ask the visitor to turn the phone (the lock to landscape is not available everywhere). */
export const needsRotate = (e: { fullscreen: boolean; portrait: boolean }) => e.fullscreen && e.portrait;

/** Index of the chapter playing at time `t` (-1 before the first). */
export const chapterAt = (chapters: FilmData["chapters"], t: number) => chapters.findLastIndex((c) => t >= c.t);

/** Inline style of the scrub-preview tile for time `t`; `k` scales the sprite down on narrow players (128x72 instead of 160x90). */
export const thumbStyle = ({ thumbs: sprite, thumb, duration }: FilmData, t: number, k: number) => {
	const i = Math.min(Math.floor(t / thumb.step), Math.ceil(duration / thumb.step) - 1);
	const w = thumb.w * k, h = thumb.h * k;
	return `width:${w}px;height:${h}px;background-image:url(${sprite});background-size:${thumb.cols * w}px auto;background-position:-${(i % thumb.cols) * w}px -${Math.floor(i / thumb.cols) * h}px`;
};
