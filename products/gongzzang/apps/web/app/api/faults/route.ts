import type { NextRequest } from "next/server";
import { z } from "zod";
import { FAULTS, type FaultLine, SCREENS, SHAPE } from "@/lib/fault-line";
import { readWhole } from "@/lib/platform/body";
import { siteOrigin } from "@/lib/site-origin";

// What a browser says went wrong on its screen (lib/faults.ts), kept as one line of the log. Anyone may send one, so
// every field is one of our own names or a number, and anything else refuses the whole. proxy.ts counts the requests.

const LIMIT = 2048;

const Line: z.ZodType<FaultLine> = z.strictObject({
  kind: z.enum(FAULTS),
  screen: z.enum(SCREENS),
  number: z.string().regex(SHAPE.number),
  release: z.string().regex(SHAPE.release).optional(),
  name: z.string().regex(SHAPE.name).optional(),
  at: z.string().regex(SHAPE.at).optional(),
});

// What the count of the server's own faults looks for (infra/aws dagster.tf logged_errors): a visitor cannot add to it.
const RINGS = /ERROR|Error:/;

const answer = (status: number) => new Response(null, { status });

async function lineOf(
  body: NonNullable<NextRequest["body"]>,
  size: number,
): Promise<string | undefined> {
  try {
    const said = JSON.parse(new TextDecoder().decode(await readWhole(body, size)));
    const line = JSON.stringify({ event: "screen_fault", ...Line.parse(said) });
    return RINGS.test(line) ? undefined : line;
  } catch {
    return undefined;
  }
}

export async function POST(req: NextRequest): Promise<Response> {
  if (req.headers.get("origin") !== siteOrigin()) return answer(403);
  const size = Number(req.headers.get("content-length") ?? Number.NaN);
  if (!(size > 0)) return answer(411);
  if (size > LIMIT) return answer(413);
  const line = req.body && (await lineOf(req.body, size));
  if (!line) return answer(400);
  console.info(line);
  return answer(204);
}
