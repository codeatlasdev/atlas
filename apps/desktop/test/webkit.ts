// @ts-nocheck bun's WebView types are not part of the app tsconfig
/** How long a page may stay silent: a healthy one answers in under a second, also on a loaded machine. */
const SILENT_MS = 15_000;

/** Loads `html` in a WebKit page of its own and reads `expression` there. macOS only. */
export async function inWebKit(html: string, expression: string) {
	for (let attempt = 1; ; attempt++) {
		const view = new Bun.WebView({ width: 400, height: 300, backend: "webkit" });
		const silent = Promise.withResolvers<never>();
		const timer = setTimeout(() => silent.reject(new Error("WebKit did not answer")), SILENT_MS);
		try {
			const read = view
				.navigate(`data:text/html;charset=utf-8,${encodeURIComponent(html)}`)
				.then(() => view.evaluate(expression));
			return await Promise.race([read, silent.promise]);
		} catch (e) {
			// Now and then the first navigation of a new WebKit host never resolves (seen 1 run in 5 at load 25).
			if (attempt === 3 || !String(e).includes("did not answer")) throw e;
			console.warn("WebKit did not answer: asking a new page");
		} finally {
			clearTimeout(timer);
			view.close();
		}
	}
}
