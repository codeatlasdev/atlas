import { strip, twoServers } from "../strip.ts";

/** Both servers in sight: the one that waits and the one that does not answer. */
export default strip(["shop"], twoServers);
