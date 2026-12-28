/**
 * The new chat (atlas#1544) in the states a person meets it in: what each gallery scene `chat-next-*` draws. Every action
 * is recorded as a call, so the gallery can tell a button that does something from a dead one.
 */
import { invoke } from "@tauri-apps/api/core";
import type { ComponentProps } from "svelte";
import type Chat from "../Chat.svelte";
import * as fx from "../fixtures.ts";
import { modeMeaning, modeName } from "../modes.ts";
import { ago } from "../../components/sidebar/discovery.ts";
import { factsOf, type Folder } from "../../projectChat/facts.ts";
import { SESSION } from "./session.ts";
import type { Engine, Selection } from "../picker.ts";
import type { PictureRef } from "../wire.ts";

type Props = ComponentProps<typeof Chat>;
export const said =
	(what: string) =>
	(...args: unknown[]) =>
		void invoke(`gallery:${what}`, { args });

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

const PEDIDO = "Adicione cupom de desconto ao carrinho e abra um PR.";
const LONG_ANSWER = `The coupon is applied **before tax**, in \`src/cart/coupon.ts:12\`.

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
const ask = {
	question: "Which database should the shop use for coupons?",
	options: [
		{ key: "pg", title: "PostgreSQL", detail: "What the orders already use" },
		{ key: "sqlite", title: "SQLite" },
	],
};
const plan = {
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
	deny: said("deny"),
	reply: said("reply"),
	dismiss: said("dismiss"),
	openFile: said("open-file"),
	...extra,
});
/** A call held for the person, above the box. */
const held = (tool: string, input: Record<string, unknown>, extra: Partial<Asks[number]> = {}): Props => {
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
const push = (): Props =>
	held(
		"Bash",
		{ command: "git push -u origin feat/coupon" },
		{ always: true, rules: ["Bash(git push -u origin feat/coupon)"] },
	);
const choices = (id: string, header: string, question: string, labels: string[], multi = false) => ({
	id,
	header,
	question,
	multi,
	options: labels.map((label) => ({ label })),
});
const asked = (questions: ReturnType<typeof choices>[]): Props =>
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

const child = (id: string, name: string, kind: string, state: string, extra: fx.Ev = {}) => ({
	type: "child",
	id,
	name,
	kind,
	state,
	...extra,
});

const composer = (extra: Partial<Props["composer"]> = {}): Props["composer"] => ({
	draftKey: "gallery",
	name: "Rui",
	onsend: said("send"),
	onstop: said("stop"),
	context: { used: 61_000, max: 200_000 },
	models: { engines, selection, onselect: said("model"), onrefresh: said("refresh"), onfix: said("fix") },
	commands: [{ name: "compact", description: "Shorten the conversation" }],
	files: ["src/cart/cart.ts"],
	...extra,
});
const shot = (hash: string, extra: Partial<PictureRef> & { call_id?: string } = {}) => ({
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
const page = (hash: string) => {
	const hue = [...hash].reduce((n, c) => n + c.charCodeAt(0) * 37, 0) % 360;
	const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="1280" height="800"><rect width="1280" height="800" fill="#f4f5f8"/><rect width="1280" height="96" fill="hsl(${hue} 55% 42%)"/><g fill="#d7dae2"><rect x="64" y="160" width="760" height="120" rx="16"/><rect x="64" y="312" width="760" height="120" rx="16"/><rect x="880" y="160" width="336" height="272" rx="16"/></g><rect x="912" y="348" width="272" height="56" rx="12" fill="hsl(${hue} 55% 42%)"/><text x="64" y="62" font-family="sans-serif" font-size="40" fill="#fff">Cart · coupon</text></svg>`;
	return `data:image/svg+xml,${encodeURIComponent(svg)}`;
};
const loadPicture: Props["loadPicture"] = (picture) => Promise.resolve(page(picture.hash));
const PICTURED: fx.Ev[] = [
	...fx.WORK,
	fx.start("p", "Browser", "localhost:3000/cart"),
	shot("before", { call_id: "p" }),
	shot("middle", { call_id: "p", width: 390, height: 844, target: "localhost:3000/cart (phone)" }),
	shot("after", { call_id: "p" }),
];

