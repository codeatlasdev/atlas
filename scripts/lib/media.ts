// The heavy media of the site: what it is (site/public/media/manifest.json, the one list) and where it can be had.
import { readFileSync } from "node:fs";
import { join } from "node:path";

export const SITE_URL = () => process.env.SITE_URL || "https://atlas.codeatlas.com.br";
/** A deployment that holds every file, for when the live site has lost them: Pages keeps old deployments. */
const PINNED = "https://ef1930de.atlas-site-746.pages.dev/media";

export type Media = Record<string, { sha256: string; bytes: number }>;
export const manifest = (root: string): Media => JSON.parse(readFileSync(join(root, "site/public/media/manifest.json"), "utf8")).files;

/** Where a media file is looked for, in order. */
export const sources = (): string[] =>
  [process.env.MEDIA_BASE_URL, `${SITE_URL()}/media`, process.env.MEDIA_PINNED_URL || PINNED].filter((url): url is string => !!url);

export const sha256 = (body: Uint8Array): string => new Bun.CryptoHasher("sha256").update(body).digest("hex");

/** The answer of `url`: its status (0 when nothing answered) and, for 200, its body. A network error or a server that
 * says "later" gets two more tries. */
export async function get(url: string): Promise<{ status: number; body?: Uint8Array }> {
  for (let attempt = 1; ; attempt++) {
    let status = 0;
    try {
      const response = await fetch(url);
      status = response.status;
      if (response.ok) return { status, body: await response.bytes() };
      if (status < 500 && status !== 408 && status !== 429) return { status };
    } catch {}
    if (attempt === 3) return { status };
    await Bun.sleep(attempt * 500);
  }
}
