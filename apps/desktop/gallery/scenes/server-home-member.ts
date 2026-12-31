/** The page as an Operator of the server sees it. */
import people from "../../../../testdata/crew/member_list_people.json";
import { mate } from "../crew.ts";
import { running, serverHome } from "../serverHome.ts";

export default serverHome([running(0), mate(3)], { hostd: { member_list: people.as_member } });
