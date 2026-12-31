import { describe, expect, it } from "vitest";

import {
  ACTION_LABELS,
  ACTOR_KIND_LABELS,
  actorText,
  appliedViaHref,
  auditQuery,
  changedKeys,
  IMPORT_STATE,
  objectText,
  RESULT_LABELS,
  SOURCE_LABELS,
} from "./audit";

interface AuditContract {
  actor_kinds: string[];
  results: string[];
  writers: { source: string }[];
  actions: { action: string }[];
  cursor_states: string[];
}
// Read at test time: the console image builds from web/ alone, so tsc must not resolve this file.
const AUDIT_CONTRACT = "../../../../../platforms/foundation-platform/config/audit-events.contract.json";

describe("labels", () => {
  // The chain's words are the contract's; the screen only names them.
  it("name every word the audit contract lists, and no other", async () => {
    const contract = ((await import(/* @vite-ignore */ new URL(AUDIT_CONTRACT, import.meta.url).href)) as { default: AuditContract }).default;
    expect(Object.keys(ACTOR_KIND_LABELS).sort()).toEqual([...contract.actor_kinds].sort());
    expect(Object.keys(RESULT_LABELS).sort()).toEqual([...contract.results].sort());
    expect(Object.keys(ACTION_LABELS).sort()).toEqual(contract.actions.map(({ action }) => action).sort());
    expect(Object.keys(IMPORT_STATE).sort()).toEqual([...contract.cursor_states].sort());
    expect(Object.keys(SOURCE_LABELS).sort()).toEqual([...new Set(contract.writers.map((writer) => writer.source))].sort());
  });
});

describe("auditQuery", () => {
  it("leaves empty filters out and turns KST days into instants", () => {
    const query = auditQuery({ actor: "me", objectType: " job ", objectId: "", from: "2026-11-19", to: "2026-11-19" });
    expect(query.get("actor")).toBe("me");
    expect(query.get("object_type")).toBe("job");
    expect(query.has("object_id")).toBe(false);
    // 2026-11-19 00:00 KST is 11-18 15:00 UTC; the end of the day is the next day's start.
    expect(query.get("from")).toBe("2026-11-18T15:00:00.000Z");
    expect(query.get("to")).toBe("2026-11-19T15:00:00.000Z");
  });

  it("ignores a day that is not YYYY-MM-DD and carries extra fields", () => {
    const query = auditQuery({ from: "yesterday" }, { limit: "100" });
    expect(query.has("from")).toBe(false);
    expect(query.get("limit")).toBe("100");
  });
});

describe("changedKeys", () => {
  it("lists only keys whose values differ, in key order", () => {
    expect(changedKeys({ max: 2, same: "x" }, { max: 3, same: "x", added: true })).toEqual([
      { key: "added", before: null, after: "true" },
      { key: "max", before: "2", after: "3" },
    ]);
    expect(changedKeys(null, { lanes: "a" })).toEqual([{ key: "lanes", before: null, after: "a" }]);
  });
});

describe("actorText", () => {
  it("names a staff member by their number, a member by their short id, and else the source's own id", () => {
    const id = "00000000-0000-4000-8000-0000000000aa";
    const name = (staff: string) => (staff === "1" ? "한보기" : `직원 ${staff}`);
    expect(actorText({ actor_kind: "staff", actor_staff_id: id, actor_subject: "1" }, name)).toBe("한보기");
    expect(actorText({ actor_kind: "unlinked", actor_subject: "staff:1" }, name)).toBe("한보기");
    expect(actorText({ actor_kind: "staff", actor_staff_id: id }, name)).toBe(`직원 ${id}`);
    expect(actorText({ actor_kind: "unlinked", actor_subject: `member:${id}` }, name)).toBe("회원 0000…00aa");
    expect(actorText({ actor_kind: "unlinked", actor_external: "unix:1000@ai-server" }, name)).toBe("unix:1000@ai-server");
    expect(actorText({ actor_kind: "system", actor_external: "hold" }, name)).toBe("시스템");
  });
});

describe("objectText", () => {
  it("names the kind and shortens an id, not a name", () => {
    expect(objectText("listing", "00000000-0000-4000-8000-0000000000aa")).toBe("매물 0000…00aa");
    expect(objectText("lane", "real_transaction")).toBe("작업 real_transaction");
    expect(objectText("claim", "00000000-0000-4000-8000-0000000000aa", "staff.read")).toBe("사업자 인증 0000…00aa");
    expect(objectText("route", "/v1/staff/claims", "staff.list")).toBe("주소 /v1/staff/claims");
  });

  it("names what the member service calls a member by its action, and a look at many", () => {
    const id = "00000000-0000-4000-8000-0000000000aa";
    expect(objectText("member", id, "member.withdraw")).toBe("회원 0000…00aa");
    expect(objectText("member", id, "terms.approve")).toBe("약관 초안 0000…00aa");
    expect(objectText("member", id, "staff.seller_contact")).toBe("의뢰 0000…00aa");
    expect(objectText("member", "conversations", "staff.conversation_list")).toBe("대화 여러 건");
    expect(objectText("member", "documents", "staff.documents_read")).toBe("서류 여러 건");
    expect(objectText("listing", "review", "listing.review_read")).toBe("매물 여러 건");
  });
});

describe("appliedViaHref", () => {
  it("links a pull request and a deployed commit, nothing else", () => {
    expect(appliedViaHref("pull_request", "1437")).toBe("https://github.com/perfectory-inc/perfectory-public/pull/1437");
    expect(appliedViaHref("deploy", "95b3e810")).toBe(
      "https://github.com/perfectory-inc/perfectory-public/commit/95b3e810",
    );
    expect(appliedViaHref("api", "x")).toBeNull();
    expect(appliedViaHref("pull_request", "1;evil")).toBeNull();
  });
});
