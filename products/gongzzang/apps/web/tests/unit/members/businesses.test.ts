import { beforeEach, describe, expect, it, vi } from "vitest";

const post = vi.fn();
const upload = vi.fn();
const document = vi.fn();
vi.mock("@/lib/api/api-proxy-client.generated", () => ({
  apiProxyClient: {
    businessClaim: { postJson: (...args: unknown[]) => post(...args) },
    businessCertificate: { postJson: (...args: unknown[]) => upload(...args) },
    businessDocument: { postJson: (...args: unknown[]) => document(...args) },
  },
}));

import {
  claimBusiness,
  formatBusinessNo,
  uploadBusinessCertificate,
  uploadBusinessDocument,
} from "@/lib/members/businesses";

describe("사업자 인증", () => {
  beforeEach(() => post.mockReset());

  it("사업자번호는 숫자만, 상호·주소는 앞뒤 공백만 빼고 보내고 신청을 읽어요", async () => {
    const claim = {
      claim_id: "c",
      business_no: "9999900001",
      trade_name: "합성 상회",
      state: "checking",
      claimed_at: "2026-12-21T00:00:00Z",
      decided_at: null,
    };
    post.mockResolvedValue(claim);
    const certificate = {
      businessNo: " 999-99-00001 ",
      startDate: "2020-01-01",
      tradeName: " 합성 상회 ",
      address: " 예시도 예시시 예시로 99, 3층 301호 ",
      representativeName: " 합성 대표 ",
      mainSector: " 도매 및 소매업 ",
      mainItem: "",
      corpNo: " 110111-1234567 ",
      certificateId: "k",
    };
    expect(await claimBusiness(certificate)).toEqual(claim);
    expect(post).toHaveBeenCalledWith({
      json: {
        business_no: "9999900001",
        start_date: "2020-01-01",
        trade_name: "합성 상회",
        address: "예시도 예시시 예시로 99, 3층 301호",
        main_sector: "도매 및 소매업",
        main_item: "",
        representative_name: "합성 대표",
        corp_no: "110111-1234567",
        certificate_id: "k",
      },
    });
  });

  it("회사 담당자는 서류 id 를 함께 보내요", async () => {
    const claim = {
      claim_id: "c",
      business_no: "9999900001",
      trade_name: "합성 상회",
      state: "delegated",
      claimed_at: "2026-12-21T00:00:00Z",
      decided_at: null,
    };
    post.mockResolvedValue(claim);
    const certificate = {
      businessNo: "9999900001",
      startDate: "2020-01-01",
      tradeName: "합성 상회",
      address: "예시도 예시시 예시로 99",
      representativeName: "합성 대표",
      mainSector: "",
      mainItem: "",
    };
    const agent = { powerOfAttorney: "p", sealCertificate: "s" };
    expect(await claimBusiness(certificate, agent)).toEqual(claim);
    expect(post.mock.calls[0]?.[0].json.agent).toEqual({
      power_of_attorney: "p",
      seal_certificate: "s",
    });
  });

  it("이미 대표인 사업자는 그 소속으로 읽어요", async () => {
    const membership = {
      business_id: "b",
      business_no: "9999900001",
      verified_by: "nts",
      since: "2026-12-20T00:00:00Z",
    };
    post.mockResolvedValue(membership);
    const certificate = {
      businessNo: "9999900001",
      startDate: "2020-01-01",
      tradeName: "가",
      address: "나",
      representativeName: "다",
      mainSector: "",
      mainItem: "",
    };
    expect(await claimBusiness(certificate)).toEqual(membership);
  });

  it("사업자번호를 000-00-00000 으로 보여 줘요", () => {
    expect(formatBusinessNo("9999900001")).toBe("999-99-00001");
    expect(formatBusinessNo("123")).toBe("123");
  });
});

describe("사업자등록증 읽기", () => {
  beforeEach(() => upload.mockReset());

  it("PDF 는 그대로 base64 로 보내고 읽은 값을 돌려줘요", async () => {
    const reading = {
      certificate_id: "r",
      business_no: "9999900001",
      unread_reason: null,
      trade_name: "합성 상회",
      corp_no: null,
      start_date: "2020-01-01",
      address: "예시도 예시시 예시로 99",
      sectors: ["제조업"],
      items: ["금속가공"],
      unsure: ["trade_name"],
    };
    upload.mockResolvedValue(reading);
    const file = new File([new Uint8Array([37, 80, 68, 70])], "c.pdf", { type: "application/pdf" });
    expect(await uploadBusinessCertificate(file)).toEqual(reading);
    expect(upload).toHaveBeenCalledWith({
      json: { media_type: "application/pdf", photo: "JVBERg==" },
    });
  });
});

describe("회사 담당자 서류", () => {
  beforeEach(() => document.mockReset());

  it("종류와 함께 base64 로 보내고 서류 id 를 돌려줘요", async () => {
    document.mockResolvedValue({ document_id: "d", kind: "seal_certificate" });
    const file = new File([new Uint8Array([37, 80, 68, 70])], "s.pdf", { type: "application/pdf" });
    expect(await uploadBusinessDocument("seal_certificate", file)).toBe("d");
    expect(document).toHaveBeenCalledWith({
      json: { kind: "seal_certificate", media_type: "application/pdf", photo: "JVBERg==" },
    });
  });

  it("직거래 매물의 등기부는 그 매물 id 를 함께 보내요", async () => {
    document.mockResolvedValue({ document_id: "d", kind: "title_deed" });
    const file = new File([new Uint8Array([37, 80, 68, 70])], "deed.pdf", {
      type: "application/pdf",
    });
    expect(await uploadBusinessDocument("title_deed", file, "l-1")).toBe("d");
    expect(document).toHaveBeenCalledWith({
      json: {
        kind: "title_deed",
        listing_id: "l-1",
        media_type: "application/pdf",
        photo: "JVBERg==",
      },
    });
  });
});
