/**
 * The sample project of the website's pictures and film, in both languages: a shop, three conversations, a crew on a
 * server. What is on screen is what the app draws from these answers; nothing is painted by hand.
 */
import { emit } from "@tauri-apps/api/event";
import { crewBackend, HOST, mate, NOW, task } from "../crew.ts";
import { backend, loadProjects, projects, registerCommands } from "../scenes/common.ts";

export type Raw = Record<string, unknown>;
const pt = document.documentElement.lang.startsWith("pt") || /state=pt-BR/.test(location.search);
/** The words of the story follow the language of the window. */
export const t = (en: string, br: string) => (pt ? br : en);

const [base] = projects;
const copy = (id: string, name: string, branch: string) => ({
	...base!,
	id,
	name,
	branch,
	parent: "shop",
	root: `/projects/${id}`,
});
export const SHOP = {
	...base!,
	name: t("orbit-shop", "loja-orbita"),
	branch: "main",
	identity: { hue: 240 },
};
const copies = [
	copy("coupon", "coupon", "feat/coupon"),
	copy("checkout", "checkout", "fix/checkout-504"),
	copy("notes", "notes", "docs/release-2.4"),
];
const other = (id: string, name: string) => ({ ...base!, id, name, root: `/projects/${id}` });
const all = [SHOP, ...copies, other("app", t("orbit-app", "app-orbita")), other("site", "site")];

export const TITLES = {
	coupon: t("Discount coupon in the cart", "Cupom de desconto no carrinho"),
	checkout: t("Checkout answers 504", "Checkout responde 504"),
	notes: t("Release notes for 2.4", "Notas da versão 2.4"),
};
const capabilities = {
	approvals: true,
	aside: true,
	effort: true,
	helpers: "relay",
	images: true,
	models: true,
	modes: true,
	questions: true,
	steer: true,
	terminal: true,
};
const model = (id: string, label: string) => ({ id, label, efforts: ["low", "medium", "high"] });
const engines = {
	claude: {
		status: "ok",
		version: "2.4.1",
		models: [model("opus", "Claude Opus 5.6"), model("sonnet", "Claude Sonnet 5.6")],
		modes: ["manual", "acceptEdits", "plan", "bypassPermissions"],
	},
	codex: { status: "ok", version: "1.9.0", models: [model("gpt-6", "GPT-6")] },
	omp: { status: "ok", version: "15.2.0", models: [model("auto", "Auto")] },
	opencode: { status: "ok", version: "1.8.0", models: [model("auto", "Auto")] },
};
const engineOf = { coupon: "claude", checkout: "codex", notes: "omp" } as const;
type Chat = keyof typeof engineOf;
const modelOf = { claude: "opus", codex: "gpt-6", omp: "auto" } as const;

const GEN = 7;
/** A conversation's own record: what was said so far, answered to `chat_since`. */
const record: Record<Chat, Raw[]> = { coupon: [], checkout: [], notes: [] };
const asks: Record<Chat, Raw[]> = { coupon: [], checkout: [], notes: [] };

/** One line of a conversation as hostd writes it. `more`: the prompt, a card or the detail of a call. */
let back = 0;
function line(chat: Chat, turn: string, event: Raw, more: Raw = {}): Raw {
	const raw = {
		ev: "chat_run",
		conversation: chat,
		gen: GEN,
		seq: record[chat].length + 1,
		ts: Math.floor(Date.now() / 1000) - back,
		turn,
		event,
		...more,
	};
	record[chat].push(raw);
	return raw;
}
/** Say a line now: the open window hears it as it would from hostd. */
export const push = (chat: Chat, turn: string, event: Raw, more: Raw = {}) =>
	emit("host://event", line(chat, turn, event, more));
/** More of a message that is being written. */
export const write = (chat: Chat, turn: string, id: string, text: string, offset: number) =>
	emit("host://event", {
		ev: "chat_text",
		conversation: chat,
		message_id: id,
		turn,
		offset,
		text,
		after_seq: record[chat].length,
	});

