// The coding agents Atlas works with, from the app's own registry and its official logos (see agent-logos/README.md there).
import registry from "../../../crates/atlas-core/data/agents.json";

const logos = import.meta.glob<string>("../../../apps/desktop/src/lib/agent-logos/*.svg", { query: "?raw", import: "default", eager: true });
const FILE: Record<string, string> = { claude: "claude-code", codex: "codex-black" };

export const AGENTS = (Array.isArray(registry) ? registry : Object.values(registry).flat())
	.filter((a): a is { id: string; label: string } => typeof a === "object" && a !== null && "id" in a && "label" in a)
	.map(({ id, label }) => {
		const logo = Object.entries(logos).find(([path]) => path.endsWith(`/${FILE[id] ?? id}.svg`))?.[1];
		if (!logo) throw new Error(`no logo for the agent "${id}" in apps/desktop/src/lib/agent-logos`);
		return { name: label, logo };
	});
