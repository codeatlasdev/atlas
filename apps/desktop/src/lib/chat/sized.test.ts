// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, spyOn, test } from "bun:test";
import { widths } from "./sized.ts";

test("a row that left the page reports no width", () => {
	let report;
	const observed = spyOn(globalThis, "ResizeObserver").mockImplementation(function (callback) {
		report = callback;
		return { observe() {}, unobserve() {}, disconnect() {} };
	});
	try {
		const heard = [];
		const node = document.body.appendChild(document.createElement("div"));
		let width = 320;
		Object.defineProperty(node, "clientWidth", { get: () => width });
		// Its own observer: the app's may already exist, and must not keep this one.
		widths()((w) => heard.push(w))(node);
		report([{ target: node }]);
		// Hidden: laid out as nothing. Removed: not laid out at all.
		width = 0;
		report([{ target: node }]);
		width = 500;
		node.remove();
		report([{ target: node }]);
		expect(heard).toEqual([320]);
	} finally {
		observed.mockRestore();
	}
});
