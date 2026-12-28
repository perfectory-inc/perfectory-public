import { cacheOrigin, packPolicy, policy } from "./lane";

/// A legal dong renumbered whole: its parcels keep the other nine digits of their numbers, so a number under one of its
/// codes names the parcel that has it under another. It is turned here, at the door, for every lane; no client asks twice.

/// The API's answer to which region a code stands for, made from the official code changes.
const REGION_LOOKUP = `https://${policy.public_hostname}/v1/regions:lookup?codes=`;
const LOOKUP_TIMEOUT_MS = 3000;
/// Codes change on days announced months ahead; the edge keeps what a dong's other code is for a day.
const KEPT_SECONDS = 86400;
const DONG = new RegExp(`^[0-9]{${packPolicy.unit_prefix_length}}$`);

/// What the API says of a code. `former_code`: the one code that became the region's. `registered_code`: the code the
/// place registry knows the dong's parcels by, when it is not the one asked.
interface Said {
  region: { legal_dong_code: string } | null;
  former_code?: string | null;
  registered_code?: string | null;
}
type Field = "former_code" | "registered_code";

/// `pnu`, a number no place ever had, under the code the registry knows its dong's parcels by, as every reader of a
/// number asks (`place_door::other_codes_sql`); `null` when the dong has no other.
export function underRegisteredCode(ctx: ExecutionContext, pnu: string): Promise<string | null> {
  return under(ctx, pnu, "registered_code");
}

/// `key` (a PNU, and what may follow it) under the other code of its dong; `null` when the dong has only the one. For
/// packs keyed by PNU, whose documents stand under the code the dong had when they were baked, not the same in every
/// lane (2026-12-28: the buildings of 80 dongs under the new code, every other lane under the old).
export function underOtherCode(ctx: ExecutionContext, key: string): Promise<string | null> {
  return under(ctx, key, "former_code");
}

/// `null` too, told and not kept, when the lookup does not answer: most absences are of dongs never renumbered, and the
/// API's outage must not make each of them the documents' outage.
async function under(ctx: ExecutionContext, key: string, field: Field): Promise<string | null> {
  const dong = key.slice(0, packPolicy.unit_prefix_length);
  const cacheKey = `${cacheOrigin}/${field}/${dong}`;
  const kept = await caches.default.match(cacheKey);
  const other = kept === undefined ? await askOtherCode(ctx, dong, field, cacheKey) : await kept.text();
  if (other === "") return null;
  return `${other}${key.slice(dong.length)}`;
}

async function askOtherCode(ctx: ExecutionContext, dong: string, field: Field, cacheKey: string): Promise<string> {
  const answer = await fetch(`${REGION_LOOKUP}${dong}`, { signal: AbortSignal.timeout(LOOKUP_TIMEOUT_MS) }).catch(() => null);
  if (answer === null || !answer.ok) {
    console.log(JSON.stringify({ event: "region_lookup_failed", dong, status: answer?.status ?? null }));
    return "";
  }
  const { found: [said] } = await answer.json<{ found: Said[] }>();
  const today = said?.region?.legal_dong_code ?? dong;
  const told = (field === "former_code" && today !== dong ? today : said?.[field]) ?? "";
  const other = DONG.test(told) ? told : "";
  // An API deployed before the field says nothing of it: not an answer to keep.
  if (said?.[field] !== undefined) {
    ctx.waitUntil(
      caches.default.put(cacheKey, new Response(other, { headers: { "Cache-Control": `max-age=${KEPT_SECONDS}` } })),
    );
  }
  return other;
}
