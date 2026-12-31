// @vitest-environment happy-dom
import { I18nProvider } from "@perfectory/ui";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactElement } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { ApiError, type DawneerClient, type ReviewItem, type ReviewRow } from "../api/client";
import { lotsSeen, PLACE_SOURCE_LABEL, waitsFor } from "../lib/labels";
import { decisionRequest, LegalDongPanel, PlaceReferencePanel, ReviewItemPage } from "./ReviewItemPage";
import { ReviewTable } from "./ReviewListPage";

afterEach(cleanup);
const show = (page: ReactElement) =>
  render(page, {
    wrapper: ({ children }) => (
      <I18nProvider locale="ko-KR">
        <QueryClientProvider client={new QueryClient()}>{children}</QueryClientProvider>
      </I18nProvider>
    ),
  }).container.textContent;

// Synthetic codes in the repository-reserved 99999 namespace (public-repository-safety).
const parcel: ReviewItem = {
  item_id: "00000000-0000-5000-8000-000000000001",
  kind: "parcel",
  subject_code: "9999930100200120003",
  status: "pending",
  evidence_etag: "0".repeat(64),
  candidates: [],
  legal_dong: null,
  claim: null,
  decisions: [],
};

const dong: ReviewItem = {
  item_id: "00000000-0000-5000-8000-000000000002",
  kind: "legal_dong",
  subject_code: "9999910100",
  status: "steward",
  evidence_etag: "1".repeat(64),
  candidates: [],
  legal_dong: {
    name: "합성시 옛동",
    level: "eupmyeondong",
    abolished_date: "20990630",
    rule: "ambiguous_name_match",
    jibun: "no 지번 in any new code",
    split_into: {},
    waiting_for: "",
    official_history: "read",
    official_partial_moves: 0,
    candidates: [
      { code: "9999930100", name: "합성시 새동", created_date: "20990701" },
      { code: "9999930200", name: "합성시 다른동", created_date: "" },
    ],
  },
  claim: null,
  decisions: [
    {
      decision_id: "00000000-0000-7000-8000-000000000009",
      outcome: "link",
      candidate_code: "9999930100",
      reason_code: "official_document",
      note: "합성 공문",
      decided_by: "00000000-0000-0000-0000-000000000001",
      decided_at: "2099-07-02T00:00:00Z",
      requires_approval: false,
      approval: null,
      in_effect: true,
    },
  ],
};

const rowOf = ({ item_id, kind, subject_code, status, candidates, legal_dong, place_reference, decisions }: ReviewItem): ReviewRow => ({
  item_id,
  kind,
  subject_code,
  status,
  name: legal_dong?.name ?? null,
  candidates: (legal_dong?.candidates ?? candidates).length,
  rows: place_reference?.rows ?? null,
  claimed: false,
  decisions: decisions.length,
});

describe("the review list", () => {
  it("shows a parcel and a 법정동 pair in one table, each read its own way", () => {
    const text = show(<ReviewTable items={[rowOf(dong), rowOf(parcel)]} nameOf={() => "합성시 지금동"} />);
    for (const shown of ["필지 계보", "법정동 짝", "9999930100 산 12-3", "9999910100", "합성시 옛동", "합성시 지금동", "사람 확인", "후보 2개"])
      expect(text).toContain(shown);
    expect(screen.getByRole("link", { name: "9999910100" }).getAttribute("href")).toBe(`/lineage/${dong.item_id}`);
  });
});

describe("a decision", () => {
  it("pairs a 법정동 code without a reason", () => {
    const body = decisionRequest(dong, "link", "9999930100", "official_document", "");
    expect(body).toEqual({ outcome: "link", candidate_code: "9999930100", note: "", evidence_etag: dong.evidence_etag });
  });

  it("sends a parcel decision without a reason when none is picked, and the one picked otherwise", () => {
    expect(decisionRequest(parcel, "not_a_link", "", undefined, "")).not.toHaveProperty("reason_code");
    expect(decisionRequest(parcel, "not_a_link", "", "site_survey", "").reason_code).toBe("site_survey");
    expect(decisionRequest(parcel, "unsure", "", "site_survey", "")).not.toHaveProperty("reason_code");
  });
});