export const prompt = (id: string, text: string) => ({ prompt: { client_id: id, steer: false, text } });
export const running = { type: "phase", phase: "running" };
export const done = { type: "phase", phase: "done" };
export const say = (id: string, text: string, last = false) => ({ type: "message", id, text, last });
export const started = (id: string, tool: string, summary: string) => ({
	type: "tool_started",
	call_id: id,
	tool,
	summary,
});
export const ended = (id: string, tool: string, more: Raw = {}) => ({
	type: "tool_ended",
	call_id: id,
	tool,
	ok: true,
	duration_ms: 1400,
	...more,
});
export const edited = (id: string, path: string, added: number, removed: number) =>
	ended(id, "Edit", { files: [{ path, op: added && !removed ? "created" : "edited", added, removed }] });
export const plan = (at: number) => ({
	type: "plan",
	items: [
		t("Read how the cart computes its total", "Ler como o carrinho calcula o total"),
		t("Create the coupon, applied before tax", "Criar o cupom, aplicado antes do imposto"),
		t("Show the discount in the summary", "Mostrar o desconto no resumo"),
		t("Test expired and unknown codes", "Testar códigos vencidos e inexistentes"),
	].map((text, i) => ({ text, status: i < at ? "done" : i === at ? "active" : "pending" })),
});
export const ASKED = t("Add a discount coupon to the cart", "Adicione um cupom de desconto ao carrinho");
export const ANSWER = t(
	"The coupon works and an expired code is refused. The discount is applied **before tax**, so the receipt and the invoice agree.\n\n- `src/cart/coupon.ts` has the rule\n- 14 tests pass",
	"O cupom funciona e um código vencido é recusado. O desconto entra **antes do imposto**, então o recibo e a nota batem.\n\n- a regra está em `src/cart/coupon.ts`\n- 14 testes passam",
);
export const STEPS: [id: string, tool: string, summary: string, end?: Raw][] = [
	["a", "Read", "src/cart/cart.ts"],
	["b", "Read", "src/cart/total.ts"],
	["c", "Edit", "src/cart/coupon.ts", edited("c", "src/cart/coupon.ts", 42, 0)],
	["d", "Edit", "src/cart/CartSummary.svelte", edited("d", "src/cart/CartSummary.svelte", 27, 4)],
	["e", "Bash", "bun test src/cart"],
];

/** The whole first turn, said before the window opens. */
export function told() {
	back = 95;
	line("coupon", "m1", running, prompt("m1", ASKED));
	line("coupon", "m1", plan(0));
	for (const [id, tool, summary, end] of STEPS) {
		line("coupon", "m1", started(id, tool, summary));
		line("coupon", "m1", end ?? ended(id, tool));
	}
	line("coupon", "m1", plan(4));
	line("coupon", "m1", say("w1", ANSWER, true));
	back = 20;
	line("coupon", "m1", done);
	back = 0;
}
/** The agent that waits for a yes, in the conversation about the checkout. */
export const PUSH = {
	id: "r1",
	kind: "approval",
	tool: "Bash",
	input: { command: "git push -u origin fix/checkout-504" },
	always: true,
	takes_reason: true,
	rules: ["Bash(git push -u origin fix/checkout-504)"],
};
export function waits() {
	const turn = "k1";
	back = 140;
	line(
		"checkout",
		turn,
		running,
		prompt(
			turn,
			t("Checkout answers 504 when Stripe is slow", "Checkout responde 504 quando o Stripe demora"),
		),
	);
	line("checkout", turn, started("a", "Grep", "stripe timeout"));
	line("checkout", turn, ended("a", "Grep"));
	line("checkout", turn, started("b", "Edit", "src/billing/charge.ts"));
	line("checkout", turn, edited("b", "src/billing/charge.ts", 11, 3));
	line("checkout", turn, started("c", "Bash", "bun test src/billing"));
	line("checkout", turn, ended("c", "Bash"));
	line(
		"checkout",
		turn,
		say(
			"w",
			t(
				"The worker gave up after 5 s and never tried again. Now it retries twice with a pause, and the tests pass. Shall I push the branch?",
				"O worker desistia depois de 5 s e nunca tentava de novo. Agora ele tenta mais duas vezes, com uma pausa, e os testes passam. Posso enviar a branch?",
			),
		),
	);
	line(
		"checkout",
		turn,
		{ type: "approval_held", req: "r1", tool: "Bash", expires_at: NOW + 1700 },
		{ ask: PUSH },
	);
	asks.checkout.push(PUSH);
	back = 0;
}
export const allowed = () => {
	asks.checkout.length = 0;
	return push("checkout", "k1", {
		type: "approval_resolved",
		req: "r1",
		decision: "allow",
		source: "person",
	});
};

