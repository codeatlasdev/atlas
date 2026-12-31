/** A quiet server: nobody waits and nobody works. */
import { mate } from "../crew.ts";
import { serverHome } from "../serverHome.ts";

export default serverHome([
	mate(0),
	mate(1, { name: "Zoro, the one who keeps the continuous integration green" }),
]);
