/** 대화와 의뢰의 시험이 같이 쓰는, 지어낸 중개법인과 의뢰. */

import type {
  DealLead,
  DealNotice,
  DealRequest,
  DealRequestDetail,
  SeenBy,
} from "@perfectory/platform/member";
import { PNU } from "./selling";

const STAFF: SeenBy = { code: "staff", text: "담당자와 관리자만 봐요", note: null };

const wordsAt = (fee: number): DealNotice["words"] => {
  const terms = {
    fee: `거래가 되면 매매가의 ${fee}%를 내요`,
    what: "거래가 안 되면 내지 않아요.",
    points: [{ code: "direct_is_free" as const, text: "직접 연락하면 수수료가 없어요" }],
    line: `거래가 되면 매매가의 ${fee}%`,
    seen_by: [STAFF],
  };
  return {
    buy: terms,
    sell: terms,
    one: terms,
    direct_fee: "수수료 없음",
    entrust_fee: `사는 분만 매매가의 ${fee}%`,
    sell_fee: `거래가 되면 매매가의 ${fee}%`,
  };
};

/** 요율이 `fee` 인 판. */
export const noticeAt = (fee: number, version: number): DealNotice => ({
  brokerage: {
    name: "합성 중개법인",
    representative_name: "가대표",
    registration_number: "99999-2026-00001",
    address: "가람시 다다동 1",
    phone: "02-000-0000",
  },
  direct_only: false,
  fee_percent: fee,
  version,
  words: wordsAt(fee),
});
export const NOTICE = noticeAt(0.9, 7);

export const dealOf = (request: Partial<DealRequest> = {}): DealRequest => ({
  request_id: "r1",
  side: "buy",
  status: "working",
  purpose: "own_use",
  conditions: {
    regions: ["99999"],
    categories: ["factory"],
    price_min_krw: 1_000_000_000,
    price_max_krw: 3_000_000_000,
  },
  conversation_id: "c-deal",
  listing_id: null,
  created_at: "2026-12-21T01:00:00Z",
  asked_at: null,
  resting: false,
  contract: null,
  ended_at: null,
  end_reason: null,
  must_agree_again: null,
  new_listings: 0,
  offices_told: 0,
  fee_percent: 0.9,
  version: 2,
  ...request,
});

export const detailOf = (
  request: Partial<DealRequest> = {},
  listings: DealRequestDetail["listings"] = [],
): DealRequestDetail => ({
  request: dealOf(request),
  listings,
  note: null,
  seen_by: [STAFF],
  agreements: [],
});

export const sentListing = (
  listing_id: string,
  changes: Partial<DealRequestDetail["listings"][number]> = {},
): DealRequestDetail["listings"][number] => ({
  listing_id,
  answer: null,
  answered_at: null,
  by_member: false,
  direct_only: false,
  new: false,
  sent_at: "2026-12-22T01:00:00Z",
  card: {
    address: "가람시 다다동 12-3",
    category: "factory",
    handled_by: "co_broker",
    hoists: [],
    land_area_m2: 1000,
    building_area_m2: 500,
    not_public: false,
    photo: null,
    price_krw: 2_000_000_000,
  },
  ...changes,
});

export const leadOf = (lead: Partial<DealLead> = {}): DealLead => ({
  lead_id: "l1",
  conditions: dealOf().conditions,
  purpose: "own_use",
  ended: false,
  new: false,
  told_at: "2026-12-21T01:00:00Z",
  proposals: [],
  ...lead,
});

/** 조건에 맞는 땅의 지역 번호. */
export const REGION = PNU.slice(0, 5);