const shopUrl = "https://github.com/orbit/shop.git";
const project = { kind: "git", url: shopUrl };
/** The website's three, always dressed the same: in the app's window, on the page and in the film. */
export const CAST = {
	lia: { color: "#f43f5e", eyes: "round", hat: "straw", tool: "quill", outfit: "scarf", face: "none" },
	rui: { color: "#f97316", eyes: "sleepy", hat: "beanie", tool: "wrench", outfit: "apron", face: "none" },
	nina: {
		color: "#14b8a6",
		eyes: "round",
		hat: "headphones",
		tool: "magnifier",
		outfit: "vest",
		face: "round-glasses",
	},
};
const person = (i: number, name: string, role: string, more: object) =>
	mate(i, { name, role, project, look: CAST[name.toLowerCase() as keyof typeof CAST], ...more });
const mates = [
	person(0, "Lia", t("Reviews every pull request", "Revisa todo pull request"), {
		state: "working",
		running_task: { id: "t-run" },
		engine: { kind: "claude" },
		agent: "claude",
	}),
	person(1, "Rui", t("Keeps the tests green", "Mantém os testes passando"), { queued: 2 }),
	person(2, "Nina", t("Answers support reports", "Responde aos chamados de suporte"), {}),
];
const tasks = [
	task({
		id: "t-run",
		prompt: t("Review the coupon pull request", "Revise o pull request do cupom"),
		state: "running",
		ts: NOW - 260,
		started_at: NOW - 250,
	}),
	task({
		id: "t-done",
		prompt: t(
			"Every night: update the dependencies and open a pull request if the tests pass.",
			"Toda noite: atualize as dependências e abra um pull request se os testes passarem.",
		),
		state: "done",
		ts: NOW - 24_000,
		started_at: NOW - 23_900,
		finished_at: NOW - 22_800,
		result: t(
			"Six packages updated, 212 tests pass. One was left out: **vite 9** breaks the preview, and I wrote down why in the pull request.",
			"Seis pacotes atualizados, 212 testes passam. Um ficou de fora: o **vite 9** quebra a prévia, e escrevi o motivo no pull request.",
		),
	}),
];

const crew = crewBackend(mates, tasks, {
	crew_engine_status: { engines: [] },
	info: {
		version: "1.5.0",
		hostname: "harbor",
		caps: ["crewmate_status", "crew_run_events", "crew_side_answer"],
	},
	crew_attention: { entries: [] },
	crew_run_since: {
		more: false,
		events: [
			running,
			{
				type: "message",
				id: "m0",
				text: t(
					"I'm reading the change and running its tests.",
					"Estou lendo a mudança e rodando os testes dela.",
				),
				last: false,
			},
			{ ...started("a", "Read", "src/cart/coupon.ts"), verb: "read" },
			ended("a", "Read"),
			{ ...started("b", "Bash", "bun test src/cart"), verb: "run" },
		].map((event, i) => ({
			crewmate_id: "c1",
			task_id: "t-run",
			seq: i + 1,
			ts: NOW - 240 + i * 50,
			ev: "crew_run",
			event,
		})),
	},
	chat_sessions: { sessions: [], more: false },
});
const open = (chat: Chat) => ({
	agent: engineOf[chat],
	asides: [],
	asks: asks[chat],
	capabilities,
	children: [],
	conversation: chat,
	cwd: `/projects/${chat}`,
	draft: null,
	options: {
		effort: "high",
		efforts: ["low", "medium", "high"],
		mode: "manual",
		model: modelOf[engineOf[chat]],
		models: engines[engineOf[chat]].models,
		modes: ["manual", "acceptEdits", "plan", "bypassPermissions"],
	},
	profile: null,
	queue: { items: [], paused: false, steering: [] },
	queued: 0,
	released: false,
	running: null,
	session_id: chat,
	title: TITLES[chat],
	updated_ms: Date.now(),
});

