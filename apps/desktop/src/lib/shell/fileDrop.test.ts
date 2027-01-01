// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { filesDragged, takesFiles } from "./fileDrop.ts";

const real = document.elementFromPoint;
const offs = [];
afterEach(() => {
	filesDragged({ type: "leave" }, 1);
	for (const off of offs.splice(0)) off();
	document.elementFromPoint = real;
	document.body.innerHTML = "";
});
function chat(takes) {
	const node = document.body.appendChild(document.createElement("div"));
	node.append(document.createElement("textarea"));
	const heard = [];
	offs.push(
		takesFiles({
			over: (on) => heard.push(on),
			drop: (paths) => heard.push(paths),
			...(takes ? { takes } : {}),
		})(node),
	);
	return { node, heard };
}
const at = (type, x, paths) => filesDragged({ type, position: { x, y: 10 }, paths }, 2);

// Reported 2026-12-31: a file dropped on a chat opened in a tab; Tauri gives the drop to the window, not to the box.
test("a drop belongs to the chat under the pointer, in physical pixels, and to nobody elsewhere", () => {
	const [left, right] = [chat(), chat()];
	document.elementFromPoint = (x) =>
		x < 100 ? left.node.firstChild : x < 200 ? right.node.firstChild : document.body;
	expect(at("enter", 100, ["/a"])).toBe(false);
	at("over", 110);
	expect(left.heard).toEqual([true]);
	at("over", 300);
	expect(left.heard).toEqual([true, false]);
	expect(at("drop", 300, ["/a", "/b", "/a"])).toBe(true);
	expect(right.heard).toEqual([true, false, ["/a", "/b"]]);
	expect(at("drop", 500, ["/a"])).toBe(false);
});

test("a drag that leaves the window, or a chat that takes nothing, lights nothing", () => {
	let open = true;
	const one = chat(() => open);
	document.elementFromPoint = () => one.node;
	at("over", 10);
	filesDragged({ type: "leave" }, 2);
	expect(one.heard).toEqual([true, false]);
	open = false;
	at("over", 10);
	expect(at("drop", 10, ["/a"])).toBe(false);
	expect(one.heard).toEqual([true, false]);
});
