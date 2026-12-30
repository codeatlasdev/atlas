import CrewmateView from "../../src/routes/(app)/CrewmateView.svelte";
import { bootCrew, crewBackend, mate, NOW, task } from "../crew.ts";
import { scene } from "../scene.ts";

const side = (over: Record<string, unknown>) => ({
	ask: "auto",
	state: "answered",
	route: "after",
	why: "working",
	doing: "Fix the coupon that is applied twice at checkout",
	doing_since: NOW - 720,
	step: 4,
	of: 5,
	...over,
});

/** A busy crewmate: one message it only answered, one it will do next, one whose answer is being written. */
export default scene({
	component: () => import("../InApp.svelte"),
	props: { part: CrewmateView },
	backend: {
		...crewBackend(
			[mate(0, { state: "working", running_task: { id: "t1" }, queued: 2 })],
			[
				task({
					id: "t4",
					ts: NOW - 5,
					state: "queued",
					prompt: "And how far are you with the tests?",
					side: side({ state: "answering" }),
				}),
				task({
					id: "t3",
					ts: NOW - 40,
					state: "queued",
					prompt: "Also write the release note for 2.4.",
					side: side({ answer: "Yes. I write it as soon as the coupon fix is in." }),
				}),
				task({
					id: "t2",
					ts: NOW - 90,
					state: "done",
					prompt: "Did you keep the old rule for expired coupons?",
					reply: "Yes. An expired coupon still says it expired. I only changed how the discount is rounded.",
					started_at: NOW - 88,
					finished_at: NOW - 88,
					side: side({
						route: "now",
						answer:
							"Yes. An expired coupon still says it expired. I only changed how the discount is rounded.",
					}),
				}),
				task({
					id: "t1",
					ts: NOW - 720,
					state: "running",
					started_at: NOW - 720,
					prompt: "Fix the coupon that is applied twice at checkout.",
				}),
			],
			// "Also do it next" sends the words again as a task.
			{ crewmate_task: { task: task({ id: "t5", state: "queued" }) } },
		),
	},
	setup: async () => {
		// The chat's code is loaded on demand: without it the pictures and rules would see the skeleton.
		await import("#lib/crew/chat/CrewChat.svelte");
		await bootCrew("c1");
	},
});
