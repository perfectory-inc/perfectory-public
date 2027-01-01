// @vitest-environment happy-dom
import type { LineageReviewItem } from "@perfectory/platform/lineage-review";
import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactElement } from "react";
import { describe, expect, it, vi } from "vitest";

import { lotsSeen, PLACE_SOURCE_LABEL, waitsFor } from "../lib/labels";
import { type Asked, keys, refused, serves, shows } from "../testing/serves";
import { decisionRequest, LegalDongPanel, PlaceReferencePanel, ReviewItemPage } from "./ReviewItemPage";
import { ReviewListPage } from "./ReviewListPage";

const show = (page: ReactElement) => {
  shows(page);
  return document.body.textContent;
};

// Synthetic codes in the repository-reserved 99999 namespace (public-repository-safety).
const parcel: LineageReviewItem = {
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

const dong: LineageReviewItem = {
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
    },
  ],
};

const listed = async (...items: LineageReviewItem[]) => {
  serves({
    list_items: () => ({ items: items, next_after: null }),
    region_lookup: () => ({ found: [{ asked: "9999930100", region: { full_name: "합성시 지금동" } }] }),
  });
  shows(<ReviewListPage />);
  await screen.findAllByRole("rowheader");
  await waitFor(() => expect(document.body.textContent).not.toContain("불러오는 중"));
  return document.body.textContent;
};

describe("the review list", () => {
  it("shows a parcel and a 법정동 pair in one table, each read its own way", async () => {
    const text = await listed(dong, parcel);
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
    evidence_kind: "code_change_by_lots",
    evidence_ref: "",
    in_effect: true,
  };
  const me = "00000000-0000-0000-0000-000000000002";
  const region_lookup = ({ query }: Asked) => ({
    found: (query?.codes ?? "").split(",").map((asked) => ({ asked, region: asked === "9999930100" ? { full_name: "합성시 지금동" } : null })),
  });
  const open = (item: LineageReviewItem, { decide, rule_on_decision }: { decide?: (asked: Asked) => unknown; rule_on_decision?: (asked: Asked) => unknown } = {}) => {
    serves({
      get_item: () => item,
      decide_item: (asked) => (asked.query?.dry_run ? { requires_approval: true } : decide?.(asked)),
      region_lookup,
      ...(rule_on_decision && { rule_on_decision }),
    });
    shows(<ReviewItemPage itemId={item.item_id} me={me} />);
  };
  const dialog = () => within(screen.getByRole("alertdialog"));

  it("names the place of the parcel, and leaves the bare number where no region has the code", async () => {
    open({ ...parcel, candidates: [candidate] });
    expect(await screen.findByRole("heading", { name: "9999930100 산 12-3 합성시 지금동" })).toBeTruthy();
    expect(screen.queryByText(/지역 코드/)).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "같은 땅" }));
    expect(dialog().getByText("9999930100 산 12-3 합성시 지금동")).toBeTruthy();
  });

  it("decides on the candidate whose button was pressed, and sends a lost request again under the same key", async () => {
    const decide = vi
      .fn()
      .mockRejectedValueOnce(new Error("lost"))
      .mockRejectedValueOnce(refused(409))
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
    const [lost, again] = decide.mock.calls;
    expect(lost?.[0].body).toMatchObject({ outcome: "link", candidate_code: old, evidence_etag: parcel.evidence_etag });
    expect(again).toEqual(lost);
    // The one before them only asked what the decision would need.
    expect(new Set(keys.slice(-3)).size).toBe(1);
    expect(keys.at(-4)).not.toBe(keys.at(-1));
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
    expect(decide.mock.calls[0]?.[0].body).toMatchObject({ outcome: "not_a_link", reason_code: "other", note: "옛 도면" });
  });

  it("lets another staff member rule on a waiting decision, never the one who made it", async () => {
    const waiting = {
      ...dong.decisions[0],
      candidate_code: old,
      requires_approval: true,
    } as LineageReviewItem["decisions"][number];
    const rule_on_decision = vi.fn().mockResolvedValue({});
    open({ ...parcel, decisions: [waiting] }, { rule_on_decision });
    await userEvent.click(await screen.findByRole("button", { name: "승인" }));
    await userEvent.click(dialog().getByRole("button", { name: "승인" }));
    expect(rule_on_decision).toHaveBeenCalledExactlyOnceWith({ path: { id: waiting.decision_id }, body: { verdict: "approved" } });
    await userEvent.click(screen.getByRole("button", { name: "거절" }));
    await userEvent.click(dialog().getByRole("button", { name: "거절" }));
    expect(rule_on_decision).toHaveBeenLastCalledWith({ path: { id: waiting.decision_id }, body: { verdict: "rejected" } });
    cleanup();
    open({ ...parcel, decisions: [{ ...waiting, decided_by: me }] });
    expect(await screen.findByText("다른 직원이 승인해야 합니다.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "승인" })).toBeNull();
  });
});

// The rows a parcel source could not place stand on the same review list.
const reference: LineageReviewItem = {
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
  it("reads as its source, reason and 법정동, with its row count", async () => {
    const text = await listed(reference);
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
