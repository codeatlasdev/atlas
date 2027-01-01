<script lang="ts">
	/**
	 * One channel: who is in it and what each does now, the thread, and one box. The words are drawn by the chat's own
	 * parts; who gets the next message is said under the box before it is sent.
	 */
	import { Ellipsis, Hash, Square } from "@lucide/svelte";
	import { Button, DropdownMenuItem, Spinner } from "@codeatlasdev/ui";
	import RowMore from "#lib/components/RowMore.svelte";
	import Composer from "#lib/chat/Composer.svelte";
	import MessageText from "#lib/chat/MessageText.svelte";
	import SentMessage from "#lib/chat/SentMessage.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { list as listOf } from "#lib/i18n/fmt.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { channels, type Line } from "./channels.svelte.ts";
	import Face from "./Face.svelte";
	import { recipients, type Member } from "./route.ts";

	const c = $derived(channels.open);
	const root = $derived(store.current?.root ?? "");
	const busy = $derived(c?.members.filter((x) => x.state !== "idle" && x.state !== "ended") ?? []);
	let draft = $state("");
	const goes = $derived(c ? recipients(draft, c.members, c.last) : []);
	const away = $derived(
		goes.filter((x) => x.state === "ended" || x.state === "off" || x.state === "terminal"),
	);
	let opened = $state<Record<number, boolean>>({});
	let box: Composer | undefined = $state();

	const member = (item: string): Member | undefined => c?.members.find((x) => x.item === item);
	const names = (list: readonly string[]) => listOf(list);

	function stateWord(state: Member["state"]): string {
		switch (state) {
			case "working":
				return m.channels_state_working();
			case "queued":
				return m.channels_state_queued();
			case "needs_you":
				return m.channels_state_needs_you();
			case "terminal":
				return m.channels_state_terminal();
			case "off":
				return m.channels_state_off();
			case "ended":
				return m.channels_state_ended();
			default:
				return "";
		}
	}

	function why(code: string | undefined): string {
		switch (code) {
			case "more_power":
				return m.channels_why_more_power();
			case "quiet":
				return m.channels_why_quiet();
			case "ended":
				return m.channels_why_ended();
			case "away":
				return m.channels_why_away();
			default:
				return m.channels_why_other();
		}
	}

	function note(line: Line): string {
		const name = line.name ?? "";
		switch (line.note) {
			case "not_delivered":
				return m.channels_note_not_delivered({ name, why: why(line.why) });
			case "failed":
				return m.channels_note_failed({ name });
			case "stopped":
				return m.channels_note_stopped({ name });
			case "silent":
				return m.channels_note_silent({ name });
			default:
				return m.channels_note_wake_limit();
		}
	}

	let thread: HTMLElement | undefined = $state();
	// The newest line is read: it stays in sight unless the person scrolled up.
	let follow = true;
	$effect(() => {
		void [c?.lines?.length, busy.length];
		if (follow) thread?.scrollTo({ top: thread.scrollHeight });
	});
</script>