describe("a 법정동 item", () => {
  const decide = (_: string, code: string) => <button type="button">{`짝 ${code}`}</button>;

  it("shows what the pairing run recorded and the codes it offers", () => {
    const text = show(<LegalDongPanel item={dong} decide={decide} />);
    for (const shown of ["합성시 옛동", "읍면동", "2099년 6월 30일", "2099년 7월 1일", "이름이 맞는 새 코드가 여럿입니다", "합성시 새동", "짝 9999930200"])
      expect(text).toContain(shown);
  });

  it("asks for a code when the run offered none, and offers the decision once it is whole", async () => {
    if (!dong.legal_dong) throw new Error("the fixture is a 법정동 item");
    show(<LegalDongPanel item={{ ...dong, legal_dong: { ...dong.legal_dong, candidates: [] } }} decide={decide} />);
    await userEvent.type(screen.getByRole("textbox", { name: "새 코드" }), "99999-3010");
    expect(screen.queryByRole("button")).toBeNull();
    await userEvent.type(screen.getByRole("textbox", { name: "새 코드" }), "0");
    expect(screen.getByRole("button", { name: "짝 9999930100" })).toBeTruthy();
  });

  it("says in Korean what the run wrote in its own words", () => {
    expect(lotsSeen("best 9999930100 share 0.9120 (tied)")).toBe("지번의 91%가 9999930100에 있습니다. 같은 만큼인 코드가 더 있습니다.");
    expect(lotsSeen("no 지번 in any new code; official history splits it")).toBe("같은 지번이 있는 새 코드가 없습니다.");
    expect(waitsFor("official partial: 3 of 1200 parcels linked")).toContain("필지 1,200개 가운데 3개");
  });
});

describe("a parcel item's page", () => {
  const old = "9999910100100120003";
  const candidate = {
    predecessor_pnu: old,
    relation: "code_change",
    grade: "inferred",
    evidence_kind: "code_change_by_name",
    evidence_ref: "",
    in_effect: true,
  };
  const me = "00000000-0000-0000-0000-000000000002";
  const regions = async (codes: string[]) =>
    codes.map((asked) => ({ asked, region: asked === "9999930100" ? { full_name: "합성시 지금동" } : null }));
  const open = (item: ReviewItem, calls: object) => {
    const client = { getItem: async () => item, dryRun: async () => ({ requires_approval: true }), regions, ...calls };
    show(<ReviewItemPage client={client as unknown as DawneerClient} itemId={item.item_id} me={me} />);
  };
  const dialog = () => within(screen.getByRole("alertdialog"));

  it("names the place of the parcel, and leaves the bare number where no region has the code", async () => {
    open({ ...parcel, candidates: [candidate] }, {});
    expect(await screen.findByRole("heading", { name: "9999930100 산 12-3 합성시 지금동" })).toBeTruthy();
    expect(screen.queryByText(/지역 코드/)).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "같은 땅" }));
    expect(dialog().getByText("9999930100 산 12-3 합성시 지금동")).toBeTruthy();
  });

  it("decides on the candidate whose button was pressed, and sends a lost request again under the same key", async () => {
    const decide = vi
      .fn()
      .mockRejectedValueOnce(new TypeError("lost"))
      .mockRejectedValueOnce(new ApiError(409, "changed"))
      .mockResolvedValue({ requires_approval: true });
    open({ ...parcel, candidates: [candidate] }, { decide });
    await userEvent.click(await screen.findByRole("button", { name: "같은 땅" }));
    expect(await dialog().findByText("다른 직원이 승인해야 반영됩니다.")).toBeTruthy();
    const press = () => userEvent.click(dialog().getByRole("button", { name: "같은 땅" }));
    await press();
    await dialog().findByRole("alert");
    await press();
    await dialog().findByText(/적지 않았습니다/);
    await press();
    expect((await screen.findByRole("status")).textContent).toBe("적었습니다. 다른 직원이 승인하면 반영됩니다.");
    const [lost, again, next] = decide.mock.calls;
    expect(lost?.[1]).toMatchObject({ outcome: "link", candidate_code: old, evidence_etag: parcel.evidence_etag });
    expect(again?.[2]).toBe(lost?.[2]);
    expect(next?.[2]).not.toBe(lost?.[2]);
  });

  it("asks what was seen when the reason is none of the listed", async () => {
    const decide = vi.fn().mockResolvedValue({ requires_approval: false });
    open(parcel, { decide });
    await userEvent.click(await screen.findByRole("button", { name: "원래 번호 없음" }));
    await userEvent.click(dialog().getByRole("button", { name: /보고 정한 것/ }));
    await userEvent.click(screen.getByRole("option", { name: "기타" }));
    await userEvent.click(dialog().getByRole("button", { name: "원래 번호 없음" }));
    expect(decide).not.toHaveBeenCalled();
    await userEvent.type(dialog().getByRole("textbox", { name: "그렇게 정한 근거" }), "옛 도면");
    await userEvent.click(dialog().getByRole("button", { name: "원래 번호 없음" }));
    expect(decide.mock.calls[0]?.[1]).toMatchObject({ outcome: "not_a_link", reason_code: "other", note: "옛 도면" });
  });

  it("lets another staff member rule on a waiting decision, never the one who made it", async () => {
    const waiting = {
      ...dong.decisions[0],
      candidate_code: old,
      requires_approval: true,
      in_effect: false,
    } as ReviewItem["decisions"][number];
    const rule = vi.fn().mockResolvedValue({});
    open({ ...parcel, decisions: [waiting] }, { rule });
    await userEvent.click(await screen.findByRole("button", { name: "승인" }));
    await userEvent.click(dialog().getByRole("button", { name: "승인" }));
    expect(rule).toHaveBeenCalledExactlyOnceWith(waiting.decision_id, { verdict: "approved", note: "" });
    await userEvent.click(screen.getByRole("button", { name: "거절" }));
    await userEvent.click(dialog().getByRole("button", { name: "거절" }));
    expect(rule).toHaveBeenCalledOnce();
    await userEvent.type(dialog().getByRole("textbox", { name: "거절하는 이유" }), "다른 땅");
    await userEvent.click(dialog().getByRole("button", { name: "거절" }));
    expect(rule).toHaveBeenLastCalledWith(waiting.decision_id, { verdict: "rejected", note: "다른 땅" });
    cleanup();
    open({ ...parcel, decisions: [{ ...waiting, decided_by: me }] }, {});
    expect(await screen.findByText("다른 직원이 승인해야 합니다.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "승인" })).toBeNull();
  });

  it("says which decision stands and why a second person refused the later one", async () => {
    const stands = { ...dong.decisions[0], candidate_code: old } as ReviewItem["decisions"][number];
    const refused = {
      ...stands,
      decision_id: "00000000-0000-7000-8000-000000000010",
      outcome: "not_a_link",
      requires_approval: true,
      in_effect: false,
      approval: "rejected",
      approval_note: "같은 땅입니다",
      approved_by: me,
      approved_at: "2099-07-03T00:00:00Z",
    } as ReviewItem["decisions"][number];
    open({ ...parcel, decisions: [refused, stands] }, {});
    const [first, second] = (await screen.findAllByRole("listitem")).slice(-2);
    expect(first?.textContent).toMatch(/거절됨.*거절: 나 · .*같은 땅입니다/);
    expect(first?.textContent).not.toContain("지금 따르는 결정");
    expect(second?.textContent).toContain("지금 따르는 결정");
  });
});

