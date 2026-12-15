// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, it } from "bun:test";
import {
	ackImpulse,
	CELEBRATE_S,
	celebrate,
	celebrateImpulse,
	equipEnter,
	equipImpulse,
	fromChannels,
	pose,
	spring,
	STIFFNESS,
	toChannels,
} from "./rig.ts";

describe("rig", () => {
	it("every channel has a spring and survives the round trip", () => {
		const p = pose("working", "wrench", 1.3);
		expect(toChannels(p).length).toBe(STIFFNESS.length);
		expect(fromChannels(toChannels(p))).toEqual(p);
	});

	it("needs_you lifts off the floor; offline sinks", () => {
		expect(Math.min(...[0.1, 0.2, 0.3].map((t) => pose("needs_you", "none", t).y))).toBeLessThan(-30);
		expect(pose("offline", "none", 0).y).toBeGreaterThan(0);
	});

	it("spring settles on the target and survives a huge frame gap", () => {
		let [x, v] = [0, 0];
		for (let i = 0; i < 240; i++) [x, v] = spring(x, v, 10, 1 / 60);
		expect(x).toBeCloseTo(10, 2);
		const [y] = spring(0, 0, 10, 5);
		expect(Number.isFinite(y) && Math.abs(y) < 20).toBe(true);
	});

	it("equip impulse has one kick per channel and hops the body up", () => {
		for (const part of ["hat", "outfit", "tool", "face", "kit", "color", "eyes"] as const) {
			const k = equipImpulse(part);
			expect(k.length).toBe(STIFFNESS.length);
			expect(k[0]).toBeLessThan(0);
		}
	});

	it("the ack nod dips toward the person, rebounds past rest and settles back", () => {
		const kick = ackImpulse();
		expect(kick.length).toBe(STIFFNESS.length);
		// A nod goes DOWN first (positive y), unlike the equip hop which goes up.
		expect(kick[0]).toBeGreaterThan(0);
		const rest = toChannels(pose("idle", "none", 0));
		let ch = rest.slice();
		const vel = kick.slice();
		let maxDip = 0;
		let minY = 0;
		for (let i = 0; i < 180; i++) {
			ch = ch.map((x, j) => {
				const [nx, nv] = spring(x, vel[j], rest[j], 1 / 60, ...STIFFNESS[j]);
				vel[j] = nv;
				return nx;
			});
			maxDip = Math.max(maxDip, ch[0] - rest[0]);
			minY = Math.min(minY, ch[0] - rest[0]);
		}
		expect(maxDip).toBeGreaterThan(5);
		expect(minY).toBeLessThan(0);
		expect(ch[0]).toBeCloseTo(rest[0], 0);
		expect(ch[3]).toBeCloseTo(rest[3], 0);
	});

	it("equip impulse really hops the sprung body, then it lands back", () => {
		let ch = toChannels(pose("idle", "none", 0));
		const vel = equipImpulse("hat");
		let minY = 0;
		for (let i = 0; i < 180; i++) {
			ch = ch.map((x, j) => {
				const [nx, nv] = spring(x, vel[j], toChannels(pose("idle", "none", 0))[j], 1 / 60, ...STIFFNESS[j]);
				vel[j] = nv;
				return nx;
			});
			minY = Math.min(minY, ch[0]);
		}
		expect(minY).toBeLessThan(-30);
		expect(ch[0]).toBeCloseTo(0, 0);
	});

	it("equipEnter starts displaced and settles to identity", () => {
		expect(equipEnter("hat", 0).dy).toBeLessThan(-100);
		expect(equipEnter("outfit", 0).reveal).toBe(0);
		expect(equipEnter("tool", 0).scale).toBeLessThan(1);
		expect(equipEnter("face", 0).scale).toBeGreaterThan(1);
		for (const part of ["hat", "outfit", "tool", "face"] as const)
			expect(equipEnter(part, 2)).toEqual({ dy: 0, dx: 0, reveal: 1, scale: 1, alpha: 1 });
	});

	it("thinking is work with the hands back at rest, tipped back; failed is a slump with the hands spread", () => {
		const think = pose("thinking", "wrench", 1.3);
		const work = pose("working", "wrench", 1.3);
		expect(think.right).toEqual(pose("idle", "wrench", 1.3).right); // no tool gesture
		expect(think.right).not.toEqual(work.right);
		expect(think.hat).toBeLessThan(0);
		const fail = pose("failed", "none", 0.7);
		expect(fail.y).toBeGreaterThan(0);
		expect(fail.r).toBeGreaterThan(5);
		expect(fail.left.x).toBeLessThan(pose("idle", "none", 0.7).left.x);
		expect(fail.right.x).toBeGreaterThan(pose("idle", "none", 0.7).right.x);
	});

	it("celebrate throws the hat up and back and a burst of confetti that falls and fades, then rests", () => {
		expect(celebrate(-0.1)).toEqual({ hatDy: 0, hatSpin: 0, confetti: [] });
		expect(celebrate(CELEBRATE_S)).toEqual({ hatDy: 0, hatSpin: 0, confetti: [] });
		const mid = celebrate(0.4);
		expect(mid.hatDy).toBeLessThan(-100);
		expect(mid.confetti.length).toBeGreaterThanOrEqual(8);
		const early = celebrate(0.1);
		const late = celebrate(0.9);
		expect(late.confetti[3].y).toBeGreaterThan(early.confetti[3].y); // falls
		expect(late.confetti[3].alpha).toBeLessThan(early.confetti[3].alpha); // fades
		expect(celebrate(0.4)).toEqual(mid); // the same burst every time
	});

	it("the celebration kick is a bigger hop than putting on a kit, with both hands thrown up", () => {
		const c = celebrateImpulse();
		expect(c.length).toBe(STIFFNESS.length);
		expect(c[0]).toBeLessThan(equipImpulse("kit")[0]);
		expect(c[6]).toBeLessThan(0);
		expect(c[9]).toBeLessThan(0);
	});
});
