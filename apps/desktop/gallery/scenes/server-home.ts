/** A busy server: one waits for the person, two work, one is idle. */
import { mate } from "../crew.ts";
import { question, running, serverHome } from "../serverHome.ts";

export default serverHome([running(0), running(1), mate(2, { state: "needs_you" }), mate(3)], {
	waiting: [question],
});
