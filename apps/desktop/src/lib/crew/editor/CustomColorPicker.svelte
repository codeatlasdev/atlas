<!-- The kit's colour picker for a crewmate's custom colour: its own file so it loads when the popover first opens. -->
<script lang="ts">
	import { ColorPicker } from "@codeatlasdev/ui";

	let { label, value, onchange }: { label: string; value: string; onchange: (hex: string) => void } =
		$props();
</script>

<ColorPicker format="hex" {label} {value} {onchange} />
