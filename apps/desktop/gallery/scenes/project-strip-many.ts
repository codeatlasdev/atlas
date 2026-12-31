import { strip, twoServers } from "../strip.ts";

/** So many projects and servers that the line scrolls. */
export default strip(
	["shop", "api", "billing", "site", "orbit-studio", "docs", "a-project-with-a-very-long-name", "mail"],
	twoServers,
);