// The rows a parcel source could not place stand on the same review list.
const reference: ReviewItem = {
  item_id: "00000000-0000-5000-8000-000000000003",
  kind: "place_reference",
  subject_code: "silver.real_transaction|jibun_masked|9999910100",
  status: "awaiting_data",
  evidence_etag: "2".repeat(64),
  candidates: [],
  legal_dong: null,
  place_reference: {
    source: "silver.real_transaction",
    reason: "jibun_masked",
    legal_dong_code: "9999910100",
    rows: 12345,
    sample_row_keys: ["99999-a", "99999-b"],
  },
  claim: null,
  decisions: [],
};

describe("a place-reference item", () => {
  it("reads as its source, reason and 법정동, with its row count", () => {
    const text = show(<ReviewTable items={[rowOf(reference)]} nameOf={() => undefined} />);
    for (const shown of ["자리를 못 찾은 자료", "실거래가 · 지번이 가려져서 옴 · 9999910100", "12,345건", "자료를 기다림"])
      expect(text).toContain(shown);
    const panel = show(<PlaceReferencePanel item={reference} />);
    for (const shown of ["실거래가", "9999910100", "12,345건", "99999-a, 99999-b"]) expect(panel).toContain(shown);
  });

  // Read at test time: the console image builds from web/ alone, so tsc must not resolve this file.
  it("names every source whose rows a resolver places, and no other", async () => {
    const file = "../../../../../platforms/foundation-platform/contracts/lakehouse/industrial_complex_lakehouse_contracts.json";
    const contracts = JSON.stringify((await import(/* @vite-ignore */ new URL(file, import.meta.url).href)).default);
    const tables = contracts.split(/"(?=silver\.[a-z_]+":\{)/).filter((part) => part.startsWith("silver."));
    const placed = tables.filter((table) => table.includes('"pnu_unresolved_reason"')).map((table) => table.slice(0, table.indexOf('"')));
    expect(Object.keys(PLACE_SOURCE_LABEL).sort()).toEqual(placed.sort());
  });
});
