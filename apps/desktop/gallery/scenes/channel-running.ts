import ChannelView from "#lib/channels/ChannelView.svelte";
import { running, withChannel } from "../channel.ts";
import { scene } from "../scene.ts";

export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: ChannelView },
	...withChannel(running),
});
