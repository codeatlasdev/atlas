// A flat stage: crewmates drawn by the app's own component, the app's real window under a camera, and a few drawn
// things. Every move is a tween on the scene's paused timeline; what looks alive (blinks, breath, a mouth that follows
// the narration) is computed from the scene's data, so two renders are the same film.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { RATE, type Spoken } from "../audio/speech.ts";
import { COLOR } from "../brand/tokens.ts";
import { REPO } from "../lib/paths.ts";
import type { Enter, Prop, StageScene, StageTake } from "../lib/types.ts";
import type { BuildCtx, SceneOutput } from "./base.ts";

export interface StageAssets {
	/** the take as a proxy file of the project, held still around its own length */
	take(take: StageTake, seconds: number): Promise<string>;
	/** the narration, in this scene's seconds */
	voice: Spoken[];
}

type Kind<K extends Prop["kind"]> = Extract<Prop, { kind: K }>;
interface Built {
	html: string;
	js: string[];
}

const n = (v: number) => +v.toFixed(3);
const FAR: Record<Enter["from"], { x: number; y: number; scale: number; opacity: number }> = {
	pop: { x: 0, y: 0, scale: 0, opacity: 1 },
	fade: { x: 0, y: 0, scale: 1, opacity: 0 },
	below: { x: 0, y: 1100, scale: 1, opacity: 1 },
	above: { x: 0, y: -1100, scale: 1, opacity: 1 },
	left: { x: -1900, y: 0, scale: 1, opacity: 1 },
	right: { x: 1900, y: 0, scale: 1, opacity: 1 },
};
const obj = (o: object) => JSON.stringify(o).replace(/"(\w+)":/g, "$1:");

/** Blinks at uneven times, from the prop's name: a fixed loop reads as a machine. */
function blinks(id: string, duration: number): number[] {
	let seed = [...id].reduce((a, c) => (a * 31 + c.charCodeAt(0)) >>> 0, 7);
	const next = () => (seed = (seed * 1664525 + 1013904223) >>> 0) / 2 ** 32;
	const at: number[] = [];
	for (let t = 0.9 + next() * 1.4; t < duration - 0.3; t += 1.5 + next() * 2.6) at.push(n(t));
	return at;
}

const SMILE = /<path d="M190 262 Q214 286 238 262"[^>]*(?:\/>|><\/path>)|<ellipse cx="214" cy="272" rx="14" ry="17"[^>]*(?:\/>|><\/ellipse>)/;

