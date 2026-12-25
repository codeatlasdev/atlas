/**
 * The "Join with a code or link" form of Add a crew server: what is pasted, what it needs, and the join itself
 * (`crew.joinServer`). The pasted text is a pairing link (it carries the server), or six digits (which need the
 * server's id typed next to them). The components render it; the rules of the input are in `join.ts`.
 */
import { toast } from "@codeatlasdev/ui";
import { crew } from "#lib/stores/crew.svelte.ts";
import {
	describeJoinError,
	inputKind,
	parseJoinError,
	type InputKind,
	type JoinFailure,
} from "#lib/crew/join/join.ts";
import { isInviteInput } from "#lib/crew/invite/invite.ts";
import { joinSheet } from "#lib/crew/invite/joinSheetState.svelte.ts";
import { m } from "#lib/i18n/m.ts";

export class JoinForm {
	input = $state("");
	/** The server's id, asked only when what was typed is six digits. */
	node = $state("");
	name = $state("");
	busy = $state(false);
	failure = $state<JoinFailure | null>(null);

	/** `ondone`: the server is in the list (`key`), joined now or already there. */
	constructor(private readonly ondone: (key: string) => void) {}

	readonly kind = $derived<InputKind>(inputKind(this.input));
	/** The server id field shows for a bare code. */
	readonly needsNode = $derived(this.kind === "code" || this.kind === "invite_code");

	/** Why Join is off, or "" when it is on. */
	readonly reason = $derived.by(() => {
		if (this.kind === "empty") return m.crew_join_reason_empty();
		if (this.kind === "other") return m.crew_join_reason_unknown();
		if (this.needsNode && this.node.trim() === "") return m.crew_join_reason_server();
		return "";
	});
	readonly canSubmit = $derived(!this.busy && this.reason === "");

	/** Typing again clears the last failure: it was about what was there before. */
	edited = () => {
		this.failure = null;
	};

	submit = async () => {
		if (!this.canSubmit) return;
		// An invite is read and joined on its own sheet (what the role allows, a display name), not by this form.
		if (isInviteInput(this.input) || this.kind === "invite_code") {
			joinSheet.show(this.input, this.ondone, this.needsNode ? this.node : undefined);
			return;
		}
		this.busy = true;
		this.failure = null;
		try {
			const joined = await crew.joinServer(this.input, this.needsNode ? this.node : undefined, this.name);
			if (joined.already) toast.info(m.crew_join_already({ server: joined.name }));
			else toast.success(m.crew_join_joined({ server: joined.name }));
			this.ondone(joined.key);
		} catch (e) {
			this.failure = describeJoinError(parseJoinError(e), this.kind);
		} finally {
			this.busy = false;
		}
	};
}
