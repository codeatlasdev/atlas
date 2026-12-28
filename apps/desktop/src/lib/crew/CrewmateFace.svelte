<script lang="ts" module>
	let uid = 0;
	const PIECES = ["hat", "outfit", "tool", "face"] as const;
	/** The longest a moment's frames run; they end sooner, when the springs settle. */
	const MOMENT_MS = 1600;
	/** The same for the small move that goes with a glance. */
	const GLANCE_MS = 350;
</script>

<script lang="ts">
	import { onMount, untrack } from "svelte";
	import { clock } from "#lib/clock.svelte.ts";
	import CrewmateFaceGear from "#lib/crew/CrewmateFaceGear.svelte";
	import CrewmateHat from "#lib/crew/CrewmateHat.svelte";
	import type { CrewmateState } from "#lib/crew/crewmateFace.ts";
	import { isBill, normalizeLook, resolvePaint, shade } from "#lib/crew/look.ts";
	import { SHELL_PATHS } from "#lib/crew/shell.ts";
	import CrewmateOutfit from "#lib/crew/CrewmateOutfit.svelte";
	import CrewmateTool from "#lib/crew/CrewmateTool.svelte";
	import {
		ackImpulse,
		celebrate,
		celebrateImpulse,
		type EquipPart,
		equipEnter,
		equipImpulse,
		fromChannels,
		pose,
		spring,
		STIFFNESS,
		toChannels,
	} from "#lib/crew/rig.ts";

	let {
		seed,
		state: crewmateState,
		size = 36,
		look,
		track = false,
		react,
		ack,
		cheer,
		lively = false,
	}: {
		seed: string;
		state: CrewmateState;
		size?: number;
		/** Customised look, possibly straight off the wire; invalid fields fall back to the seed's look. */
		look?: unknown;
		/** The face the person is looking at: it blinks and now and then glances while idle too. Faces in lists are still. */
		lively?: boolean;
		/** Eyes follow the pointer (editor preview). */
		track?: boolean;
		/**
		 * Equip signal (editor): bump `n` to make the crewmate hop and the piece named by `part` animate in.
		 * The value present at mount is ignored, so remounts never replay it.
		 */
		react?: { n: number; part: EquipPart };
		/**
		 * "Got it" signal: bump the number when a message is sent to this crewmate and it nods toward the person and
		 * looks down at the composer. The value present at mount is ignored. Without motion (reduced-motion) nothing moves.
		 */
		ack?: number;
		/**
		 * "Well done" signal: bump the number when a task of this crewmate ends well in front of the person and it
		 * hops, throws its hat and a burst of confetti in its own colour. The value present at mount is ignored. With
		 * reduced motion it is a brief ring of its colour instead.
		 */
		cheer?: number;
	} = $props();

	const id = `crewmate${++uid}`;
	const l = $derived(normalizeLook(look, seed));
	// Every piece's drawn colours: the painted ones, else the piece's own (look.ts).
	const paint = $derived(resolvePaint(l));
	const asleep = $derived(crewmateState === "offline");
	const failed = $derived(crewmateState === "failed");
	const reduce = typeof matchMedia !== "undefined" && matchMedia("(prefers-reduced-motion: reduce)").matches;
	const ink = "#14142b";
	const working = $derived(crewmateState === "working");
	/** It is doing something or waiting for the person: alive wherever it is drawn. */
	const busy = $derived(working || crewmateState === "thinking" || crewmateState === "needs_you");
	/** Whether blinks and glances come at all. */
	const alive = $derived(!asleep && (busy || lively));

	// Gaze in [-1, 1]; pupils ease toward it through a CSS transition.
	let gx = $state(0);
	let gy = $state(0);
	let blinking = $state(false);
	let paused = $state(false);
	let svg: SVGSVGElement;
	// The celebration flourish (hat flight, confetti) sampled from rig.celebrate(); `null` = none under way.
	let cel = $state<ReturnType<typeof celebrate> | null>(null);
	// Reduced motion: the celebration is a ring of the crewmate's colour for a moment, with no movement.
	let flash = $state(false);

	// Hands, tool and outfit only read at avatar sizes and up; tiny list icons stay a clean face.
	const detailed = $derived(size >= 40);
	/** Starts a moment, and starts or stops the blinks and glances; set while the face is mounted. */
	let wake: ((ms?: number) => void) | undefined;
	let beat: (() => void) | undefined;
	// Drawn pose, sprung toward rig.pose() while a moment lasts (see rig.ts).
	let p = $state(pose("idle", "none", 0));
	// Freshly put-on pieces animate in from rig.equipEnter(); `null` = settled, nothing to draw specially.
	let enter = $state<Record<"hat" | "outfit" | "tool" | "face", ReturnType<typeof equipEnter> | null>>({
		hat: null,
		outfit: null,
		tool: null,
		face: null,
	});

	onMount(() => {
		const timers = new Set<ReturnType<typeof setTimeout>>();
		const later = (ms: number, fn: () => void) => {
			const t = setTimeout(() => {
				timers.delete(t);
				fn();
			}, ms);
			timers.add(t);
		};
		let lastPointer = 0;
		// Blinks and glances: a timer each, only while the face is alive and can be seen. The eyes move by a CSS
		// transition; only the body's springs ask for frames, and only until they settle.
		let blinkTimer: ReturnType<typeof setTimeout> | undefined;
		let glanceTimer: ReturnType<typeof setTimeout> | undefined;
		let side = 1;
		// At irregular intervals, now and then twice: a fixed loop reads as a machine.
		const blink = () => {
			blinking = true;
			later(130, () => (blinking = false));
			if (Math.random() < 0.2) {
				later(260, () => (blinking = true));
				later(390, () => (blinking = false));
			}
			// Rarer at rest: an idle face costs what its blinks cost.
			blinkTimer = setTimeout(blink, busy ? 1800 + Math.random() * 3800 : 3500 + Math.random() * 5000);
		};
		// Idle glances around, working scans like reading, needs_you stares at you.
		const glance = () => {
			if (!track || performance.now() - lastPointer >= 2500) {
				if (crewmateState === "working") {
					side = -side;
					gx = side * 0.7;
					gy = 0.25;
				} else if (crewmateState === "thinking") {
					// Up and to the left, where people look for an answer, wandering a little.
					gx = -0.55 - Math.random() * 0.25;
					gy = -0.5 - Math.random() * 0.2;
				} else if (crewmateState === "needs_you" || Math.random() < 0.35) {
					gx = 0;
					gy = 0;
				} else {
					gx = Math.random() * 1.6 - 0.8;
					gy = Math.random() * 1.2 - 0.6;
				}
			}
			if (busy) wake?.(GLANCE_MS);
			const wait =
				crewmateState === "working"
					? 700 + Math.random() * 500
					: busy
						? 1200 + Math.random() * 2600
						: 5000 + Math.random() * 6000;
			glanceTimer = setTimeout(glance, wait);
		};
		const rested = () => {
			clearTimeout(blinkTimer);
			clearTimeout(glanceTimer);
			blinkTimer = glanceTimer = undefined;
		};
		beat = () => {
			if (reduce || paused || !alive) return rested();
			blinkTimer ??= setTimeout(blink, 600 + Math.random() * 2000);
			glanceTimer ??= setTimeout(glance, 800 + Math.random() * 1500);
		};

		const onPointer = (e: PointerEvent) => {
			const r = svg.getBoundingClientRect();
			const dx = e.clientX - (r.left + r.width / 2);
			const dy = e.clientY - (r.top + r.height / 2);
			const reach = Math.max(r.width, 240);
			gx = Math.max(-1, Math.min(1, dx / reach));
			gy = Math.max(-1, Math.min(1, dy / reach));
			lastPointer = performance.now();
		};
		// Motion: frames run only for a moment after something happens (R9: nothing repaints when nothing happens). Springs
		// give overshoot on state changes and lag on hands/hat.
		let raf = 0;
		let until = 0;
		let last = performance.now();
		let lastState = crewmateState;
		let lastReact = react?.n;
		let lastAck = ack;
		let lastCheer = cheer;
		let cheerAt = 0;
		const equippedAt: Partial<Record<"hat" | "outfit" | "tool" | "face", number>> = {};
		const t0 = Math.random() * 10;
		/** Where in the state's motion the face stands: each moment moves it on. */
		let at = t0;
		const rest = () => toChannels(pose(crewmateState, l.tool, at));
		let ch = rest();
		let vel = ch.map(() => 0);
		const still = () => {
			cancelAnimationFrame(raf);
			raf = 0;
			ch = rest();
			vel = ch.map(() => 0);
			p = fromChannels(ch);
			cel = null;
			cheerAt = 0;
			for (const part of PIECES) {
				enter[part] = null;
				delete equippedAt[part];
			}
		};
		const frame = (now: number) => {
			raf = 0;
			if (paused) return still();
			const dt = Math.min(0.05, (now - last) / 1000);
			last = now;
			if (crewmateState !== lastState) {
				// Anticipation: a squash kick whenever the state changes.
				vel[2] -= 2.4;
				vel[1] += 1.2;
				lastState = crewmateState;
				aim(crewmateState);
			}
			if (ack !== lastAck) {
				lastAck = ack;
				const kick = ackImpulse();
				for (let i = 0; i < vel.length; i++) vel[i] += kick[i];
				// Eyes to the person (below, where the composer is), back to the usual glances a moment later.
				gx = 0;
				gy = 0.9;
				later(900, () => (gy = 0));
			}
			if (cheer !== lastCheer) {
				lastCheer = cheer;
				const kick = celebrateImpulse();
				for (let i = 0; i < vel.length; i++) vel[i] += kick[i];
				cheerAt = now;
				// Eyes up with the hat, two quick blinks of delight.
				gx = 0;
				gy = -0.8;
				later(0, () => (blinking = true));
				later(110, () => (blinking = false));
				later(220, () => (blinking = true));
				later(330, () => (blinking = false));
				later(900, () => (gy = 0));
			}
			if (cheerAt) {
				const c = celebrate((now - cheerAt) / 1000);
				cel = c.confetti.length ? c : null;
				if (!cel) cheerAt = 0;
			}
			if (react && react.n !== lastReact) {
				lastReact = react.n;
				const kick = equipImpulse(react.part);
				for (let i = 0; i < vel.length; i++) vel[i] += kick[i];
				// A kit swaps everything at once, so every piece animates in.
				for (const part of PIECES) if (react.part === "kit" || react.part === part) equippedAt[part] = now;
			}
			for (const part of PIECES) {
				const at = equippedAt[part];
				if (at === undefined) continue;
				const k = (now - at) / 1000;
				const e = equipEnter(part, k);
				const settled = e.dy === 0 && e.dx === 0 && e.reveal === 1 && e.scale === 1 && e.alpha === 1;
				enter[part] = settled ? null : e;
				if (settled) delete equippedAt[part];
			}
			const target = rest();
			ch = ch.map((x, i) => {
				const [k, c] = STIFFNESS[i];
				const [nx, nv] = spring(x, vel[i], target[i], dt, k, c);
				vel[i] = nv;
				return nx;
			});
			p = fromChannels(ch);
			// Closer than the eye sees: under half a unit of the 608 drawing, or a hundredth of a scale.
			const settled = ch.every((x, i) => {
				const near = Math.abs(target[i]) < 2 ? 0.01 : 0.5;
				return Math.abs(x - target[i]) < near && Math.abs(vel[i]) < near * 5;
			});
			if ((settled || now >= until) && !cheerAt && !PIECES.some((part) => equippedAt[part] !== undefined))
				return still();
			raf = requestAnimationFrame(frame);
		};
		wake = (ms = MOMENT_MS) => {
			if (reduce) return;
			// Unseen (hidden, or blurred past the grace): it takes the new pose without moving.
			if (paused) {
				lastState = crewmateState;
				lastAck = ack;
				lastCheer = cheer;
				lastReact = react?.n;
				aim(crewmateState);
				return still();
			}
			at = t0 + performance.now() / 1000;
			until = Math.max(until, performance.now() + ms);
			if (raf) return;
			last = performance.now();
			raf = requestAnimationFrame(frame);
		};
		const syncPaused = () => {
			paused = document.hidden || clock.resting;
			if (paused) still();
			beat?.();
		};
		paused = document.hidden || clock.resting;
		p = fromChannels(ch);
		aim(crewmateState);
		beat();
		if (track) window.addEventListener("pointermove", onPointer);
		document.addEventListener("visibilitychange", syncPaused);
		const offRest = clock.onRest(syncPaused);
		return () => {
			wake = beat = undefined;
			rested();
			offRest();
			for (const t of timers) clearTimeout(t);
			cancelAnimationFrame(raf);
			window.removeEventListener("pointermove", onPointer);
			document.removeEventListener("visibilitychange", syncPaused);
		};
	});

	// Something happened to it: a new state, a send, a well-done, a piece put on. The values it mounted with are not news.
	const signal = $derived([crewmateState, ack, cheer, react?.n, l.tool].join());
	let seenSignal = untrack(() => signal);
	$effect(() => {
		if (signal === seenSignal) return;
		seenSignal = signal;
		untrack(() => wake?.());
	});
	$effect(() => {
		void alive;
		untrack(() => beat?.());
	});

	// Where the eyes go when the state changes: down for a sheepish face, up and left for a thinking one, else at you.
	function aim(s: CrewmateState) {
		gx = s === "thinking" ? -0.6 : 0;
		gy = s === "failed" ? 0.85 : s === "thinking" ? -0.55 : 0;
	}
	// Reduced motion draws no spring pose, so the pose of a new state is taken at once (the slump, the lean), no overshoot.
	$effect(() => {
		if (!reduce) return;
		p = fromChannels(toChannels(pose(crewmateState, l.tool, 0)));
		aim(crewmateState);
	});
	// Reduced motion: a celebration is a ring of the crewmate's colour for a moment. The value at mount is ignored.
	let seenCheer = untrack(() => cheer);
	$effect(() => {
		const n = cheer;
		if (n === seenCheer) return;
		seenCheer = n;
		if (!reduce) return;
		flash = true;
		const t = setTimeout(() => (flash = false), 450);
		return () => clearTimeout(t);
	});

	const px = $derived(gx * 14);
	const py = $derived(gy * 10);
