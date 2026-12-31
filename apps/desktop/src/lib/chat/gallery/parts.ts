/** What the chat scenes in `states.ts` are made of: the engines, a composer, a held call, a page and the actions it records. */
import { invoke } from "@tauri-apps/api/core";
import type { ComponentProps } from "svelte";
import type Chat from "../Chat.svelte";
import * as fx from "../fixtures.ts";
import { modeMeaning, modeName } from "../modes.ts";
import { factsOf, type Folder } from "../../projectChat/facts.ts";
import type { Engine, Selection } from "../picker.ts";
import type { PictureRef } from "../wire.ts";

export type Props = ComponentProps<typeof Chat>;
export const said =
	(what: string) =>
	(...args: unknown[]) =>
		void invoke(`gallery:${what}`, { args });

/** Takes the person's words with it: refused (`gallery/backend.ts`), they must come back. */
const given =
	(what: "send" | "deny" | "reply") =>
	(...args: unknown[]) =>
		invoke(`gallery:${what}`, { args });

export const actions: NonNullable<Props["actions"]> = {
	openChild: said("open-child"),
	pick: said("pick"),
	retry: said("retry"),
	trust: said("trust"),
	edit: said("edit"),
	continue: said("continue"),
};

export const engines: Engine[] = [
	{
		id: "claude",
		name: "Claude Code",
		version: "2.4.1",
		state: "ready",
		models: [
			{
				id: "claude-opus-5-6",
				name: "Claude Opus 5.6",
				efforts: [
					{ id: "low", name: "Low" },
					{ id: "medium", name: "Medium" },
					{ id: "high", name: "High" },
				],
				fast: true,
			},
			{ id: "claude-sonnet-5-6", name: "Claude Sonnet 5.6" },
		],
	},
	{ id: "codex", name: "Codex", state: "loading", models: [{ id: "gpt-6", name: "GPT-6" }] },
	{ id: "omp", name: "omp", state: "signed_out", models: [] },
	{ id: "opencode", name: "OpenCode", state: "missing", models: [] },
];
export const selection: Selection = { engine: "claude", model: "claude-opus-5-6", effort: "medium" };

export const PEDIDO = "Adicione cupom de desconto ao carrinho e abra um PR.";
export const LONG_ANSWER = `The coupon is applied **before tax**, in \`src/cart/coupon.ts:12\`.

1. an expired code is refused
2. an unknown code says so
   - in the cart, not in a toast

- [x] tests written
- [ ] two coupons at once

\`\`\`ts
export const total = (items: Item[], coupon?: Coupon) => withTax(sum(items) * (1 - (coupon && !expired(coupon) ? coupon.rate : 0)));
\`\`\`

| Case | Before | After |
|---|---|---|
| R$ 200,00 with \`WELCOME10\` | R$ 220,00 | R$ 198,00 |
| expired code | accepted | refused with a message |`;
export const ask = {
	question: "Which database should the shop use for coupons?",
	options: [
		{ key: "pg", title: "PostgreSQL", detail: "What the orders already use" },
		{ key: "sqlite", title: "SQLite" },
	],
};
export const plan = {
	type: "plan",
	items: [
		{ text: "Read the cart", status: "done" },
		{ text: "Create the coupon", status: "active" },
		{ text: "Run the tests", status: "pending" },
		{ text: "Open the pull request", status: "pending" },
	],
};
type Asks = NonNullable<Props["decisions"]>["asks"];
const decisions = (asks: Asks, extra: Partial<NonNullable<Props["decisions"]>> = {}): Props["decisions"] => ({
	asks,
	cwd: "/projects/shop",
	engine: "Claude Code",
	place: "shop · feat/coupon",
	allow: said("allow"),
	deny: given("deny"),
	reply: given("reply"),
	dismiss: said("dismiss"),
	openFile: said("open-file"),
	...extra,
});
/** A call held for the person, above the box. */
export const held = (
	tool: string,
	input: Record<string, unknown>,
	extra: Partial<Asks[number]> = {},
): Props => {
	const ask = { id: "r1", kind: "approval", tool, input, takes_reason: true, ...extra } as Asks[number];
	return base({
		turns: fx.turns({
			input: { id: "t1", sent: { text: PEDIDO } },
			events: [
				...fx.WORK,
				fx.waiting("call"),
				{ type: "approval_held", req: "r1", tool, expires_at: Math.floor(Date.now() / 1000) + 1740 },
			],
		}),
		composer: composer({ working: true }),
		decisions: decisions([ask]),
	});
};
export const push = (): Props =>
	held(
		"Bash",
		{ command: "git push -u origin feat/coupon" },
		{ always: true, rules: ["Bash(git push -u origin feat/coupon)"] },
	);
