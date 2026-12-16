/**
 * One crew server's organization memory in Settings (#699): the records, the write policy and the owner's decisions.
 * One instance per card. hostd is the only writer: every change is a command and the list is read again after it (and
 * when a `knowledge_changed` push says an agent added or retracted something).
 */
import { toast } from "@codeatlasdev/ui";
import { errText } from "#lib/api.ts";
import { hostCall } from "#lib/host.ts";
import {
	hasKnowledge,
	parseKnowledge,
	type KnowledgeList,
	type KnowledgePolicy,
} from "#lib/crew/knowledge.ts";

export type Decision = "approve" | "retract" | "restore" | "delete";

export class CrewKnowledge {
	/** Whether the server has organization memory (`info.caps`); unknown until the first read answered. */
	supported = $state<boolean | undefined>(undefined);
	data = $state<KnowledgeList | null>(null);
	loading = $state(false);
	/** A command is on its way: the buttons wait. */
	busy = $state(false);
	/** Why the last read failed, in the app's language. */
	error = $state("");
	#latest = 0;

	constructor(readonly hostKey: string) {}

	private args(extra: Record<string, unknown> = {}) {
		return { host: this.hostKey, ...extra };
	}

	/** Read the records; of overlapping reads only the newest answers. */
	async load(): Promise<void> {
		const mine = ++this.#latest;
		this.loading = this.data === null;
		try {
			if (this.supported === undefined) {
				const info = await hostCall<{ caps?: unknown }>("info", this.args());
				if (mine !== this.#latest) return;
				this.supported = hasKnowledge(info.caps);
			}
			if (!this.supported) return;
			const list = parseKnowledge(await hostCall<unknown>("knowledge_list", this.args({ limit: 500 })));
			if (mine !== this.#latest) return;
			if (list) {
				this.data = list;
				this.error = "";
			}
		} catch (e) {
			if (mine === this.#latest) this.error = errText(e);
		} finally {
			if (mine === this.#latest) this.loading = false;
		}
	}

	/** Run one command and read again; a refusal is shown and the list stays as it was. Resolves whether it worked. */
	private async run(cmd: string, extra: Record<string, unknown>): Promise<boolean> {
		this.busy = true;
		try {
			await hostCall(cmd, this.args(extra));
			await this.load();
			return true;
		} catch (e) {
			toast.error(errText(e));
			return false;
		} finally {
			this.busy = false;
		}
	}

	decide(id: string, action: Decision): Promise<boolean> {
		return this.run("knowledge_decide", { id, action });
	}

	add(scope: string, text: string): Promise<boolean> {
		return this.run("knowledge_add", { scope, text });
	}

	rewrite(id: string, text: string): Promise<boolean> {
		return this.run("knowledge_update", { id, text });
	}

	setPolicy(patch: { write?: Partial<KnowledgePolicy["write"]>; ttl_days?: number }): Promise<boolean> {
		return this.run("knowledge_policy_set", patch);
	}
}