</script>

<svg
	bind:this={svg}
	viewBox="-90 -170 608 608"
	width={size}
	height={size}
	aria-hidden="true"
	data-animated={reduce ? undefined : ""}
	class:paused
	class:asleep
	xmlns="http://www.w3.org/2000/svg"
>
	<defs>
		<radialGradient id="{id}-g" cx="38%" cy="30%" r="75%">
			<stop offset="0" stop-color={shade(l.color, 0.35)} />
			<stop offset=".55" stop-color={l.color} />
			<stop offset="1" stop-color={shade(l.color, -0.35)} />
		</radialGradient>
	</defs>

	<defs>
		<clipPath id="{id}-clip"><circle cx="214" cy="213" r="206" /></clipPath>
		<!-- Outfit wipe: reveal the clothes top to bottom while they are being put on. -->
		<clipPath id="{id}-wipe">
			<rect x="-90" y="-170" width="608" height={(enter.outfit?.reveal ?? 1) * 640} />
		</clipPath>
	</defs>

	<ellipse
		cx="214"
		cy="432"
		rx={150 * (1 + p.y / 160)}
		ry={16 * (1 + p.y / 160)}
		fill="#000"
		opacity={0.22 * (1 + p.y / 120)}
	/>

	<g
		class="body"
		transform="translate(0 {p.y}) rotate({p.r} 214 300) translate(214 426) scale({p.sx} {p.sy}) translate(-214 -426)"
	>
		<circle cx="214" cy="213" r="206" fill="url(#{id}-g)" />
		{#if size >= 40}
			<g fill={shade(l.color, 0.22)} opacity=".55">
				{#each SHELL_PATHS as d (d)}<path {d} />{/each}
			</g>
		{/if}

		{#if detailed && paint.outfit && paint.outfit_accent}
			<g clip-path={enter.outfit ? `url(#${id}-wipe)` : undefined}>
				<CrewmateOutfit
					outfit={l.outfit}
					color={l.color}
					main={paint.outfit}
					accent={paint.outfit_accent}
					clip="{id}-clip"
					live={working}
				/>
			</g>
		{/if}

		<!-- face -->
		<ellipse cx="146" cy="250" rx="26" ry="15" fill={paint.cheeks} opacity=".35" />
		<ellipse cx="282" cy="250" rx="26" ry="15" fill={paint.cheeks} opacity=".35" />

		<g class="eyes" class:blink={blinking}>
			{#if asleep}
				<path
					d="M140 196 Q170 214 200 196 M228 196 Q258 214 288 196"
					stroke={paint.eyes}
					stroke-width="12"
					stroke-linecap="round"
					fill="none"
				/>
			{:else if l.eyes === "round" || l.eyes === "sleepy"}
				{#each [170, 258] as cx (cx)}
					<circle {cx} cy="195" r="36" fill="#fff" />
					<g class="pupil" style:transform="translate({px}px, {py + (l.eyes === 'sleepy' ? 8 : 0)}px)">
						<circle {cx} cy="198" r="18" fill={paint.eyes} />
						<circle cx={cx + 7} cy="190" r="6" fill="#fff" />
					</g>
				{/each}
				{#if l.eyes === "sleepy" || failed}
					<path d="M128 190 Q170 146 212 190 Z M216 190 Q258 146 300 190 Z" fill={shade(l.color, -0.1)} />
				{/if}
			{:else if l.eyes === "dots"}
				<g class="pupil" style:transform="translate({px}px, {py}px)">
					{#each [174, 254] as cx (cx)}
						<ellipse {cx} cy="196" rx="19" ry="26" fill={paint.eyes} />
						<circle cx={cx + 6} cy="186" r="7" fill="#fff" />
					{/each}
				</g>
			{:else if l.eyes === "happy"}
				<g class="pupil" style:transform="translate({px * 0.6}px, {py * 0.6}px)">
					<path
						d="M144 206 Q172 166 200 206 M228 206 Q256 166 284 206"
						stroke={paint.eyes}
						stroke-width="14"
						stroke-linecap="round"
						fill="none"
					/>
				</g>
			{:else if l.eyes === "visor"}
				<rect x="112" y="160" width="204" height="72" rx="36" fill={paint.eyes} />
				<g class="pupil" style:transform="translate({px * 1.6}px, {py * 0.8}px)">
					<rect x="150" y="178" width="30" height="36" rx="12" fill={shade(l.color, 0.6)} />
					<rect x="248" y="178" width="30" height="36" rx="12" fill={shade(l.color, 0.6)} />
				</g>
			{:else if l.eyes === "cyclops"}
				<circle cx="214" cy="192" r="54" fill="#fff" />
				<g class="pupil" style:transform="translate({px * 1.4}px, {py * 1.2}px)">
					<circle cx="214" cy="196" r="26" fill={paint.eyes} />
					<circle cx="224" cy="184" r="8" fill="#fff" />
				</g>
			{/if}
		</g>

		{#if paint.face && paint.face_accent}
			<g
				transform="translate(214 195) scale({enter.face?.scale ?? 1}) translate(-214 -195)"
				opacity={enter.face?.alpha ?? 1}
			>
				<CrewmateFaceGear
					face={l.face}
					main={paint.face}
					accent={paint.face_accent}
					{px}
					{py}
					open={crewmateState === "needs_you" && !asleep}
					{working}
				/>
			</g>
		{/if}

		{#if isBill(l.face)}
			<!-- The bill is the mouth. -->
		{:else if crewmateState === "needs_you"}
			<ellipse cx="214" cy="272" rx="14" ry="17" fill={ink} />
		{:else if asleep}
			<path d="M198 268 L230 268" stroke={ink} stroke-width="10" stroke-linecap="round" />
		{:else if failed}
			<path d="M194 276 Q214 258 234 276" stroke={ink} stroke-width="10" stroke-linecap="round" fill="none" />
		{:else}
			<path d="M190 262 Q214 286 238 262" stroke={ink} stroke-width="10" stroke-linecap="round" fill="none" />
		{/if}

		<g
			class:hat-live={crewmateState === "working" || crewmateState === "thinking"}
			transform="translate(0 {(enter.hat?.dy ?? 0) + (cel?.hatDy ?? 0)}) rotate({p.hat +
				(cel?.hatSpin ?? 0)} 214 60)"
			opacity={enter.hat?.alpha ?? 1}
		>
			{#if paint.hat && paint.hat_accent}
				<CrewmateHat hat={l.hat} main={paint.hat} accent={paint.hat_accent} />
			{/if}
		</g>
	</g>

	{#if detailed}
		<!-- Floating hands (no arms): they follow the body's lift, with their own lag. -->
		<g transform="translate(0 {p.y})">
			<g transform="translate({p.left.x} {p.left.y}) rotate({p.left.r})">
				<circle r="34" fill={shade(l.color, -0.12)} />
				<circle cx="-9" cy="-10" r="9" fill="#fff" opacity=".28" />
			</g>
			<g transform="translate({p.right.x} {p.right.y}) rotate({p.right.r})">
				<g
					transform="translate({enter.tool?.dx ?? 0} {enter.tool?.dy ?? 0}) scale({enter.tool?.scale ?? 1})"
					opacity={enter.tool?.alpha ?? 1}
				>
					{#if paint.tool && paint.tool_accent}
						<CrewmateTool
							tool={l.tool}
							t={p.tool}
							main={paint.tool}
							accent={paint.tool_accent}
							live={working}
						/>
					{/if}
				</g>
				<circle r="34" fill={shade(l.color, -0.12)} />
				<circle cx="-9" cy="-10" r="9" fill="#fff" opacity=".28" />
				{#if l.tool !== "none"}
					<path
						d="M-26 6 q26 18 52 0"
						stroke={shade(l.color, -0.35)}
						stroke-width="6"
						stroke-linecap="round"
						fill="none"
					/>
				{/if}
			</g>
		</g>
	{/if}

	{#if cel}
		<!-- Confetti in the crewmate's own colour, light and dark. -->
		<g class="confetti">
			{#each cel.confetti as c, i (i)}
				<rect
					x="-9"
					y="-5"
					width="18"
					height="10"
					rx="2"
					fill={shade(l.color, c.tone ? -0.2 : 0.45)}
					opacity={c.alpha}
					transform="translate({c.x} {c.y}) rotate({c.r})"
				/>
			{/each}
		</g>
	{/if}

	{#if flash}
		<circle
			class="flash"
			cx="214"
			cy="213"
			r="206"
			fill="none"
			stroke={shade(l.color, 0.5)}
			stroke-width="22"
			opacity=".85"
		/>
	{/if}

	{#if asleep}
		<g fill="currentColor" font-family="ui-rounded, system-ui" font-weight="700">
			<!-- i18n-ignore: a drawn z of sleep, not text -->
			<text class="z z1" x="390" y="40" font-size="70">z</text>
			<!-- i18n-ignore: a drawn z of sleep, not text -->
			<text class="z z2" x="440" y="-20" font-size="54">z</text>
			<!-- i18n-ignore: a drawn z of sleep, not text -->
			<text class="z z3" x="480" y="-70" font-size="40">z</text>
		</g>
	{/if}
</svg>

<style>
	svg {
		display: block;
		flex: none;
		overflow: visible;
	}
	.asleep .body {
		filter: grayscale(0.85);
		opacity: 0.6;
	}

	.eyes {
		transform-origin: 214px 196px;
		transition: transform 70ms ease-in;
	}
	.eyes.blink {
		transform: scaleY(0.08);
	}
	.pupil {
		transition: transform 160ms cubic-bezier(0.2, 0.8, 0.2, 1);
	}

	/* A sleeping crewmate is a settled state: its z's rest, fading as they rise, and do not loop. */
	.z {
		opacity: 0.7;
	}
	.z2 {
		opacity: 0.45;
	}
	.z3 {
		opacity: 0.25;
	}

	.paused,
	.paused * {
		animation-play-state: paused !important;
	}
	@media (prefers-reduced-motion: reduce) {
		svg,
		svg * {
			animation: none !important;
			transition: none !important;
		}
	}
</style>
