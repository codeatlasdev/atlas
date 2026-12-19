<!-- Where the git identity is saved: every repository or this one. Its own file so the kit's RadioGroup loads with the form. -->
<script lang="ts">
	import { RadioGroup } from "@codeatlasdev/ui";
	import type { IdentityScope } from "#lib/gitIdentity.ts";
	import { m } from "#lib/i18n/m.ts";

	let { value, onchange }: { value: IdentityScope; onchange: (scope: IdentityScope) => void } = $props();
</script>

<RadioGroup
	aria-labelledby="who-scope-label"
	{value}
	items={[
		{ value: "global", label: m.git_source_control_all_repositories_global() },
		{ value: "local", label: m.git_source_control_this_repository_only() },
	]}
	onchange={(v) => onchange(v as IdentityScope)}
/>
