import * as fx from "#lib/chat/fixtures.ts";
import { picked } from "#lib/chat/gallery/states.ts";
import { scene } from "../scene.ts";
import { backend } from "./common.ts";

/** Everything an agent writes, in one answer: nothing of it is left as raw marks. */
const EVERYTHING = `Ready, with one thing open. Press <kbd>Cmd</kbd>+<kbd>K</kbd>, H<sub>2</sub>O and ~~old~~ **new**.

- [x] merged
- [ ] published

| Case | What |
|---|---|
| \`a\` | one<br>two |

The cost is $O(n \\log n)$, so $$T(n) = 2T(n/2) + \\frac{n}{2}$$

\`\`\`mermaid
graph LR
  A[Plan] --> B[Build] --> C[Ship]
\`\`\`

<details>
<summary>The log</summary>

Two **lines**

- of it
</details>

> [!WARNING]
> Nothing was published.

<completion-audit>
skipped: undo a turn with its files; channels on the phone
failed: none
unverified: real engines in channels; the app on a real phone
status: INCOMPLETE
</completion-audit>`;

export default scene({
	component: () => import("#lib/chat/Chat.svelte"),
	props: () => ({
		...(picked("pictures-done") as unknown as Record<string, unknown>),
		turns: fx.turns({
			input: { id: "t1", sent: { text: "Is it ready?" } },
			events: [fx.say("m1", EVERYTHING, true), fx.done],
		}),
	}),
	backend,
	frame: "frame-chat",
});
