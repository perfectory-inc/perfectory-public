import { readFileSync } from "node:fs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const claims = vi.fn();
const invited = vi.fn();
vi.mock("@/lib/api/api-proxy-client.generated", async (original) => ({
  ...(await original<object>()),
  apiProxyClient: {
    invitedTo: { getJson: (...args: unknown[]) => invited(...args) },
    organizationClaim: { postJson: (...args: unknown[]) => claims(...args) },
  },
}));

import { HTTPError } from "ky";
import messages from "@/lib/i18n/ko.json";
import {
  businessClaimOf,
  type CertificateReading,
  type Claim,
  claim,
  claimsToShow,
  fetchInvitedTo,
  formatDay,
  inviteLink,
  isUnsure,
  lacks,
  PAPER_STATEMENT,
  uploadDocument,
  valuesOf,
} from "@/lib/members/organizations";

const READING: CertificateReading = {
  registration_number: "9999900001",
  trade_name: "합성 상회",
  representatives: ["합성대표"],
  representatives_missing: false,
  opened_on: "2020-01-02",
  address: "예시도 예시시 예시로 99, 3층 301호",
  sectors: ["제조업", "도매 및 소매업"],
  items: [],
  corporate_registration_number: "9999999999999",
  unsure: ["address", "representative"],
};

describe("사업자 신청의 칸", () => {
  it("읽은 값으로 칸을 채우고, 신청에는 숫자와 앞뒤 공백 없는 값만 보내요", () => {
    const values = valuesOf(READING);
    expect(values.registration_number).toBe("999-99-00001");
    expect(values.corporate_registration_number).toBe("999999-9999999");
    const papers = { certificate_id: "c" };
    expect(businessClaimOf({ ...values, trade_name: " 합성 상회 " }, papers)).toEqual({
      kind: "business",
      registration_number: "9999900001",
      trade_name: "합성 상회",
      representative_name: "합성대표",
      opened_on: "2020-01-02",
      address: "예시도 예시시 예시로 99, 3층 301호",
      sector: "제조업",
      corporate_registration_number: "999999-9999999",
      certificate_id: "c",
    });
  });

  it("흐리게 읽힌 칸을 알아보고, 대표가 여럿이면 누구인지 회원이 골라요", () => {
    expect(isUnsure(READING, "representative_name")).toBe(true);
    expect(isUnsure(READING, "trade_name")).toBe(false);
    const several = valuesOf({ ...READING, representatives: ["합성대표", "합성이사"] });
    expect(lacks(several, "representative_name")).toBe(true);
    // 업태·종목·법인등록번호는 비워 둘 수 있어요.
    expect(lacks(several, "item")).toBe(false);
  });
});

describe("신청", () => {
  it("가장 새것과 아직 끝나지 않은 것만 보여 줘요", () => {
    const made = (claim_id: string, state: Claim["state"]) => ({ claim_id, state }) as Claim;
    const claims = [
      made("new", "refused"),
      made("old", "refused"),
      made("waits", "waiting"),
      made("older", "joined"),
    ];
    const shown = claimsToShow(claims, []);
    expect(shown.map(({ claim_id }) => claim_id)).toEqual(["new", "waits"]);
  });

  it("국세청에 여러 번 묻는 동안 끊지 않아요", async () => {
    claims.mockResolvedValue({ state: "checking" });
    await claim({ kind: "brokerage", registration_number: "9", representative_name: "합성대표" });
    expect(claims.mock.calls[0]?.[0].timeout).toBeGreaterThan(25_000);
  });
});

describe("서류 올리기", () => {
  const sent = vi.fn();
  beforeEach(() => {
    vi.stubGlobal("fetch", async (request: Request) => {
      sent(request.url, request.headers.get("content-type"), await request.text());
      return Response.json({ document_id: "d", state: "waiting" }, { status: 201 });
    });
  });
  afterEach(() => vi.unstubAllGlobals());

  it("파일을 그대로, 갈래와 매물 id 는 주소에 실어 보내요", async () => {
    const file = new File(["%PDF"], "deed.pdf", { type: "application/pdf" });
    expect((await uploadDocument("title_deed", file, { listingId: "l-1" })).document_id).toBe("d");
    const [url, type, body] = sent.mock.calls[0] ?? [];
    expect(new URL(url).search).toBe("?kind=title_deed&listing_id=l-1");
    expect([type, body]).toEqual(["application/pdf", "%PDF"]);
  });

  it("위임장은 회원이 확인한 글의 판을 함께 보내고, 그 글은 계약의 글과 같아요", async () => {
    const file = new File(["%PDF"], "power.pdf", { type: "application/pdf" });
    sent.mockClear();
    await uploadDocument("power_of_attorney", file, { stated: true });
    const [url] = sent.mock.calls[0] ?? [];
    expect(new URL(url).search).toBe(`?kind=power_of_attorney&statement=${PAPER_STATEMENT}`);
    const contract = readFileSync("lib/api/foundation-member.generated.ts", "utf8");
    expect(contract).toContain(
      `\`${PAPER_STATEMENT}\`: "${messages.organization.paper.statement}"`,
    );
  });
});

describe("초대", () => {
  it("모르는 코드(422)는 null, 다른 실패는 그대로 던져요", async () => {
    const failed = (status: number) =>
      new HTTPError(
        new Response(null, { status }),
        new Request("https://gongzzang.invalid"),
        {} as never,
      );
    invited.mockRejectedValueOnce(failed(422));
    expect(await fetchInvitedTo("K7QM2XRD")).toBeNull();
    invited.mockRejectedValueOnce(failed(500));
    await expect(fetchInvitedTo("K7QM2XRD")).rejects.toThrow();
  });

  it("링크는 우리 주소에 코드를 붙여요", () => {
    expect(inviteLink("https://gongzzang.invalid", "K7QM2XRD")).toBe(
      "https://gongzzang.invalid/invite/K7QM2XRD",
    );
  });
});

it("날짜는 서울의 날로 읽어요", () => {
  expect(formatDay("2026-11-30T15:00:00Z")).toBe("2026년 12월 1일");
  expect(formatDay("2015-03-02")).toBe("2015년 3월 2일");
});
