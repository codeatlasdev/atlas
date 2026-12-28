<!-- What is true of the folder now, one row each with a drawn fact and one verb. -->
<script lang="ts" module>
	export interface FactFile {
		name: string;
		path: string;
		added?: number;
		removed?: number;
	}
	export interface Fact {
		id: string;
		kind: "service" | "changes" | "ahead" | "pr" | "chat";
		title: string;
		detail?: string;
		/** A line a machine wrote, never translated. */
		mono?: string;
		files?: FactFile[];
		/** Files changed and not listed. */
		more?: number;
		verb: string;
		onpick: () => void;
	}
</script>

<script lang="ts">
	import { ArrowUp, CircleAlert, FileDiff, GitPullRequest, MessageSquare } from "@lucide/svelte";

	let { facts }: { facts: Fact[] } = $props();

	const ICONS = {
		service: CircleAlert,
		changes: FileDiff,
		ahead: ArrowUp,
		pr: GitPullRequest,
		chat: MessageSquare,
	};
	/** The bars of one list share a scale: the file that changed most fills its bar. */
	const most = $derived(
		Math.max(1, ...facts.flatMap((f) => f.files ?? []).map((f) => (f.added ?? 0) + (f.removed ?? 0))),
	);
</script>

<ul>
	{#each facts as fact (fact.id)}
		{@const Icon = ICONS[fact.kind]}
		<li>
			<button type="button" data-kind={fact.kind} onclick={fact.onpick}>
				<span class="icon" aria-hidden="true"><Icon size={16} /></span>
				<span class="what">
					<span class="title">{fact.title}</span>
					{#if fact.detail}<small>{fact.detail}</small>{/if}
					{#if fact.mono}<code title={fact.mono}>{fact.mono}</code>{/if}
					{#each fact.files ?? [] as file (file.path)}
						<span class="file" title={file.path}>
							<span class="file-name">{file.name}</span>
							{#if file.added !== undefined}
								<span class="added">+{file.added}</span>
								<span class="removed">−{file.removed}</span>
								<span class="bar" aria-hidden="true">
									<i class="plus" style:width="{(file.added / most) * 100}%"></i>
									<i class="minus" style:width="{((file.removed ?? 0) / most) * 100}%"></i>
								</span>
							{/if}
						</span>
					{/each}
					{#if fact.more}<small>+{fact.more}</small>{/if}
				</span>
				<span class="verb">{fact.verb}</span>
			</button>
		</li>
	{/each}
</ul>

<style>
	ul {
		display: flex;
		flex-direction: column;
		gap: 8px;
		width: 100%;
		max-width: 560px;
		margin: 0;
		padding: 0;
		list-style: none;
		text-align: left;
	}
	button {
		display: flex;
		flex-wrap: wrap;
		align-items: flex-start;
		gap: 10px;
		width: 100%;
		padding: 11px 14px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 12px;
		background: var(--ca-surface-raised);
		font: inherit;
		font-size: 13px;
		text-align: left;
		color: var(--ca-text-primary);
		cursor: default;
	}
	button:hover {
		background: var(--ca-vibrancy-fill);
	}
	.icon {
		display: grid;
		padding-top: 2.5px;
		color: var(--ca-text-secondary);
	}
	[data-kind="service"] .icon {
		color: var(--ca-semantic-error);
	}
	.what {
		display: flex;
		flex: 1 1 200px;
		flex-direction: column;
		gap: 3px;
		min-width: 0;
		overflow-wrap: anywhere;
	}
	.title {
		display: -webkit-box;
		-webkit-box-orient: vertical;
		-webkit-line-clamp: 2;
		line-clamp: 2;
		overflow: hidden;
		font-weight: 600;
	}
	small {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	code {
		overflow: hidden;
		font-family: var(--mono);
		font-size: 12px;
		white-space: nowrap;
		text-overflow: ellipsis;
		color: var(--ca-text-secondary);
	}
	.file {
		display: flex;
		align-items: center;
		gap: 6px;
		min-width: 0;
		font-size: 12px;
	}
	.file-name {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		font-family: var(--mono);
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.added {
		color: var(--ca-semantic-success);
	}
	.removed {
		color: var(--ca-semantic-error);
	}
	.bar {
		display: flex;
		flex: none;
		width: 64px;
		height: 6px;
		overflow: hidden;
		border-radius: 3px;
		background: var(--ca-surface-sunken);
	}
	.plus {
		background: var(--ca-semantic-success);
	}
	.minus {
		background: var(--ca-semantic-error);
	}
	.verb {
		margin-left: auto;
		padding: 3px 10px;
		border-radius: 999px;
		background: var(--ca-action-hover);
		font-size: 12px;
		font-weight: 600;
		white-space: nowrap;
	}
</style>