export const choices = (id: string, header: string, question: string, labels: string[], multi = false) => ({
	id,
	header,
	question,
	multi,
	options: labels.map((label) => ({ label })),
});
export const asked = (questions: ReturnType<typeof choices>[]): Props =>
	base({
		turns: fx.turns({
			input: { id: "t1", sent: { text: PEDIDO } },
			events: [
				...fx.WORK,
				fx.say("why", "Before I write the coupon table I need to know where it lives."),
				fx.waiting("question"),
			],
		}),
		composer: composer({ working: true, answering: true }),
		decisions: decisions([{ id: "q", kind: "question", tool: "AskUserQuestion", questions }]),
	});

export const child = (id: string, name: string, kind: string, state: string, extra: fx.Ev = {}) => ({
	type: "child",
	id,
	name,
	kind,
	state,
	...extra,
});

export const composer = (extra: Partial<Props["composer"]> = {}): Props["composer"] => ({
	draftKey: "gallery",
	name: "Rui",
	onsend: given("send"),
	onstop: said("stop"),
	context: { used: 61_000, max: 200_000 },
	models: { engines, selection, onselect: said("model"), onrefresh: said("refresh"), onfix: said("fix") },
	commands: [{ name: "compact", description: "Shorten the conversation" }],
	files: ["src/cart/cart.ts"],
	...extra,
});
export const shot = (hash: string, extra: Partial<PictureRef> & { call_id?: string } = {}) => ({
	type: "picture",
	hash,
	name: `${hash}.svg`,
	mime: "image/svg+xml",
	width: 1280,
	height: 800,
	bytes: 9000,
	origin: "browser",
	target: "localhost:3000/cart",
	...extra,
});
/** A page as the browser would capture it, one colour per picture. */
export const page = (hash: string) => {
	const hue = [...hash].reduce((n, c) => n + c.charCodeAt(0) * 37, 0) % 360;
	const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="1280" height="800"><rect width="1280" height="800" fill="#f4f5f8"/><rect width="1280" height="96" fill="hsl(${hue} 55% 42%)"/><g fill="#d7dae2"><rect x="64" y="160" width="760" height="120" rx="16"/><rect x="64" y="312" width="760" height="120" rx="16"/><rect x="880" y="160" width="336" height="272" rx="16"/></g><rect x="912" y="348" width="272" height="56" rx="12" fill="hsl(${hue} 55% 42%)"/><text x="64" y="62" font-family="sans-serif" font-size="40" fill="#fff">Cart · coupon</text></svg>`;
	return `data:image/svg+xml,${encodeURIComponent(svg)}`;
};
const loadPicture: Props["loadPicture"] = (picture) => Promise.resolve(page(picture.hash));
const readPicture: Props["readPicture"] = async (picture) => (await fetch(page(picture.hash))).blob();
export const PICTURED: fx.Ev[] = [
	...fx.WORK,
	fx.start("p", "Browser", "localhost:3000/cart"),
	shot("before", { call_id: "p" }),
	shot("middle", { call_id: "p", width: 390, height: 844, target: "localhost:3000/cart (phone)" }),
	shot("after", { call_id: "p" }),
];

/** What a place knows to be true of its folder. */
export const starters = [
	{
		id: "last",
		label: "Continue: Add a discount coupon to the cart",
		detail: "Yesterday",
		onpick: said("last"),
	},
	{
		id: "diff",
		label: "Look at what changed",
		detail: "3 files changed, not committed",
		onpick: said("diff"),
	},
];

export const rui = { seed: "rui", name: "Rui", detail: "loja-orbita" };
export const base = (extra: Partial<Props>): Props => ({
	turns: [],
	composer: composer(),
	crewmate: rui,
	actions,
	loadPicture,
	readPicture,
	savePicture: said("save"),
	onstopchild: said("stop-child"),
	...extra,
});

/** A turn stopped by a wall, with the engine's words and, when it said one, when the limit ends. */
export const wall = (title: string, detail: string, resets?: number) =>
	base({
		turns: fx.turns({
			input: { id: "t1", sent: { text: PEDIDO }, error: { title, detail } },
			events: [
				...fx.WORK,
				...(resets
					? [{ type: "retrying", why: "usage_limit", attempt: 1, max: 1, delay_ms: 1, resets_at: resets }]
					: []),
				fx.failed,
			],
		}),
	});

export const folderStatus = (paths: string[], ahead: number) => ({
	branch: "feat/coupon",
	upstream: "origin/feat/coupon",
	ab: `+${ahead} -0`,
	base: "main",
	vs_base: null,
	entries: paths.map((path) => ({ path, x: ".", y: "M" })),
	operation: null,
});

/** The first screen of a project chat, its rows made by the app's own rules; read late, so they follow the language. */
export const firstScreen = (folder: Folder) => ({
	name: "loja-orbita",
	detail: "feat/coupon",
	get facts() {
		return factsOf(folder, said("write"));
	},
	get quiet() {
		return !factsOf(folder, said("write")).length;
	},
	get rules() {
		return { name: modeName("manual"), meaning: modeMeaning("manual")! };
	},
});
