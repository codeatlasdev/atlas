import { strip, twoServers } from "../strip.ts";

/** Two projects and two servers: one waits for the person, one does not answer. */
export default strip(["shop", "orbit-studio"], twoServers);
