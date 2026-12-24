// Daily deletion of what is past its retention, also when nothing is being sent (the endpoints purge on write).
import { type Env, purge } from "../functions/_lib/intake";

export default {
	async scheduled(_event: ScheduledController, env: Env): Promise<void> {
		await purge(env.DB, Math.floor(Date.now() / 1000));
	},
} satisfies ExportedHandler<Env>;