function face(p: Kind<"face">, s: StageScene, voice: Spoken[]): Built {
	const own = `${s.id}-${p.id}`;
	const states = p.states ?? [{ t: 0, is: "idle" as const }];
	const js: string[] = [];
	const layers = [...new Set(states.map((x) => x.is))].map((is) => {
		const svg = readFileSync(join(REPO, `site/src/assets/crew/${p.who}-${is}.svg`), "utf8")
			.replaceAll(`${p.who}-${is}`, `${own}-${is}`)
			.replace(/(class="pupil[^"]*") style="[^"]*"/g, "$1")
			.replace(/width="240" height="240"/, 'width="100%" height="100%"')
			.replace(SMILE, (smile) => `<g class="smile">${smile}</g><ellipse class="mouth" cx="214" cy="270" rx="19" ry="2" fill="#14142b" opacity="0"/>`);
		return `<div class="face-state" id="${own}-${is}" style="opacity:${states[0]!.is === is ? 1 : 0}">${svg}</div>`;
	});
	states.slice(1).forEach((to, i) => {
		const was = states[i]!.is;
		if (was === to.is) return;
		js.push(`tl.set("#${own}-${was}",{opacity:0},${to.t});tl.set("#${own}-${to.is}",{opacity:1},${to.t});`);
		js.push(`tl.fromTo("#${own} .alive",{scaleY:0.86,scaleX:1.1},{scaleY:1,scaleX:1,duration:0.45,ease:"elastic.out(1,0.5)"},${to.t});`);
	});
	for (const t of blinks(own, s.duration)) js.push(`tl.to("#${own} .eyes",{scaleY:0.08,svgOrigin:"214 196",duration:0.06,yoyo:true,repeat:1},${t});`);
	for (const l of p.looks ?? []) js.push(`tl.to("#${own} .pupil",{x:${n(l.x * 15)},y:${n(l.y * 11)},duration:0.18,ease:"power2.out"},${l.t});`);
	// Breath, on a layer of its own; hands that work while it works.
	js.push(`tl.fromTo("#${own} .breath",{scaleY:1},{scaleY:1.028,duration:1.15,ease:"sine.inOut",yoyo:true,repeat:${Math.ceil(s.duration / 1.15)}},0);`);
	if (layers.length && states.some((x) => x.is === "working"))
		js.push(`tl.to("#${own}-working svg > g:last-of-type > g",{y:"-=26",duration:0.16,ease:"sine.inOut",stagger:0.16,yoyo:true,repeat:${Math.ceil(s.duration / 0.16)}},0);`);
	if (p.talks)
		for (const line of voice) {
			let shut = true;
			let hop = -1;
			line.open.forEach((open, i) => {
				const t = n(line.at + i / RATE);
				if (t < 0 || t >= s.duration) return;
				const closed = open < 0.14;
				if (!closed) js.push(`tl.set("#${own} .mouth",{attr:{ry:${n(4 + open * 19)},rx:${n(21 - open * 4)}}},${t});`);
				if (closed !== shut) js.push(`tl.set("#${own} .mouth",{opacity:${closed ? 0 : 1}},${t});tl.set("#${own} .smile",{opacity:${closed ? 1 : 0}},${t});`);
				shut = closed;
				if (open > 0.85 && t - hop > 0.55) {
					hop = t;
					js.push(`tl.to("#${own} .talk",{y:${-p.size * 0.035},rotation:${i % 2 ? 2.5 : -2.5},duration:0.11,ease:"power2.out",yoyo:true,repeat:1},${t});`);
				}
			});
			const end = n(line.at + line.open.length / RATE);
			if (!shut && end > 0 && end < s.duration) js.push(`tl.set("#${own} .mouth",{opacity:0},${end});tl.set("#${own} .smile",{opacity:1},${end});`);
		}
	return { html: `<div class="talk"><div class="breath" style="width:${p.size}px;height:${p.size}px">${layers.join("")}</div></div>`, js };
}

async function app(p: Kind<"app">, s: StageScene, ctx: BuildCtx, assets: StageAssets): Promise<Built> {
	const own = `${s.id}-${p.id}`;
	const h = Math.round((p.w * 10) / 16);
	const js: string[] = [];
	const size = `width:${p.w}px;height:${h}px`;
	const picture = p.take
		? `<video id="${own}-vid" class="clip" src="${ctx.asset(await assets.take(p.take, s.duration))}" muted playsinline data-start="0" data-duration="${s.duration}" data-track-index="1" style="${size}"></video>`
		: `<img src="${ctx.asset(join(REPO, "site/public/media", p.still!))}" alt="" style="${size}">`;
	const pose = (k: { x: number; y: number; zoom: number }) => {
		const hold = (at: number, side: number) => n(Math.min(0, Math.max(side - side * k.zoom, side / 2 - at * side * k.zoom)));
		return { x: hold(k.x, p.w), y: hold(k.y, h), scale: k.zoom };
	};
	(p.camera ?? []).forEach((k, i, all) => {
		if (i === 0) js.push(`tl.set("#${own} .cam",${obj(pose(k))},0);`);
		else {
			const move = Math.min(1, Math.max(0.5, k.t - all[i - 1]!.t));
			js.push(`tl.to("#${own} .cam",{...${obj(pose(k))},duration:${move},ease:"power3.inOut"},${n(k.t - move)});`);
		}
	});
	const keys = p.pointer ?? [];
	keys.forEach((k, i) => {
		const at = `x:${n(k.x * p.w)},y:${n(k.y * h)}`;
		if (i === 0) js.push(`tl.set("#${own} .hand",{${at},opacity:0},0);tl.to("#${own} .hand",{opacity:1,duration:0.2},${k.t});`);
		else js.push(`tl.to("#${own} .hand",{${at},duration:0.7,ease:"power2.inOut"},${n(k.t - 0.75)});`);
		if (k.click) js.push(`tl.to("#${own} .hand",{scale:0.78,duration:0.08,yoyo:true,repeat:1},${n(k.t - 0.05)});`);
	});
	const hand = keys.length
		? `<svg class="hand" viewBox="0 0 24 24" width="${n(p.w * 0.026)}"><path d="M4 2l15 11-7 1-3.500 7z" fill="#fff" stroke="${COLOR.ink}" stroke-width="1.600" stroke-linejoin="round"/></svg>`
		: "";
	return { html: `<div class="app" style="${size}"><div class="cam" style="${size}">${picture}${hand}</div></div>`, js };
}

function windowCard(p: Kind<"window">, s: StageScene, ctx: BuildCtx): Built {
	const own = `${s.id}-${p.id}`;
	const waiting = p.state === "waiting";
	const rows = [0.72, 0.5, 0.84, 0.4, 0.66, 0.55].slice(0, Math.max(2, Math.floor((p.h - 120) / 42)));
	const bars = rows.map((w, i) => `<i style="width:${w * 100}%;${i === 1 ? `background:${COLOR.blue}` : ""}"></i>`).join("");
	const js = [`tl.fromTo("#${own} .win",{rotation:${p.turn - 1}},{rotation:${p.turn + 1},duration:1.700,ease:"sine.inOut",yoyo:true,repeat:${Math.ceil(s.duration / 1.7)}},0);`];
	if (p.state === "working") js.push(`tl.fromTo("#${own} .bars i",{scaleX:0},{scaleX:1,duration:0.5,stagger:0.25,repeat:${Math.ceil(s.duration / 2.4)},repeatDelay:0.4,ease:"power1.out"},0);`);
	if (p.shakes !== undefined) js.push(`tl.fromTo("#${own} .shake",{x:-13},{x:13,duration:0.055,ease:"none",yoyo:true,repeat:11},${p.shakes});tl.set("#${own} .shake",{x:0},${n(p.shakes + 0.7)});`);
	return {
		html: `<div class="shake"><div class="win${waiting ? " waits" : ""}" style="width:${p.w}px;height:${p.h}px"><header><b></b><b></b><b></b><span>${ctx.esc(p.title)}</span></header>${p.note ? `<p>${ctx.esc(p.note)}</p>` : `<div class="bars">${bars}</div>`}</div></div>`,
		js,
	};
}

const INK = COLOR.ink;
function drawing(p: Kind<"drawing">, s: StageScene, ctx: BuildCtx): Built {
	const own = `${s.id}-${p.id}`;
	const svg = (box: string, body: string) => `<svg viewBox="${box}" width="${p.size}" style="display:block;overflow:visible">${body}</svg>`;
	const line = `stroke="${INK}" stroke-width="7" stroke-linejoin="round" stroke-linecap="round"`;
	const t = p.acts ?? 0;
	switch (p.what) {
		case "mark":
			return { html: `<img src="${ctx.asset("assets/logo/logo.svg")}" alt="" style="width:${p.size}px">`, js: [] };
		case "coffee":
			return {
				html: svg("0 0 200 210", `<g class="steam" fill="none" stroke="#fff" stroke-width="9" stroke-linecap="round"><path d="M66 66q-16-18 0-34t0-32"/><path d="M104 66q-16-18 0-34t0-32"/></g><path d="M142 104h18a26 26 0 0 1 0 54h-22" fill="none" ${line}/><path d="M26 84h118v62a42 42 0 0 1-42 42H68a42 42 0 0 1-42-42z" fill="#fff" ${line}/><path d="M26 108h118v16H26z" fill="${COLOR.wait}"/><path d="M26 84h118v62a42 42 0 0 1-42 42H68a42 42 0 0 1-42-42z" fill="none" ${line}/>`),
				js: [`tl.fromTo("#${own} .steam path",{y:10,opacity:0},{y:-14,opacity:0.9,duration:0.9,stagger:0.3,ease:"sine.inOut",yoyo:true,repeat:${Math.ceil(s.duration / 0.9)}},0);`],
			};
		case "laptop":
			// Its lid comes down at `acts`.
			return {
				html: svg("0 0 560 360", `<g class="lid"><rect x="60" y="10" width="440" height="290" rx="20" fill="${INK}" ${line}/><rect x="82" y="32" width="396" height="246" rx="8" fill="${COLOR.blue}"/><g fill="#fff"><rect x="112" y="66" width="170" height="16" rx="8"/><rect x="112" y="102" width="250" height="16" rx="8" opacity=".6"/><rect x="112" y="138" width="210" height="16" rx="8" opacity=".6"/></g></g><path d="M14 306h532l-22 38a14 14 0 0 1-12 7H48a14 14 0 0 1-12-7z" fill="#fff" ${line}/>`),
				js: p.acts === undefined ? [] : [`tl.to("#${own} .lid",{scaleY:0.035,svgOrigin:"280 304",duration:0.42,ease:"power3.in"},${t});tl.to("#${own} .alive",{y:9,duration:0.07,yoyo:true,repeat:1},${n(t + 0.42)});`],
			};
		case "server":
			return {
				html: svg("0 0 420 300", [0, 100, 200].map((y) => `<rect x="10" y="${y + 6}" width="400" height="88" rx="14" fill="#fff" ${line}/><g fill="${INK}"><rect x="200" y="${y + 36}" width="176" height="10" rx="5"/><rect x="200" y="${y + 56}" width="120" height="10" rx="5"/></g><circle class="led" cx="58" cy="${y + 50}" r="13" fill="${COLOR.go}" ${line.replace("7", "5")}/><circle class="led" cx="106" cy="${y + 50}" r="13" fill="${COLOR.port}" ${line.replace("7", "5")}/>`).join("")),
				js: [`tl.fromTo("#${own} .led",{opacity:1},{opacity:0.25,duration:0.3,stagger:{each:0.17,yoyo:true,repeat:${Math.ceil(s.duration / 0.3)}},ease:"steps(1)"},0);`],
			};
		case "moon":
			return { html: svg("0 0 200 200", `<path d="M128 14a88 88 0 1 0 58 118A74 74 0 0 1 128 14z" fill="${COLOR.wait}"/>`), js: [] };
		case "sun":
			return {
				html: svg("0 0 300 300", `<g class="rays" stroke="${COLOR.wait}" stroke-width="20" stroke-linecap="round">${Array.from({ length: 12 }, (_, i) => `<path d="M150 14v28" transform="rotate(${i * 30} 150 150)"/>`).join("")}</g><circle cx="150" cy="150" r="82" fill="${COLOR.wait}"/>`),
				js: [`tl.fromTo("#${own} .rays",{rotation:0,svgOrigin:"150 150"},{rotation:${n(s.duration * 14)},svgOrigin:"150 150",duration:${s.duration},ease:"none"},0);`],
			};
	}
}

async function inside(p: Prop, s: StageScene, ctx: BuildCtx, assets: StageAssets): Promise<Built> {
	switch (p.kind) {
		case "face":
			return face(p, s, assets.voice);
		case "app":
			return app(p, s, ctx, assets);
		case "window":
			return windowCard(p, s, ctx);
		case "drawing":
			return drawing(p, s, ctx);
		case "logo": {
			const svg = readFileSync(join(REPO, `apps/desktop/src/lib/agent-logos/${p.agent}.svg`), "utf8").replaceAll("omp-g", `${s.id}-${p.id}-g`);
			return { html: `<div class="logo">${svg}<span>${ctx.esc(p.label)}</span></div>`, js: [] };
		}
		case "words": {
			const words = p.text.split(" ").map((w) => `<span><span>${ctx.esc(w)}</span></span>`);
			const at = p.enter?.at ?? 0;
			return {
				html: `<div class="${p.mono ? "mono" : "words"}" style="font-size:${p.size}px;color:${p.color ?? "#fff"};text-align:${p.align ?? "center"};${p.w ? `width:${p.w}px` : "white-space:nowrap"}">${words.join(" ")}</div>`,
				js: [`tl.from("#${s.id}-${p.id} .words>span>span, #${s.id}-${p.id} .mono>span>span",{yPercent:112,duration:0.55,stagger:0.07,ease:"power4.out"},${at});`],
			};
		}
	}
}

export async function buildStage(s: StageScene, ctx: BuildCtx, assets: StageAssets): Promise<SceneOutput> {
	const html: string[] = [];
	const js: string[] = [];
	for (const [i, p] of s.props.entries()) {
		const own = `${s.id}-${p.id}`;
		const built = await inside(p, s, ctx, assets);
		html.push(`<div class="prop" id="${own}" style="left:${p.x}px;top:${p.y}px;z-index:${p.z ?? i}"><div class="goes"><div class="alive">${built.html}</div></div></div>`);
		js.push(`tl.set("#${own}",{xPercent:-50,yPercent:-50},0);`, ...built.js);
		// Words come in by themselves, a word at a time.
		if (p.enter && p.kind !== "words") {
			const ease = p.enter.from === "fade" ? "none" : p.enter.from === "pop" ? "back.out(2)" : "back.out(1.15)";
			js.push(`tl.fromTo("#${own} .goes",${obj(FAR[p.enter.from])},{x:0,y:0,scale:1,opacity:1,duration:${p.enter.from === "pop" ? 0.45 : 0.6},ease:"${ease}"},${p.enter.at});`);
		} else if (p.enter) js.push(`tl.fromTo("#${own} .goes",{opacity:0},{opacity:1,duration:0.01},${p.enter.at});`);
		if (p.leave) js.push(`tl.to("#${own} .goes",{...${obj(FAR[p.leave.to])},duration:0.4,ease:"power2.in"},${p.leave.at});`);
		for (const m of p.moves ?? [])
			js.push(`tl.to("#${own}",{x:${m.x},y:${m.y},scale:${m.scale ?? 1},rotation:${m.turn ?? 0},duration:0.6,ease:"power3.inOut"},${m.t});`);
	}
	return { html: html.join("\n"), css: CSS, js: js.join("\n") };
}

const CSS = `.prop{position:absolute}
.goes,.alive,.talk,.breath{transform-origin:50% 100%}
.goes{transform-origin:50% 50%}
.breath{position:relative}
.face-state{position:absolute;inset:0}
.face-state svg{display:block;overflow:visible}
.app{position:relative;overflow:hidden;border-radius:18px;background:#0b0c10;box-shadow:0 0 0 5px ${INK},18px 22px 0 rgba(12,16,56,.28)}
.cam{position:absolute;left:0;top:0;transform-origin:0 0}
.cam video,.cam img{position:absolute;left:0;top:0;display:block}
.hand{position:absolute;left:0;top:0;display:block}
.win{box-sizing:border-box;overflow:hidden;border:6px solid ${INK};border-radius:18px;background:${COLOR.paper};color:${INK};box-shadow:10px 12px 0 rgba(12,16,56,.3)}
.win header{display:flex;align-items:center;gap:9px;padding:12px 16px;border-bottom:6px solid ${INK};background:#fff}
.win header b{width:15px;height:15px;border-radius:50%;background:${INK}}
.win header span{margin-left:8px;font:700 25px/1.2 var(--mono);white-space:nowrap}
.win p{margin:0;padding:20px 22px;font:800 40px/1.05 var(--font);font-stretch:75%}
.win.waits,.win.waits header{background:${COLOR.wait}}
.bars{display:grid;gap:20px;padding:24px 22px}
.bars i{display:block;height:17px;border-radius:9px;background:${INK};opacity:.82;transform-origin:0 50%}
.logo{display:flex;align-items:center;gap:20px;padding:16px 28px 16px 18px;border:6px solid ${INK};border-radius:24px;background:#fff;color:${INK};box-shadow:8px 10px 0 rgba(12,16,56,.3);font:800 42px/1 var(--font);font-stretch:80%;white-space:nowrap}
.logo svg{width:62px;height:62px;border-radius:12px}
.words{font-family:var(--font);font-weight:800;font-stretch:68%;letter-spacing:-.012em;line-height:.94;text-wrap:balance}
.mono{font:600 1em/1.2 var(--mono)}
.words>span,.mono>span{display:inline-block;overflow:hidden;vertical-align:top;padding-bottom:.1em;margin-bottom:-.1em}
.words>span>span,.mono>span>span{display:inline-block}`;