<section class="channel" aria-label={c ? m.channels_label({ name: c.name }) : m.channels_title()}>
	{#if channels.failed}
		<div class="center" role="alert">
			<p>{channels.failed}</p>
			<Button variant="outlined" size="sm" onclick={() => void channels.refresh()}>
				{m.common_action_retry()}
			</Button>
		</div>
	{:else if !c}
		<div class="center" aria-busy="true"><Spinner size={16} /></div>
	{:else}
		<header>
			<Hash size={16} aria-hidden="true" />
			<h1>{c.name}</h1>
			<ul aria-label={m.channels_members()}>
				{#each c.members as x (x.item)}
					<li class:off={x.state === "ended" || x.state === "off"}>
						<Face item={x.item} agent={x.agent} size={18} />
						<span class="member">{x.name}</span>
						<!-- What one does or waits to do is said under the thread, with its Stop. -->
						{#if x.state === "ended" || x.state === "off" || x.state === "terminal"}
							<small>{stateWord(x.state)}</small>
						{/if}
					</li>
				{/each}
			</ul>
			<RowMore label={m.channels_menu({ name: c.name })} class="channel-more">
				{#snippet icon()}<Ellipsis size={15} />{/snippet}
				<DropdownMenuItem onclick={() => channels.edit(root, c)}>{m.channels_edit()}</DropdownMenuItem>
				<DropdownMenuItem onclick={() => void channels.rename(root, c)}>
					{m.common_action_rename()}
				</DropdownMenuItem>
				<DropdownMenuItem variant="destructive" onclick={() => void channels.remove(root, c)}>
					{m.channels_delete()}
				</DropdownMenuItem>
			</RowMore>
		</header>

		<div
			class="thread"
			bind:this={thread}
			onscroll={() => {
				if (thread) follow = thread.scrollHeight - thread.scrollTop - thread.clientHeight < 40;
			}}
			role="log"
			aria-label={m.channels_thread()}
		>
			<div class="column">
				{#if !c.lines?.length}
					<div class="empty">
						<p class="lead">{m.channels_empty_title()}</p>
						<p>{m.channels_empty_text()}</p>
						<ul class="team">
							{#each c.members as x (x.item)}
								<li>
									<button
										aria-label={m.channels_ask_one({ name: x.name })}
										onclick={() => void box?.write(`@${x.handle} ${draft}`)}
									>
										<Face item={x.item} agent={x.agent} size={40} />
										<span class="member">{x.name}</span>
										<small>@{x.handle}</small>
									</button>
								</li>
							{/each}
						</ul>
					</div>
				{/if}
				{#each c.lines ?? [] as line (line.seq)}
					{#if line.who === "person"}
						<SentMessage
							sent={{
								text: line.text ?? "",
								...(line.to && line.to.length < c.members.length
									? { author: m.channels_to({ names: names(line.to.map((i) => member(i)?.name ?? "")) }) }
									: {}),
							}}
							open={!!opened[line.seq]}
							ontoggle={() => (opened[line.seq] = !opened[line.seq])}
						/>
					{:else if line.who === "atlas"}
						<p class="note">{note(line)}</p>
					{:else}
						<article aria-label={m.channels_said_by({ name: line.name ?? "" })}>
							<div class="by">
								<Face item={line.who} agent={member(line.who)?.agent ?? ""} size={22} />
								<strong>{line.name}</strong>
							</div>
							<div class="words ca-selectable"><MessageText text={line.text ?? ""} /></div>
						</article>
					{/if}
				{/each}
				{#each busy.filter((x) => x.state !== "off" && x.state !== "terminal") as x (x.item)}
					<div class="live" role="status">
						<Face item={x.item} agent={x.agent} size={18} />
						<span>{x.name}: {stateWord(x.state)}</span>
						<button
							class="stop"
							aria-label={m.channels_stop_one({ name: x.name })}
							onclick={() => void channels.stop(c.id, x.item)}
						>
							<Square size={10} aria-hidden="true" />
						</button>
					</div>
				{/each}
			</div>
		</div>

		<footer class="column">
			<Composer
				bind:this={box}
				draftKey={`channel:${c.id}`}
				working={c.waiting > 0}
				placeholder={m.channels_placeholder({ name: c.name })}
				busy={m.channels_busy()}
				pictures={false}
				nolinks={m.channels_words_only()}
				points={c.members.map((x) => ({
					section: "session" as const,
					label: `@${x.handle}`,
					mark: `@${x.handle}`,
					detail: x.name,
					agent: x.agent,
				}))}
				ondraft={(d) => (draft = d.text)}
				onsend={(text) => channels.send(c.id, text)}
				onstop={() => void channels.stop(c.id)}
			/>
			<p class="goes" aria-live="polite">
				{m.channels_goes_to({ names: names(goes.map((x) => x.name)) })}
				{#if away.length}
					<span class="warn">{away.map((x) => `${x.name}: ${stateWord(x.state)}`).join(" · ")}</span>
				{/if}
			</p>
		</footer>
	{/if}
</section>

<style>
	.channel {
		--chat-accent: var(--ca-brand-main);
		display: flex;
		flex: 1;
		flex-direction: column;
		min-width: 0;
		min-height: 0;
	}
	header {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 10px 20px;
		border-bottom: 1px solid var(--ca-outline-subtle);
		color: var(--ca-text-secondary);
	}
	h1 {
		margin: 0;
		font-size: 14px;
		font-weight: 650;
		color: var(--ca-text-primary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		min-width: 0;
		max-width: 40%;
	}
	header ul {
		min-width: 0;
		display: flex;
		flex: 1;
		flex-wrap: wrap;
		justify-content: flex-end;
		gap: 4px 14px;
		margin: 0;
		padding: 0;
		list-style: none;
		font-size: 12px;
	}
	li {
		display: flex;
		align-items: center;
		gap: 5px;
		min-width: 0;
	}
	.member {
		min-width: 0;
		max-width: 160px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	small {
		flex: none;
		white-space: nowrap;
	}
	li.off {
		opacity: 0.6;
	}
	small {
		font-size: 11px;
	}
	header :global(.channel-more) {
		display: inline-flex;
		padding: 4px;
		border: 0;
		border-radius: 6px;
		background: none;
		color: var(--ca-text-secondary);
	}
	header :global(.channel-more:hover) {
		background: var(--ca-vibrancy-fill);
	}
	.thread {
		flex: 1;
		min-height: 0;
		overflow-y: auto;
	}
	.column {
		box-sizing: border-box;
		width: 100%;
		max-width: 760px;
		margin: 0 auto;
		padding: 0 20px;
	}
	.thread .column {
		display: flex;
		flex-direction: column;
		gap: 14px;
		padding-block: 8px 20px;
	}
	.by {
		display: flex;
		align-items: center;
		gap: 8px;
		font-size: 13px;
		color: var(--ca-text-primary);
	}
	.words {
		margin-left: 30px;
		font-size: 14px;
		line-height: 1.55;
		overflow-wrap: anywhere;
	}
	.note {
		margin: 0;
		font-size: 12px;
		color: var(--ca-text-secondary);
		text-align: center;
	}
	.live {
		display: flex;
		align-items: center;
		gap: 8px;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.stop {
		display: inline-grid;
		place-items: center;
		width: 22px;
		height: 22px;
		padding: 0;
		border: 0;
		border-radius: 6px;
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.goes {
		margin: 4px 0 10px;
		padding: 0 12px;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	.warn {
		margin-left: 8px;
		color: var(--ca-semantic-warning);
	}
	.empty {
		margin: 14vh auto 0;
		max-width: 560px;
		text-align: center;
		font-size: 13px;
		color: var(--ca-text-secondary);
	}
	.empty p {
		max-width: 380px;
		margin: 0 auto 6px;
		text-wrap: balance;
	}
	.team {
		display: flex;
		flex-wrap: wrap;
		justify-content: center;
		gap: 10px;
		margin: 22px 0 0;
		padding: 0;
		list-style: none;
	}
	.team button {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 4px;
		width: 124px;
		padding: 16px 10px 12px;
		border: 1px solid var(--ca-outline-subtle);
		border-radius: 14px;
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
		font: inherit;
		transition:
			border-color 120ms,
			background 120ms;
	}
	.team button:hover {
		border-color: color-mix(in srgb, var(--chat-accent) 55%, transparent);
		background: color-mix(in srgb, var(--chat-accent) 10%, var(--ca-vibrancy-fill));
	}
	.team .member {
		max-width: 100%;
		margin-top: 6px;
		font-weight: 600;
	}
	.team small {
		max-width: 100%;
		overflow: hidden;
		text-overflow: ellipsis;
		color: var(--ca-text-secondary);
	}
	.lead {
		font-size: 15px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.center {
		display: flex;
		flex: 1;
		flex-direction: column;
		align-items: center;
		justify-content: center;
		gap: 10px;
		font-size: 13px;
		color: var(--ca-text-secondary);
	}
</style>
