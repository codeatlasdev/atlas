// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * What a real engine makes of a page, for the tests that happy-dom cannot answer (cascade layers, layout). macOS only.
 *
 * The page is written into `about:blank`, never navigated to as a `data:` URL: WebKit now and then never finishes
 * loading one of a few KB (6 loads in 415 with 10 and 24 KB, also in plain `bun`; 0 in 750 with a page of a few bytes).
 */
const DEADLINE_MS = 15_000;

/** Loads `html` in a page of its own and returns what `expression` reads there. */
export async function inWebKit(html: string, expression: string) {
	const view = new Bun.WebView({ width: 400, height: 300, backend: "webkit" });
	const silent = Promise.withResolvers<never>();
	let step = "opening about:blank";
	const timer = setTimeout(
		() => silent.reject(new Error(`WebKit did not answer in ${DEADLINE_MS / 1000} s, ${step}`)),
		DEADLINE_MS,
	);
	const read = async () => {
		await view.navigate("about:blank");
		step = "writing the page";
		await view.evaluate(`document.open(), document.write(${JSON.stringify(html)}), document.close()`);
		step = "reading it";
		return view.evaluate(expression);
	};
	try {
		return await Promise.race([read(), silent.promise]);
	} finally {
		clearTimeout(timer);
		view.close();
	}
}
