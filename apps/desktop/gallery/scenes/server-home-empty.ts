/** A server with no crewmate yet. */
import { serverHome } from "../serverHome.ts";

export default serverHome([], { hostd: { crew_github_status: { installed: true, login: null } } });
