import { afterEach, describe, expect, it, vi } from "vitest";

import { ApiError, DawneerClient, loadSession, NotSignedIn, type Fetch, type SessionInfo } from "./client";

const SESSION: SessionInfo = { sub: "1", name: "Synthetic", email: "s@example.test", roles: [], csrf: "csrf-value", gongzzang: "https://site.example.test", photos: "https://api.example.test", ends_in_seconds: 1800 };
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
    expect(new Headers(calls[0]?.init.headers).get("x-csrf")).toBeNull();
  });

  it("asks for complexes with Foundation's own parameter names", async () => {
    const { calls, fetchImpl } = recording(200, { complexes: [], total: 0, page: 1, size: 50, has_next: false });
    await new DawneerClient(SESSION, fetchImpl).listComplexes({ q: "합성", sidoCode: "99", developmentStage: "compensating", page: 1 });
    expect(calls[0]?.url).toBe(
      `/api/foundation/complexes?q=${encodeURIComponent("합성")}&sido_code=99&development_stage=compensating&page=1&size=50`,
    );
  });

  it("reads the data catalog through its own relay", async () => {
    const { calls, fetchImpl } = recording(200, { fields: [], upstream: [], downstream: [] });
    const client = new DawneerClient(SESSION, fetchImpl);
    await client.catalogEntity("urn:li:dataset:(urn:li:dataPlatform:synthetic,silver.synthetic,PROD)");
    expect(calls[0]?.url).toBe(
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
    expect(headers.get("x-csrf")).toBe("csrf-value");
    expect(headers.get("idempotency-key")).toBe("decide-key-0001");
  });

  it("asks an unanswered act again under the same key, and an answered one under a new one", async () => {
    const sent: Headers[] = [];
    const answers = [503, 200, 409, 200];
    const fetchImpl: Fetch = async (_, init) => {
      sent.push(new Headers(init?.headers));
      return new Response("{}", { status: answers.shift() ?? 200 });
    };
    const client = new DawneerClient(SESSION, fetchImpl);
    for (const _ of [1, 2, 3, 4]) await client.recordDealStep(ITEM, 3, { kind: "called", reached: true }).catch(() => {});
    const [lost, again, refused, next] = sent.map((headers) => headers.get("idempotency-key"));
    expect(again).toBe(lost);
    expect(new Set([again, refused, next]).size).toBe(3);
    expect(sent[0]?.get("if-match")).toBe('"3"');
  });

  it("asks a write with a key once more when no answer came, and a read not", async () => {
    const { calls, fetchImpl } = recording(200, {});
    let cut = 1;
    const cutting: Fetch = async (url, init) => {
      const answer = await fetchImpl(url, init);
      if (cut-- > 0) throw new TypeError("Failed to fetch");
      return answer;
    };
    const client = new DawneerClient(SESSION, cutting);
    await client.sendMessage(ITEM, "say-key-0001", "합성");
    expect(calls).toHaveLength(2);
    expect(calls[1]).toEqual(calls[0]);
    cut = 1;
    await expect(client.listItems({})).rejects.toThrow("Failed to fetch");
    expect(calls).toHaveLength(3);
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

  it("sends a reason written on several lines as the one line the identity service takes", async () => {
    const { fetchImpl, calls } = recording(200, {});
    await new DawneerClient(SESSION, fetchImpl).renameStaff("1", "보기", " 잘못 적음\n다시 확인함 ");
    expect(JSON.parse(String(calls[0]?.init.body))).toEqual({ name: "보기", reason: "잘못 적음 다시 확인함" });
  });

  it("shows what a problem says, and each thing that did not fit", async () => {
    const problem = { code: "terms_invalid", detail: "약관의 모양이 아닙니다.", violations: [{ field: "title", detail: "제목이 없습니다." }] };
    const refused = new DawneerClient(SESSION, recording(422, problem).fetchImpl).claim(ITEM);
    await expect(refused).rejects.toMatchObject({ status: 422, message: "약관의 모양이 아닙니다. 제목이 없습니다." });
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