/** What a place knows to be true of its folder. */
const starters = [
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

const rui = { seed: "rui", name: "Rui", detail: "loja-orbita" };
const base = (extra: Partial<Props>): Props => ({
	turns: [],
	composer: composer(),
	crewmate: rui,
	actions,
	loadPicture,
	savePicture: said("save"),
	onstopchild: said("stop-child"),
	...extra,
});

/** A turn stopped by a wall, with the engine's words and, when it said one, when the limit ends. */
const wall = (title: string, detail: string, resets?: number) =>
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

const folderStatus = (paths: string[], ahead: number) => ({
	branch: "feat/coupon",
	upstream: "origin/feat/coupon",
	ab: `+${ahead} -0`,
	base: "main",
	vs_base: null,
	entries: paths.map((path) => ({ path, x: ".", y: "M" })),
	operation: null,
});

/** The first screen of a project chat, its rows made by the app's own rules; read late, so they follow the language. */
const firstScreen = (folder: Folder) => ({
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

/** A scene's props by name. Built when asked: the fixtures' clocks start now. */
export const STATES: Record<string, () => Props> = {
	first: () =>
		base({
			turns: fx.turns({
				input: {
					id: "t1",
					phase: "queued",
					sent: { text: "Oi!", state: "queued" },
					stage: { code: "checking_engine" },
					engine: "Claude Code",
				},
			}),
			composer: composer({ working: true }),
		}),
	working: () =>
		base({
			turns: fx.turns({
				input: { id: "t1", sent: { text: PEDIDO } },
				events: [...fx.WORK, plan, fx.start("z", "Edit", "src/cart/coupon.ts")],
				writing: "The coupon is in place. Now I'm checking that an expired code is refused",
			}),
			composer: composer({
				working: true,
				queue: [{ id: "q1", text: "Then update the changelog." }],
				onqueue: said("queue"),
			}),
		}),
	group: () =>
		base({
			turns: fx.turns(
				{ input: { id: "t0", sent: { text: PEDIDO } }, events: fx.DONE, ago: 600 },
				{
					input: { id: "t1", sent: { text: "Run the tests again." } },
					events: [
						fx.running,
						...fx.call("a", "Read", "src/a.ts"),
						...fx.call("b", "Bash", "bun test", false),
						...fx.call("c", "Grep", "coupon"),
					],
				},
			),
			composer: composer({ working: true }),
		}),
	children: () =>
		base({
			turns: fx.turns({
				input: { id: "t1", sent: { text: "Review the whole checkout." } },
				events: [
					fx.running,
					fx.say("m", "I'm splitting this between two helpers and Lia."),
					child("k1", "explorer", "subagent", "running", { title: "Map the checkout" }),
					fx.start("x", "Grep", "total(", "k1"),
					child("k2", "Lia", "delegation", "waiting", {
						title: "Review the copy",
						task: { crewmate_id: "lia", task_id: "t9" },
					}),
					child("k3", "tests", "subagent", "failed", { result: "3 tests failed" }),
					child("k4", "bun run dev", "background", "running"),
					child("k5", "linter", "subagent", "failed"),
				],
			}),
			composer: composer({ working: true }),
		}),
	needs: push,
	"needs-edit": () =>
		held("Edit", {
			file_path: "/projects/shop/src/cart/cart.ts",
			old_string: "export const total = (items) =>\n  items.reduce(sum, 0);",
			new_string:
				"export const total = (items, coupon) => {\n  const full = items.reduce(sum, 0);\n  return coupon ? apply(coupon, full) : full;\n};",
		}),
	"needs-long-diff": () =>
		held("Write", {
			file_path: "/projects/shop/src/cart/table.ts",
			content: Array.from({ length: 450 }, (_, i) => `export const coupon${i} = ${i};`).join("\n"),
		}),
	"needs-plan-partial": () =>
		held(
			"bash",
			{},
			{
				plan: "Plan: coupons\n\n1. Add coupon.ts with the expiry rule.",
				plan_partial: true,
				plan_file: "/Users/ana/.omp/plans/coupons.md",
			},
		),
	"needs-compound": () =>
		held("Bash", {
			command:
				'bun run build && git add -A && git commit -m "feat(cart): coupons" && git push origin HEAD | tee /tmp/push.log; rm -rf dist',
		}),
	"needs-plan": () =>
		held(
			"ExitPlanMode",
			{
				plan: "## Coupons\n\n1. Add `coupon.ts` with the expiry rule.\n2. Apply it in the cart total.\n3. Test an expired code.\n\nNothing is pushed until you say so.",
			},
			{},
		),
	"needs-web": () =>
		held(
			"WebFetch",
			{ url: "https://docs.stripe.com/api/coupons/create?lang=node" },
			{ always: true, rules: ["WebFetch(domain:docs.stripe.com)"] },
		),
	question: () =>
		asked([
			{
				...choices("db", "Database", "Which database should the shop use for coupons?", []),
				options: [{ label: "PostgreSQL" }, { label: "SQLite" }],
			},
		]),
	"question-set": () =>
		asked([
			choices("db", "Database", "Which database should the shop use for coupons?", ["PostgreSQL", "SQLite"]),
			choices("ex", "Expiry", "When does a coupon expire?", ["After 30 days", "Never"]),
			choices("pr", "Pull request", "Open it as a draft?", ["Yes", "No"]),
		]),
	"question-many": () =>
		asked([
			choices(
				"where",
				"Screens",
				"Where should the coupon box appear?",
				["Cart", "Checkout", "Receipt"],
				true,
			),
		]),
	receipts: () =>
		base({
			turns: fx.turns({
				input: {
					id: "t1",
					sent: { text: PEDIDO },
					questions: [{ ...ask, answer: { text: "PostgreSQL", by: "desktop" } }],
				},
				events: [
					fx.running,
					fx.waiting("question"),
					fx.running,
					fx.start("a", "Bash", "bun add dayjs"),
					{ type: "approval_held", req: "r1", tool: "Bash", expires_at: 0 },
					{ type: "approval_resolved", req: "r1", decision: "allow", source: "person", by: "desktop" },
					{ type: "tool_ended", call_id: "a", tool: "Bash", ok: true },
					fx.start("b", "Bash", "git push origin main"),
					{ type: "approval_held", req: "r2", tool: "Bash", expires_at: 0 },
					{
						type: "approval_resolved",
						req: "r2",
						decision: "deny",
						source: "person",
						by: "desktop",
						reason: "open a pull request instead",
					},
					{ type: "tool_ended", call_id: "b", tool: "Bash", ok: false },
					fx.say("m", "I'll open a pull request from a branch.", true),
					fx.done,
				],
			}),
		}),
	failed: () =>
		base({
			turns: fx.turns(
				{
					input: {
						id: "t1",
						sent: { text: PEDIDO },
						error: {
							title: "The engine stopped: the plan's limit was reached.",
							detail: "429 rate_limit_error: usage limit reached",
						},
					},
					events: [...fx.WORK, fx.failed],
				},
				{
					input: {
						id: "t2",
						sent: {
							text: "Try again with the smaller model.",
							state: "failed",
							error: "The server did not answer.",
						},
					},
				},
			),
			composer: composer({
				blocked: { title: "Claude Code is not signed in", action: "Sign in", onaction: said("sign-in") },
			}),
		}),
	stopped: () =>
		base({
			turns: fx.turns({ input: { id: "t1", sent: { text: PEDIDO } }, events: [...fx.WORK, fx.cancelled] }),
			composer: composer({
				queue: [
					{ id: "q1", text: "Then update the changelog." },
					{ id: "q2", text: "And tell Lia." },
				],
				paused: true,
				stopped: true,
				onqueue: said("queue"),
				onresume: said("resume"),
				onsendnow: said("send-now"),
			}),
		}),
	"finish-one": () =>
		base({
			turns: fx.turns({
				input: { id: "t1", sent: { text: PEDIDO } },
				events: [
					fx.running,
					...fx.edit("e", "src/cart/coupon.ts", 12, 3),
					fx.say("m1", "Done.", true),
					fx.done,
				],
			}),
		}),
	"finish-checks": () =>
		base({
			turns: fx.turns({
				input: { id: "t1", sent: { text: PEDIDO } },
				events: [
					fx.running,
					{
						...fx.start("e", "Edit", "src/cart/coupon.ts"),
						detail: {
							input: {
								file_path: "src/cart/coupon.ts",
								old_string: "return total;",
								new_string: "const off = coupon?.value ?? 0;\nreturn Math.max(0, total - off);",
							},
						},
					},
					{
						type: "tool_ended",
						call_id: "e",
						tool: "Edit",
						ok: true,
						files: [{ path: "src/cart/coupon.ts", op: "edited", added: 2, removed: 1 }],
					},
					...fx.edit("f", "src/cart/a-very-long-file-name-that-does-not-fit-a-narrow-pane.test.ts", 40, 0),
					...fx.call("1", "Bash", "bun test src/cart"),
					...fx.call("2", "Bash", "bun run typecheck", false),
					...fx.call("3", "Bash", "bun run lint | tail -5"),
					fx.say("m1", "The coupon works; the typecheck fails.", true),
					fx.done,
				],
			}),
		}),
	"finish-nothing": () =>
		base({
			turns: fx.turns({
				input: { id: "t1", sent: { text: "How does the cart total work?" } },
				events: [
					fx.running,
					...fx.call("a", "Read", "src/cart/cart.ts"),
					fx.say("m1", "It adds the lines and subtracts the coupon.", true),
					fx.done,
				],
			}),
		}),
	"finish-terminal": () =>
		base({
			turns: fx.turns(
				{
					input: { id: "t1", sent: { text: PEDIDO } },
					events: [fx.running, fx.say("m1", "Done.", true), fx.done],
				},
				{
					input: { id: "h1", terminal: true, sent: { text: "Fix the lint." } },
					events: [...fx.edit("e", "src/a.ts", 1, 1), fx.say("m2", "Fixed.", true), fx.done],
				},
				{
					input: { id: "h2", terminal: true, sent: { text: "Commit it." } },
					events: [fx.say("m3", "Committed.", true), fx.done],
				},
			),
		}),
	"finish-limit": () => wall("Claude Code reached its usage limit", "429 usage limit reached"),
	"finish-limit-reset": () =>
		wall("Claude Code reached its usage limit", "429 usage limit reached", fx.startOf(-7200)),
	"finish-signed-out": () => ({
		...wall("Claude Code is not signed in", "401 unauthorized: please run /login"),
		composer: composer({
			blocked: { title: "Sign in to send", held: true },
		}),
	}),
	cut: () =>
		base({
			turns: fx.turns({
				input: { id: "t1", sent: { text: PEDIDO, state: "unknown" }, cut: true },
				events: [...fx.WORK, fx.start("z", "Bash", "bun run build")],
			}),
		}),
	offline: () =>
		base({
			turns: fx.turns({ input: { id: "t1", sent: { text: PEDIDO } }, events: fx.WORK }),
			options: { offline: true },
			composer: composer({
				blocked: {
					title: "The server is unreachable. This is the last copy, read only.",
					action: "Try again",
					onaction: said("reconnect"),
					readOnly: true,
				},
			}),
		}),
	done: () =>
		base({
			turns: fx.turns({
				input: { id: "t1", sent: { text: PEDIDO } },
				events: [
					...fx.WORK,
					{ type: "notice", code: "engine_switched", params: { engine: "Codex" } },
					fx.say("m1", fx.ANSWER, true),
					fx.done,
				],
			}),
		}),
	pictures: () =>
		base({
			turns: fx.turns({
				input: {
					id: "t1",
					sent: {
						text: "Make the cart look like this.",
						images: [
							{ hash: "mock", mime: "image/svg+xml", width: 1280, height: 800, bytes: 1, origin: "person" },
						],
					},
				},
				events: [
					...PICTURED,
					fx.start("x", "Bash", "bun test src/cart"),
					fx.start("y", "Grep", "applyCoupon"),
				],
			}),
			composer: composer({ working: true }),
		}),
	"pictures-done": () =>
		base({
			turns: fx.turns({
				input: { id: "t1", sent: { text: PEDIDO } },
				events: [
					...PICTURED,
					{ type: "tool_ended", call_id: "p", tool: "Browser", ok: true },
					shot("gone", { call_id: "p", state: "removed" }),
					shot("big", { call_id: "p", state: "too_big" }),
					...[1, 2, 3, 4, 5, 6, 7].map((n) => shot(`more${n}`, { call_id: "p" })),
					fx.say("m1", fx.ANSWER, true),
					fx.done,
				],
			}),
		}),
	/** The agent looks at a page: it is large while the turn goes on. */
	looking: () =>
		base({
			turns: fx.turns({
				input: { id: "t1", sent: { text: PEDIDO } },
				events: [
					...fx.WORK,
					fx.start("p", "Browser", "localhost:3000/cart"),
					shot("before", { call_id: "p" }),
					{ type: "tool_ended", call_id: "p", tool: "Browser", ok: true },
				],
			}),
			composer: composer({ working: true }),
		}),
	/** A second look at the same page: the handle between before and after. */
	compare: () =>
		base({
			turns: fx.turns({
				input: { id: "t1", sent: { text: PEDIDO } },
				events: [
					...fx.WORK,
					fx.start("p", "Browser", "localhost:3000/cart"),
					shot("before", { call_id: "p" }),
					{ type: "tool_ended", call_id: "p", tool: "Browser", ok: true },
					...fx.edit("f", "src/cart/CartSummary.svelte", 18, 11),
					fx.start("q", "Browser", "localhost:3000/cart"),
					shot("after", { call_id: "q" }),
				],
			}),
			composer: composer({ working: true }),
		}),
	/** An edit happening: its lines, and the turn's counts so far. */
	editing: () =>
		base({
			turns: fx.turns({
				input: { id: "t1", sent: { text: PEDIDO } },
				events: [
					...fx.WORK,
					{
						type: "tool_started",
						call_id: "z",
						tool: "Edit",
						summary: "src/cart/total.ts",
						detail: {
							input: {
								old_string: "const gross = sum(items);\nreturn withTax(gross);",
								new_string:
									"const gross = sum(items);\nconst off = coupon && !expired(coupon) ? gross * coupon.rate : 0;\nreturn withTax(gross - off);",
							},
						},
					},
				],
				ago: 40,
			}),
			composer: composer({ working: true }),
		}),
	/** A plan with much work under it: scrolled away, the strip above the box says where it stands. */
	"plan-away": () =>
		base({
			turns: fx.turns({
				input: { id: "t1", sent: { text: PEDIDO } },
				events: [
					fx.running,
					plan,
					...Array.from({ length: 24 }, (_, i) =>
						fx.say(`m${i}`, `Step ${i + 1}: the cart reads its total from one place now.`),
					),
					fx.start("z", "Bash", "bun test src/cart"),
				],
			}),
			composer: composer({ working: true }),
		}),
	empty: () => base({ composer: composer({ working: false }), starters }),
	"empty-project": () =>
		base({
			crewmate: undefined,
			project: firstScreen({
				failed: { name: "api", line: "Error: connect ECONNREFUSED 127.0.0.1:5432" },
				status: folderStatus(["src/cart/coupon.ts", "src/cart/total.ts", "README.md", "notes.md"], 2),
				numstat: {
					"src/cart/coupon.ts": { added: 42, removed: 3 },
					"src/cart/total.ts": { added: 6, removed: 18 },
					"README.md": { added: 2, removed: 0 },
				},
				get past() {
					const when = ago(Date.now() / 1000 - 86_400);
					return { words: "Coupon at checkout", when, engine: "Claude Code", open: said("past") };
				},
			}),
			composer: composer({ name: undefined }),
		}),
	"empty-project-one": () =>
		base({
			crewmate: undefined,
			project: firstScreen({ status: folderStatus([], 1) }),
			composer: composer({ name: undefined }),
		}),
	"empty-project-none": () =>
		base({
			crewmate: undefined,
			project: firstScreen({ status: folderStatus([], 0) }),
			composer: composer({ name: undefined }),
		}),
	trust: () =>
		base({
			turns: fx.turns({
				input: {
					id: "t1",
					phase: "queued",
					sent: { text: PEDIDO, state: "queued" },
					trust: {
						folder: "~/projects/loja-orbita",
						runs: [
							{
								kind: "hook",
								name: "PreToolUse",
								command: "./scripts/guard.sh --strict",
								file: ".claude/settings.json",
								new: true,
							},
							{ kind: "mcp", name: "linear", command: "npx -y @linear/mcp-server" },
							{ kind: "mcp", name: "postgres", command: "./tools/db-mcp --read-only", file: ".mcp.json" },
							{
								kind: "helper",
								name: "apiKeyHelper",
								command: "./scripts/token.sh",
								file: ".claude/settings.json",
							},
							{ kind: "env", name: "ANTHROPIC_BASE_URL", command: "https://proxy.example.dev" },
							{ kind: "allow", name: "Bash(npm run *)", file: ".claude/settings.json" },
						],
					},
				},
			}),
			composer: composer({ working: true }),
		}),
	answer: () =>
		base({
			turns: fx.turns({
				input: { id: "t1", sent: { text: PEDIDO } },
				events: [...fx.WORK, fx.say("m1", LONG_ANSWER, true), fx.done],
			}),
			composer: composer({ files: ["src/cart/coupon.ts", "src/cart/total.ts"] }),
			files: { root: "/w/loja-orbita", open: said("open-file") },
		}),
	long: () => base({ turns: fx.turns(...fx.history(40)) }),
	session: () => base({ turns: fx.turns(...SESSION) }),
	/** A call the person stopped, one they allowed, and a turn of less than a second. */
	"stopped-call": () =>
		base({
			turns: fx.turns(
				{
					input: { id: "t0", sent: { text: "go" } },
					events: [fx.running, ...fx.call("a", "Read", "src/a.ts"), fx.say("m", "done", true), fx.done],
					step: 0,
				},
				{
					input: { id: "t1", sent: { text: "go" } },
					events: [
						fx.running,
						fx.start("z", "Bash", "touch a && sleep 30"),
						{ type: "approval_held", req: "r1", tool: "Bash", expires_at: 0 },
						{ type: "approval_resolved", req: "r1", decision: "allow", source: "person" },
						{ type: "tool_ended", call_id: "z", tool: "Bash", ok: false },
						fx.cancelled,
					],
					step: 1,
				},
			),
		}),
	/** The engine died with the message on its way: nothing shows it was read. */
	"cut-unconfirmed": () =>
		base({
			turns: fx.turns({
				input: { id: "t1", sent: { text: PEDIDO, state: "unknown" }, cut: true },
				events: [fx.running],
			}),
		}),
	/** An engine that says nothing for more than five minutes. */
	silent: () =>
		base({
			turns: fx.turns({
				input: { id: "t1", sent: { text: PEDIDO }, engine: "Claude Code" },
				events: [fx.running, ...fx.call("a", "Read", "src/cart/cart.ts")],
				ago: 400,
			}),
			composer: composer({ working: true }),
			actions: { ...actions, terminal: said("terminal") },
		}),
	/** A conversation longer than the window that ends in a held call. */
	"needs-long": () => {
		const needs = STATES.needs!();
		return { ...needs, turns: [...fx.turns(...fx.history(8)), ...needs.turns.map((t) => ({ ...t }))] };
	},
	"long-words": () =>
		base({
			crewmate: { seed: "rui", name: "Guilhermina Albuquerque de Vasconcelos", detail: "loja-orbita" },
			turns: fx.turns({
				input: {
					id: "t1",
					sent: {
						text: `Verifique a ${"incomprehensibilidadeextraordinariamentelonga".repeat(2)} em src/uma/pasta/muito/funda/que/nao/acaba/nunca/cupom.ts`,
					},
				},
				events: [
					fx.running,
					...fx.call(
						"a",
						"Read",
						"src/uma/pasta/muito/funda/que/nao/acaba/nunca/mais/cupom-de-desconto-do-carrinho.ts",
					),
					...fx.edit(
						"b",
						"src/uma/pasta/muito/funda/que/nao/acaba/nunca/mais/cupom-de-desconto-do-carrinho.ts",
						1204,
						988,
					),
					fx.say(
						"m",
						"Inconstitucionalissimamente longo: https://exemplo.com/um/endereco/que/nao/tem/onde/quebrar/nunca/jamais",
						true,
					),
					fx.done,
				],
			}),
		}),
};

/** The names a gallery scene can ask for. */
export const picked = (name: keyof typeof STATES) => STATES[name]!();
