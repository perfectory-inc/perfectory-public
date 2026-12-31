import { readFileSync } from "node:fs";
import type { CertificateReading, Claim } from "@perfectory/platform/member";
import { describe, expect, it } from "vitest";
import {
  businessClaimOf,
  claimsToShow,
  formatDay,
  inviteLink,
  isUnsure,
  lacks,
  PAPER_STATEMENT,
  valuesOf,
} from "@/lib/data/business";
import messages from "@/lib/i18n/messages/organization.ko.json";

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
});

it("서류를 낼 때 확인하는 글은 계약의 글과 같아요", () => {
  const contract = readFileSync(
    "../../../../platforms/foundation-platform/generated/openapi/member.v1.json",
    "utf8",
  );
  const said = JSON.stringify(`\`${PAPER_STATEMENT}\`: "${messages.organization.paper.statement}"`);
  expect(contract).toContain(said.slice(1, -1));
});

describe("초대", () => {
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
