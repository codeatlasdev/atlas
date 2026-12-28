/**
 * One afternoon of work, scripted: what the gallery's `chat-next-session` draws and what an agent instance replays. Seven
 * turns with edits, a plan, pictures, two helpers, an approval, a stopped call and a long answer with code and a table.
 */
import * as fx from "../fixtures.ts";

const shot = (hash: string, id: string, target = "localhost:3000/cart") => ({
	...fx.capture(hash, id),
	target,
});
const allow = (req: string, tool: string) => [
	{ type: "approval_held", req, tool, rule: `${tool}(git push:*)`, expires_at: 0 },
	{ type: "approval_resolved", req, decision: "allow", source: "person" },
];
const plan = (done: number) => ({
	type: "plan",
	items: [
		"Read how the cart computes its total",
		"Create the coupon and apply it before tax",
		"Show the discount in the cart",
		"Cover expired and unknown codes",
	].map((text, i) => ({ text, status: i < done ? "done" : i === done ? "active" : "pending" })),
});
const helper = (id: string, name: string, state: string, extra: fx.Ev = {}) => ({
	type: "child",
	id,
	name,
	kind: "subagent",
	state,
	...extra,
});

const TABLE = `The discount is applied **before tax**, so the receipt and the invoice agree.

\`\`\`ts
export function totalOf(items: Item[], coupon?: Coupon): Money {
	const gross = sum(items);
	const off = coupon && !expired(coupon) ? gross * coupon.rate : 0;
	return withTax(gross - off);
}
\`\`\`

| Case | Before | After |
|---|---|---|
| R$ 200,00 with \`WELCOME10\` | R$ 220,00 | R$ 198,00 |
| expired code | accepted | refused with a message |
| unknown code | silent | "This code does not exist" |

What is left for you:

1. Decide whether two coupons may stack.
2. Review the copy of the error message.`;

/** What the person asked, in order, and what the engine did about it. */
export const SESSION: fx.Spec[] = [
	{
		input: { id: "s1", sent: { text: "How does the cart compute its total today?" } },
		events: [
			fx.running,
			...fx.call("a", "Grep", "total("),
			...fx.call("b", "Read", "src/cart/cart.ts"),
			...fx.call("c", "Read", "src/cart/total.ts"),
			fx.say(
				"m",
				"It sums the items in `total.ts` and adds tax in `checkout.ts`. There is no discount anywhere.",
				true,
			),
			fx.done,
		],
		ago: 2400,
	},
	{
		input: { id: "s2", sent: { text: "Add a discount coupon to the cart. Plan it first." } },
		events: [
			fx.running,
			plan(0),
			...fx.call("a", "Read", "src/cart/checkout.ts"),
			plan(1),
			...fx.edit("b", "src/cart/coupon.ts", 42, 0),
			...fx.edit("c", "src/cart/total.ts", 9, 3),
			plan(2),
			...fx.edit("d", "src/cart/CartSummary.svelte", 27, 4),
			plan(3),
			...fx.call("e", "Bash", "bun test src/cart", false),
			fx.say("m0", "An expired code is still accepted. Fixing that."),
			...fx.edit("f", "src/cart/coupon.ts", 6, 1),
			...fx.call("g", "Bash", "bun test src/cart"),
			plan(4),
			fx.say("m1", "The coupon works and an expired code is refused. 14 tests pass.", true),
			fx.done,
		],
		ago: 2100,
		step: 14,
	},
	{
		input: {
			id: "s3",
			sent: {
				text: "Make the summary look like this.",
				images: [
					{ hash: "mock", mime: "image/svg+xml", width: 1280, height: 800, bytes: 1, origin: "person" },
				],
			},
		},
		events: [
			fx.running,
			fx.start("p", "Browser", "localhost:3000/cart"),
			shot("before", "p"),
			{ type: "tool_ended", call_id: "p", tool: "Browser", ok: true },
			...fx.edit("a", "src/cart/CartSummary.svelte", 18, 11),
			fx.start("q", "Browser", "localhost:3000/cart"),
			shot("after", "q"),
			shot("phone", "q", "localhost:3000/cart (phone)"),
			{ type: "tool_ended", call_id: "q", tool: "Browser", ok: true },
			fx.say("m1", "Done. The discount has its own line, above the total.", true),
			fx.done,
		],
		ago: 1500,
		step: 9,
	},
	{
		input: { id: "s4", sent: { text: "Review the whole checkout before we ship." } },
		events: [
			fx.running,
			fx.say("m0", "Two helpers: one maps the checkout, one runs the tests."),
			helper("k1", "explorer", "running", { title: "Map the checkout" }),
			helper("k2", "tester", "running", { title: "Run every test" }),
			helper("k1", "explorer", "done", { title: "Map the checkout", result: "4 files, no other total" }),
			helper("k2", "tester", "done", { title: "Run every test", result: "212 passed" }),
			fx.say("m1", "Nothing else computes a total, and the whole suite passes.", true),
			fx.done,
		],
		ago: 1100,
		step: 30,
	},
	{
		input: { id: "s5", sent: { text: "Push it and open the pull request." } },
		events: [
			fx.running,
			fx.start("a", "Bash", "git push -u origin feat/coupon"),
			...allow("r1", "Bash"),
			{ type: "tool_ended", call_id: "a", tool: "Bash", ok: true, duration_ms: 2400 },
			...fx.call("b", "Bash", "gh pr create --fill"),
			fx.say("m1", "Pushed, and the pull request is open.", true),
			fx.done,
		],
		ago: 700,
	},
	{
		input: { id: "s6", sent: { text: "Run the end to end tests too." } },
		events: [
			fx.running,
			fx.start("a", "Bash", "bun run e2e"),
			// claude reports the call it was stopped in as failed, on its way out.
			{ type: "tool_ended", call_id: "a", tool: "Bash", ok: false, duration_ms: 1000 },
			fx.cancelled,
		],
		ago: 400,
		step: 1,
	},
	{
		input: { id: "s7", sent: { text: "Never mind. Summarize what changed for the review." } },
		events: [fx.running, fx.say("m1", TABLE, true), fx.done],
		ago: 200,
		step: 4,
	},
];
