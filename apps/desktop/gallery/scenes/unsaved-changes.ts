import { scene } from "../scene.ts";

/** Closing with edits that could not be saved: keep, discard or stay. */
export default scene({
	component: () => import("#lib/components/UnsavedDialog.svelte"),
	props: { names: ["atlas.yaml"], onanswer: () => {} },
	backend: {},
});
