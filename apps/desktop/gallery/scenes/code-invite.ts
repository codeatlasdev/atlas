import { scene } from "../scene.ts";

const NODE = "1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809";
export const created = {
	invite: {
		id: "i-1",
		role: "operator",
		name: "Richardson",
		created_at: Math.floor(Date.now() / 1000),
		expires_at: Math.floor(Date.now() / 1000) + 86_400,
		created_by: "owner",
		state: "pending",
	},
	token: "ABCDEFGHJKMNPQRS",
	code: "ABCD-EFGH-JKMN-PQRS",
	short_code: "K7QF2-M9XTP",
	short_expires_in_s: 600,
	link: `https://atlas.codeatlas.com.br/join#node=${NODE}&invite=ABCDEFGHJKMNPQRS&v=1`,
	app_link: `atlas://crew/join?node=${NODE}&invite=ABCDEFGHJKMNPQRS&v=1`,
	node: NODE,
	can: ["see", "task", "answer"],
	cannot: ["secrets", "members", "merge"],
	owner: { name: "Matheus", named: true },
};

/** The invite as it is once made: the short code, the rest one step behind. */
export default scene({
	component: () => import("#lib/crew/invite/InviteDialog.svelte"),
	props: { open: true, server: "ssh:me@ship" },
	backend: {
		host_call: (a: { cmd?: string }) => (a.cmd === "member_list" ? { roles: [] } : created),
		member_list: { roles: [] },
		invite_create: created,
		invite_renew: created,
	},
	open: () => {
		const press = () => {
			const create = [...document.querySelectorAll("button")].find((b) =>
				/Create|Criar/.test(b.textContent ?? ""),
			);
			if (create) create.click();
			else if (!document.querySelector('[data-testid="invite-done"]')) requestAnimationFrame(press);
		};
		requestAnimationFrame(press);
	},
});
