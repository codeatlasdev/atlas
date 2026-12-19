<!-- What each role can do, from the role table hostd enforces (`member_list.roles`): the same words as the join sheet. -->
<script lang="ts">
	import type { RoleRow } from "#lib/crew/people/people.ts";
	import { canSentence, cannotSentence, roleLabel } from "#lib/crew/people/roleText.ts";
	import { m } from "#lib/i18n/m.ts";

	let { roles }: { roles: RoleRow[] } = $props();
</script>

<div class="wrap" data-setting="crew-people-roles">
	<table>
		<caption class="sr">{m.crew_people_roles_title()}</caption>
		<thead>
			<tr>
				<th scope="col">{m.crew_people_roles_role()}</th>
				<th scope="col">{m.crew_people_roles_can()}</th>
				<th scope="col">{m.crew_people_roles_cannot()}</th>
			</tr>
		</thead>
		<tbody>
			{#each roles as r (r.role)}
				<tr>
					<th scope="row">{roleLabel(r.role)}</th>
					<td>{canSentence(r)}</td>
					<td>{r.cannot.length > 0 ? cannotSentence(r) : m.crew_people_roles_nothing()}</td>
				</tr>
			{/each}
		</tbody>
	</table>
</div>

<style>
	.wrap {
		padding: 4px 16px 12px;
		overflow-x: auto;
	}
	table {
		width: 100%;
		border-collapse: collapse;
		font-size: 12px;
		line-height: 1.45;
		color: var(--ca-text-secondary);
	}
	th,
	td {
		text-align: left;
		vertical-align: top;
		padding: 9px 10px 9px 0;
		border-bottom: 0.5px solid var(--ca-outline-subtle);
	}
	thead th {
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	tbody th {
		white-space: nowrap;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	tbody tr:last-child th,
	tbody tr:last-child td {
		border-bottom: 0;
	}
	.sr {
		position: absolute;
		width: 1px;
		height: 1px;
		overflow: hidden;
		clip-path: inset(50%);
		white-space: nowrap;
	}
</style>
