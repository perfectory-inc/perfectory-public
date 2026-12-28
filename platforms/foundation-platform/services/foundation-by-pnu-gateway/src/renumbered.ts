import { cacheOrigin, packPolicy, policy } from "./lane";

/// A legal dong renumbered whole: its parcels keep the other nine digits of their numbers, and each lane's documents
/// stand under the code the dong had when they were baked. The map says one of the two numbers, a search the other, and
/// lanes baked from different sources differ (2026-12-28: the buildings of 80 dongs under the new code, every other
/// lane under the old). So a number is turned here, at the door, for every lane; no client asks twice.
/// It goes when the packs are keyed by place, whose number index says the same thing.

/// The API's answer to which region a code stands for, made from the official code changes.
const REGION_LOOKUP = `https://${policy.public_hostname}/v1/regions:lookup?codes=`;
const LOOKUP_TIMEOUT_MS = 3000;
/// Codes change on days announced months ahead; the edge keeps what a dong's other code is for a day.
const KEPT_SECONDS = 86400;
const DONG = new RegExp(`^[0-9]{${packPolicy.unit_prefix_length}}$`);

/// `key` (a PNU, and what may follow it) under the other code of its dong; `null` when the dong has only the one.
///
/// `null` too, told and not kept, when the lookup does not answer: most absences are of dongs never renumbered, and the
/// API's outage must not make each of them the documents' outage.
export async function underOtherCode(ctx: ExecutionContext, key: string): Promise<string | null> {
  const dong = key.slice(0, packPolicy.unit_prefix_length);
  const cacheKey = `${cacheOrigin}/other-code/${dong}`;
  const kept = await caches.default.match(cacheKey);
  const other = kept === undefined ? await askOtherCode(ctx, dong, cacheKey) : await kept.text();
  if (other === "") return null;
  return `${other}${key.slice(dong.length)}`;
}

async function askOtherCode(ctx: ExecutionContext, dong: string, cacheKey: string): Promise<string> {
  const answer = await fetch(`${REGION_LOOKUP}${dong}`, { signal: AbortSignal.timeout(LOOKUP_TIMEOUT_MS) }).catch(() => null);
  if (answer === null || !answer.ok) {
    console.log(JSON.stringify({ event: "region_lookup_failed", dong, status: answer?.status ?? null }));
    return "";
  }
  const { found: [said] } = await answer.json<{
    found: { region: { legal_dong_code: string } | null; former_code?: string | null }[];
  }>();
  const today = said?.region?.legal_dong_code ?? dong;
  const told = (today === dong ? said?.former_code : today) ?? "";
  const other = DONG.test(told) ? told : "";
  // An API deployed before the field says nothing of former codes: not an answer to keep.
  if (said?.former_code !== undefined) {
    ctx.waitUntil(
      caches.default.put(cacheKey, new Response(other, { headers: { "Cache-Control": `max-age=${KEPT_SECONDS}` } })),
    );
  }
  return other;
}
