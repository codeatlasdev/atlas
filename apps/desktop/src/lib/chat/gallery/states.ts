/**
 * The new chat (atlas#1544) in the states a person meets it in: what each gallery scene `chat-next-*` draws. Every action
 * is recorded as a call, so the gallery can tell a button that does something from a dead one.
 */
import * as fx from "../fixtures.ts";
import { ago } from "../../components/sidebar/discovery.ts";
import { SESSION } from "./session.ts";
import {
	LONG_ANSWER,
	PEDIDO,
	PICTURED,
	actions,
	ask,
	asked,
	base,
	child,
	choices,
	composer,
	firstScreen,
	folderStatus,
	held,
	page,
	plan,
	push,
	rui,
	said,
	shot,
	starters,
	wall,
	type Props,
} from "./parts.ts";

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
	/** Sent and not taken: the task before it is still closing. */
	held: () =>
		base({
			turns: fx.turns({
				input: {
					id: "t1",
					phase: "queued",
					sent: { text: PEDIDO, state: "queued" },
					stage: { code: "cleaning_previous", since: Date.now() - 80_000 },
				},
			}),
			composer: composer({ working: true }),
		}),
	/** The provider refused and the engine waits to try again. */
	retrying: () =>
		base({
			turns: fx.turns({
				input: { id: "t1", sent: { text: PEDIDO } },
				events: [fx.running, { type: "retrying", why: "overloaded", attempt: 2, max: 5, delay_ms: 60_000 }],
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
	/** Another agent's message, question and answer, an advisor, and omp's own calls to agents. */
	agents: () =>
		base({
			turns: fx.turns({
				input: {
					id: "t1",
					sent: {
						text: "Status from the pipeline session, so nothing is done twice.\n\n- detector sweep and tracker are mine\n- `tools/alpr-train` is yours",
						at: Date.now() - 400_000,
						from: { kind: "agent", name: "several_ocrs/omp-2", engine: "omp", mail: "q0" },
					},
					marks: [
						{ id: "sent", at: Date.now() - 100_000 },
						{ id: "refused", at: Date.now() - 100_000 },
					],
				},
				events: [
					fx.running,
					...fx.call("a", "read", "agent://"),
					...fx.call("b", "write", "agent://36064"),
					{
						type: "said",
						id: "s1",
						text: "Can I start the training now, or is the disk still yours?",
						images: [],
						from: { kind: "agent", name: "several_ocrs/omp-3", engine: "omp", mail: "q1", ask: true },
					},
					{
						type: "said",
						id: "s2",
						text: "The phone is free. The new ONNX beats the bar: **0.861** exact.",
						images: [],
						from: { kind: "agent", name: "wt/claude", engine: "claude", mail: "q2", reply_to: "q9" },
					},
					{
						type: "notice",
						code: "advisor",
						params: { note: "Check the free disk before pulling 5 GB of data.", severity: "concern" },
					},
					fx.say("m", "I told omp-3 to wait for the disk and passed the phone to the sweep.", true),
					fx.done,
				],
			}),
		}),
	/** A job behind the turn and the agent waiting for it and for a helper. */
	jobs: () =>
		base({
			turns: fx.turns({
				input: { id: "t1", sent: { text: "Run the whole suite and fix what fails." } },
				events: [
					fx.running,
					...fx.call("a", "bash", "cargo test --workspace"),
					child("bg_1", "bg_1", "background", "running", { title: "cargo test --workspace" }),
					child("Reviewer", "Reviewer", "subagent", "running", { title: "Review the parser" }),
					fx.start("w", "wait", ""),
				],
			}),
			composer: composer({ working: true }),
		}),
	/** A helper's own run: the task the parent wrote is a brief, not the person's bubble. */
	brief: () =>
		base({
			turns: fx.turns({
				input: {
					id: "t1",
					sent: {
						text: "## Target\nThe sign-in screen of `apps/web`.\n\n## Change\n1. Keep the typed e-mail after an error.\n2. Say why it failed.\n\n## Acceptance\n- a test for each\n- screenshots in light and dark",
						from: { kind: "parent", name: "omp", engine: "omp" },
					},
				},
				events: [
					fx.running,
					...fx.call("a", "read", "apps/web/src/sign-in.ts"),
					fx.start("b", "edit", "apps/web/src/sign-in.ts"),
				],
			}),
		}),
};

/** The names a gallery scene can ask for. */
export const picked = (name: keyof typeof STATES) => STATES[name]!();