const status = (chat: Chat, state: string, ago: number, last: string) => ({
	agent: engineOf[chat],
	session_id: chat,
	session_file: null,
	model: null,
	prompt: null,
	title: TITLES[chat],
	last_message: last,
	state,
	state_started_at: Date.now() - ago * 1000,
	updated_at: Date.now(),
	worktree_id: chat,
	tab_id: `t-${chat}`,
});
const states = {
	coupon: status("coupon", "working", 95, t("Testing expired codes", "Testando códigos vencidos")),
	checkout: status(
		"checkout",
		"blocked",
		340,
		t("Allow: git push -u origin fix/checkout-504", "Permitir: git push -u origin fix/checkout-504"),
	),
	notes: status("notes", "done", 2400, t("The notes are ready to read.", "As notas estão prontas para ler.")),
};

const host = (call: { cmd: string; args?: Raw & { host?: string; conversation?: Chat; agent?: string } }) => {
	const { cmd, args = {} } = call;
	if (!args.host) {
		if (cmd === "chat_open") return open(args.conversation ?? "coupon");
		if (cmd === "chat_since") return { gen: GEN, events: record[args.conversation!] };
		if (cmd === "chat_models") return { engines };
		if (cmd === "chat_commands") return { commands: [], servers: [] };
		if (cmd === "chat_draft") return null;
		if (cmd === "channel_list") return { channels: [] };
		if (cmd === "project_folder_list") return { folders: [] };
		if (cmd === "crew_attention") return { entries: [] };
		if (cmd === "info") return { version: "1.5.0", hostname: "studio.local", caps: [] };
		if (cmd === "mail_crew_sees") return { project: null };
		if (cmd === "git_status") return { branch: null, entries: [], operation: null };
	}
	return crew.host_call(call as never);
};

export const windowBackend = {
	...backend,
	...crew,
	crew_servers_list: [{ host: "atlas-crew@box", name: "harbor", admin: { target: "ubuntu@box" } }],
	projects_list: all,
	project_git_info: { url: shopUrl },
	git_files: ["src/cart/cart.ts", "src/cart/coupon.ts", "src/cart/CartSummary.svelte"],
	git_status: { ab: null, branch: "feat/coupon", entries: [], upstream: null },
	worktree_risk: { kept: null },
	computers_list: [],
	theme_cache_write: null,
	agent_mail: [],
	agent_names: [],
	agent_quiet: false,
	agent_status_all: Object.fromEntries(Object.values(states).map((s) => [s.tab_id, s])),
	host_call: host,
};

/** What the app has loaded before the window is seen, with `chat` in front. */
export async function boot(front: Chat | "project" | "waiting" | "crew" = "coupon") {
	const { docks } = await import("#lib/stores/docks.svelte.ts");
	// A narrow window (a phone's picture) has no room for the sidebar.
	if (innerWidth < 700) docks.sidebar = false;
	docks.stripServers = [{ key: HOST, name: "harbor" }];
	await loadProjects();
	const [{ store }, { ws }, { agents }, { crew: people }, { updates }] = await Promise.all([
		import("#lib/stores/projects.svelte.ts"),
		import("#lib/stores/workspace.svelte.ts"),
		import("#lib/stores/agents.svelte.ts"),
		import("#lib/stores/crew.svelte.ts"),
		import("#lib/stores/updates.svelte.ts"),
	]);
	await registerCommands();
	updates.info = backend.system_info as typeof updates.info;
	for (const chat of Object.keys(engineOf) as Chat[]) {
		ws.openTab(chat, {
			id: `t-${chat}`,
			kind: "chat",
			label: TITLES[chat],
			agent: engineOf[chat],
			conversation: chat,
		});
		agents.status[`t-${chat}`] = states[chat] as never;
	}
	// The app's own default theme, as on a computer set to dark: without it the kit's colours show, which Atlas never has.
	const { themes } = await import("#lib/stores/theme.svelte.ts");
	await themes.setTheme({ mode: "dark" });
	store.loaded = ws.loaded = true;
	await people.init();
	const at = front in engineOf ? (front as Chat) : "shop";
	store.selected = at;
	ws.select(at);
	if (at !== "shop") {
		ws.activate(`t-${at}`);
		ws.view = "worktree";
	} else if (front === "crew") {
		await people.select(HOST, "c1");
		ws.view = "crew";
	} else ws.view = front as "project";
}
/** What the sidebar says an agent does now. */
export const setState = async (chat: Chat, state: string) => {
	const { agents } = await import("#lib/stores/agents.svelte.ts");
	agents.status[`t-${chat}`] = { ...states[chat], state, state_started_at: Date.now() } as never;
};
