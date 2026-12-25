// Prints the identity that signs local debug bundles (see dev-signing-identity.test.ts for why): an explicit
// APPLE_SIGNING_IDENTITY, else the first "Apple Development" identity in the keychain, else "-" (ad hoc).
import { output } from "./lib/proc";

const found = () => /"(Apple Development: [^"]*)"/.exec(output(["security", "find-identity", "-v", "-p", "codesigning"]))?.[1];
console.log(process.env.APPLE_SIGNING_IDENTITY || found() || "-");
