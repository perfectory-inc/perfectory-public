import { afterEach, describe, expect, it, vi } from "vitest";

import { ApiError, DawneerClient, loadSession, NotSignedIn, type Fetch, type SessionInfo } from "./client";

const SESSION: SessionInfo = { sub: "1", name: "Synthetic", email: "s@example.test", csrf: "csrf-value", ends_in_seconds: 1800 };
const ITEM = "00000000-0000-5000-8000-000000000001";

function recording(status = 200, body: unknown = {}) {
  const calls: { url: string; init: RequestInit }[] = [];
  const fetchImpl: Fetch = async (url, init) => {
    calls.push({ url: String(url), init: init ?? {} });
    return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
  };
  return { calls, fetchImpl };
}

describe("DawneerClient", () => {
  it("reads without the CSRF value and only through the server's relay", async () => {
    const { calls, fetchImpl } = recording(200, { items: [], next_after: null });
    await new DawneerClient(SESSION, fetchImpl).listItems({ kind: "legal_dong", status: "steward", prefix: "99999", undecidedOnly: true, actionableOnly: true });
    expect(calls[0]?.url).toBe(
      "/api/foundation/lineage-review/items?kind=legal_dong&status=steward&prefix=99999&undecided_only=true&actionable_only=true&limit=50",
    );
    expect(new Headers(calls[0]?.init.headers).get("x-dawneer-csrf")).toBeNull();
  });

  it("asks for complexes with Foundation's own parameter names", async () => {
    const { calls, fetchImpl } = recording(200, { complexes: [], total: 0, page: 1, size: 50, has_next: false });
    await new DawneerClient(SESSION, fetchImpl).listComplexes({ q: "합성", sidoCode: "99", developmentStage: "compensating", page: 1 });
    expect(calls[0]?.url).toBe(
      `/api/foundation/complexes?q=${encodeURIComponent("합성")}&sido_code=99&development_stage=compensating&page=1&size=50`,
    );
  });

  it("reads the data catalog through its own relay", async () => {
    const { calls, fetchImpl } = recording(200, { total: 0, start: 0, results: [] });
    const client = new DawneerClient(SESSION, fetchImpl);
    await client.searchCatalog("공시가격", 20, 20);
    await client.catalogEntity("urn:li:dataset:(urn:li:dataPlatform:synthetic,silver.synthetic,PROD)");
    expect(calls[0]?.url).toBe(`/api/data-catalog/search?q=${encodeURIComponent("공시가격")}&start=20&count=20`);
    expect(calls[1]?.url).toBe(
      `/api/data-catalog/entity?${new URLSearchParams({ urn: "urn:li:dataset:(urn:li:dataPlatform:synthetic,silver.synthetic,PROD)" }).toString()}`,
    );
  });

  it("sends the CSRF value and the idempotency key with a decision", async () => {
    const { calls, fetchImpl } = recording(200, { disposition: "recorded", requires_approval: false });
    await new DawneerClient(SESSION, fetchImpl).decide(
      ITEM,
      { outcome: "not_a_link", reason_code: "site_survey", note: "", evidence_etag: "e".repeat(64) },
      "decide-key-0001",
    );
    const headers = new Headers(calls[0]?.init.headers);
    expect(calls[0]?.init.method).toBe("POST");
    expect(headers.get("x-dawneer-csrf")).toBe("csrf-value");
    expect(headers.get("idempotency-key")).toBe("decide-key-0001");
  });

  it("a dry run carries no idempotency key and stores nothing", async () => {
    const { calls, fetchImpl } = recording(200, { disposition: "dry_run_passed", requires_approval: true });
    const result = await new DawneerClient(SESSION, fetchImpl).dryRun(ITEM, {
      outcome: "unsure",
      note: "",
      evidence_etag: "e".repeat(64),
    });
    expect(calls[0]?.url.endsWith("/decisions?dry_run=true")).toBe(true);
    expect(new Headers(calls[0]?.init.headers).get("idempotency-key")).toBeNull();
    expect(result.requires_approval).toBe(true);
  });

  it("turns 401 into NotSignedIn and other refusals into their message", async () => {
    await expect(new DawneerClient(SESSION, recording(401).fetchImpl).getItem(ITEM)).rejects.toBeInstanceOf(NotSignedIn);
    const conflict = recording(409, { error: "the evidence changed since it was read" });
    const refused = new DawneerClient(SESSION, conflict.fetchImpl).claim(ITEM);
    await expect(refused).rejects.toBeInstanceOf(ApiError);
    await expect(refused).rejects.toMatchObject({ status: 409, message: "the evidence changed since it was read" });
  });

  it("shows what a problem says, and each thing that did not fit", async () => {
    const problem = { code: "terms_invalid", detail: "약관의 모양이 아닙니다.", violations: [{ field: "title", detail: "제목이 없습니다." }] };
    const refused = new DawneerClient(SESSION, recording(422, problem).fetchImpl).claim(ITEM);
    await expect(refused).rejects.toMatchObject({ status: 422, message: "약관의 모양이 아닙니다. 제목이 없습니다." });
  });

  it("carries why a listing may not be published, and until when", async () => {
    const until = "2026-12-30T00:00:00Z";
    const { fetchImpl } = recording(403, { detail: "x", reason: "posting_restricted", until });
    const refused = new DawneerClient(SESSION, fetchImpl).listItems({ kind: "legal_dong", status: "steward", prefix: "", undecidedOnly: false, actionableOnly: false });
    await expect(refused).rejects.toMatchObject({ status: 403, reason: "posting_restricted", until });
  });
});

describe("the default fetch", () => {
  afterEach(() => vi.unstubAllGlobals());

  // A browser's fetch throws "Illegal invocation" when `this` is anything but the window or
  // undefined; this stub does the same, so a default that is called as a method fails here.
  function strictFetch() {
    return vi.fn(function (this: unknown) {
      if (this !== undefined && this !== globalThis) throw new TypeError("Illegal invocation");
      return Promise.resolve(new Response(JSON.stringify({ items: [], next_after: null }), { status: 200 }));
    });
  }

  it("is called unbound by the client and by loadSession", async () => {
    const stub = strictFetch();
    vi.stubGlobal("fetch", stub);
    await new DawneerClient(SESSION).listItems({});
    await loadSession();
    expect(stub).toHaveBeenCalledTimes(2);
  });
});
