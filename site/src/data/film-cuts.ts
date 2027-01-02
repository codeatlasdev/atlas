// The product film, one cut per language. Chapters, duration and the scrub-sprite grid come from its definition
// (studio/films/tour/film.ts): `bun studio publish tour` writes public/media/tour*-chapters.json next to the videos; do not edit them.
// The helpers below are the pure functions of that data; the player component keeps only state and DOM.
import en from "../../public/media/tour-chapters.json";
import ptBr from "../../public/media/tour-pt-br-chapters.json";
import type { Locale } from "../lib/i18n";
import { filmClock, filmWords, type FilmData } from "./film";
import { mediaUrl } from "./landing";

const CUTS = { en: { file: "tour", cut: en, captions: "English" }, "pt-BR": { file: "tour-pt-br", cut: ptBr, captions: "Português" } };

export function filmOf(locale: Locale): FilmData {
	const { file, cut, captions } = CUTS[locale];
	return {
		duration: cut.duration,
		thumb: cut.thumb,
		chapters: cut.chapters,
		lang: locale,
		captionsName: captions,
		poster: mediaUrl(`${file}-poster.jpg`),
		mp4: mediaUrl(`${file}.mp4`),
		webm: mediaUrl(`${file}.webm`),
		captions: mediaUrl(`${file}.vtt`),
		thumbs: mediaUrl(`${file}-thumbs.jpg`),
		clock: filmClock(cut.duration),
		words: filmWords(cut.duration, locale),
	};
}
