// What Lia says, in both languages. `said` carries her delivery (Eleven v4 tags); captions show `text`.
// Every claim is checked against the docs: a crewmate goes on with the laptop closed only when it lives on a server.

export type Lang = "pt-br" | "en";
export type Line = { id: string; text: string; said: string };

const line = (id: string, said: string): Line => ({ id, said, text: said.replace(/\[[^\]]+\]\s*/g, "") });

export const VOICE: Record<Lang, string> = { "pt-br": "OXJD0BJQojEiZSK6E75D", en: "a4VeAIVdAH1drXgkIokE" };

export const LINES: Record<Lang, Line[]> = {
	"pt-br": [
		line("guess", "[mischievous, conspiratorial] Deixa eu adivinhar. [deadpan] Doze janelas abertas."),
		line("mess", "[deadpan] Uma trabalhando. Uma esperando você, faz vinte minutos. [amused sigh] E as outras... boa sorte."),
		line("hi", "[bright, delighted] Oi! Eu sou a Lia. [playful] Eu moro no Atlas."),
		line("fits", "[warm, quick] Traz os agentes que você já usa. Cabe todo mundo numa tela só."),
		line("ask", "[casual] Você pede do seu jeito... [amused] e vai tomar um café."),
		line("work", "[proud, quick] A gente escreve, testa e te mostra o que mudou."),
		line("serious", "[lowers voice, serious] Coisa séria? [reassuring] A gente pergunta antes."),
		line("yes", "[cheerful] Você diz sim. [satisfied] Pronto."),
		line("night", "[whispers] Fechou o notebook? [mischievous] Me deixa num servidor, que eu continuo."),
		line("morning", "[yawns softly] De manhã, tá feito. [proud] E explicado."),
		line("end", "[warm] Atlas. De graça, e de código aberto. [laughs softly] Vem trabalhar com a gente."),
	],
	en: [
		line("guess", "[mischievous, conspiratorial] Let me guess. [deadpan] Twelve windows open."),
		line("mess", "[deadpan] One's working. One's been waiting for you for twenty minutes. [amused sigh] And the rest... good luck."),
		line("hi", "[bright, delighted] Hi! I'm Lia. [playful] I live in Atlas."),
		line("fits", "[warm, quick] Bring the agents you already use. Everyone fits on one screen."),
		line("ask", "[casual] Ask in your own words... [amused] then go get a coffee."),
		line("work", "[proud, quick] We write it, test it, and show you what changed."),
		line("serious", "[lowers voice, serious] Something serious? [reassuring] We ask first."),
		line("yes", "[cheerful] You say yes. [satisfied] Done."),
		line("night", "[whispers] Closed the laptop? [mischievous] Leave me on a server, and I keep going."),
		line("morning", "[yawns softly] By morning, it's done. [proud] And explained."),
		line("end", "[warm] Atlas. Free, and open source. [laughs softly] Come work with us."),
	],
};

/** Seconds into each line where a word falls that a picture waits for, and where the line ends (measured on the takes). */
export const CUES = {
	"pt-br": {
		guess: { twelve: 2.08, end: 3.69 },
		mess: { working: 0.4, waiting: 1.66, rest: 5.06, luck: 6.66, end: 7.4 },
		hi: { live: 2.06, end: 3.29 },
		fits: { agents: 0.52, everyone: 2.06, end: 3.82 },
		ask: { coffee: 2.34, end: 3.21 },
		work: { show: 2.06, end: 2.91 },
		serious: { end: 2.91 },
		yes: { yes: 0.8, end: 2.24 },
		night: { laptop: 0.66, server: 2.46, end: 4.28 },
		morning: { done: 2.26, end: 4.4 },
		end: { free: 1.12, come: 4.38, end: 5.55 },
	},
	en: {
		guess: { twelve: 1.82, end: 3.14 },
		mess: { working: 0.58, waiting: 1.66, rest: 4.9, luck: 6.1, end: 6.72 },
		hi: { live: 2.22, end: 3.46 },
		fits: { agents: 0.48, everyone: 2.18, end: 3.55 },
		ask: { coffee: 2.5, end: 3.32 },
		work: { show: 1.76, end: 2.8 },
		serious: { end: 2.93 },
		yes: { yes: 0.74, end: 2.23 },
		night: { laptop: 0.72, server: 2.54, end: 4.52 },
		morning: { done: 2.48, end: 4.75 },
		end: { free: 1.28, come: 4.12, end: 5.05 },
	},
} as const;
