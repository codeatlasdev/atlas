// The app's log names the page a line comes from and its age: `[page <timeOrigin> +<ms>ms] <text>` (#1557).

/** When a script left a page by reloading it: which page, and how old it was. */
export interface Left {
	page: number;
	age: number;
}

export interface PageLine {
	page: number;
	age: number;
	text: string;
}

export function pageLine(message: string): PageLine | undefined {
	const [, page, age, text] = /^\[page (\d+) \+(\d+)ms\] (.*)/.exec(message) ?? [];
	return page ? { page: Number(page), age: Number(age), text: text! } : undefined;
}

/** Whether a page said `message` after the script had already left it: WebKitGTK takes the objects of a page away while
 * its last promises still run, and they fail on that. What the page said before is still its own. */
export function afterLeaving(message: string, left: readonly Left[]): boolean {
	const line = pageLine(message);
	return line !== undefined && left.some((l) => l.page === line.page && line.age >= l.age);
}
