// What the 의뢰 screens say about a member's request for help buying or selling.
import { formatAreaM2, formatDay, formatPriceKrw, koreaToday } from "@perfectory/korean";
import type { BadgeColor } from "@perfectory/ui";

import type { DealClosing, DealConditions, DealListingCard, DealStep, StaffDealRequest } from "@perfectory/platform/member";
import { CATEGORY_LABEL } from "./listingReview";
import type { NameOf } from "./regions";
import type { StaffNameOf } from "./staffNames";
import { noRight, refusal, type Words } from "./refusal";

export const DEAL_STATUS: Record<StaffDealRequest["status"], [label: string, color: BadgeColor]> = {
  received: ["접수됨", "yellow"],
  working: ["찾는 중", "blue"],
  settling: ["계약함", "green"],
  ended: ["끝남", "grey"],
};

/** A request to sell looks for nothing once it is taken. */
export const dealStatus = ({ side, status }: Pick<StaffDealRequest, "side" | "status">): [label: string, color: BadgeColor] =>
  side === "sell" && status === "working" ? ["맡음", "blue"] : DEAL_STATUS[status];

export const SIDE: Record<StaffDealRequest["side"], string> = { buy: "매수", sell: "매도" };

/** Where the API says only the purpose of a request: the last two are a seller's. */
export const sideOf = (purpose: StaffDealRequest["purpose"]): StaffDealRequest["side"] =>
  purpose === "plain" || purpose === "leaseback" ? "sell" : "buy";

export const PURPOSE: Record<StaffDealRequest["purpose"], string> = {
  own_use: "직접 쓸 공장이나 창고",
  rental_income: "월세 받을 공장",
  development: "개발할 땅",
  undecided: "아직 정하지 않음",
  plain: "그냥 팔기",
  leaseback: "팔고 월세로 더 쓰기",
};

export const ANSWER: Record<NonNullable<StaffDealRequest["listings"][number]["answer"]>, string> = {
  visit: "보러 가겠습니다",
  known: "이미 보고 있습니다",
  no: "안 맞습니다",
  broker: "중개를 맡겼습니다",
  direct: "직접 연락했습니다",
};

export const HANDLED_BY: Record<DealListingCard["handled_by"], [label: string, color: BadgeColor]> = {
  platform_brokerage: ["플랫폼중개법인", "blue"],
  co_broker: ["공동중개", "grey"],
  direct: ["직거래", "grey"],
};

export const END_REASON: Record<NonNullable<StaffDealRequest["end_reason"]>, string> = {
  traded: "거래됨",
  traded_elsewhere: "다른 곳에서 거래됨",
  withdrawn: "회원이 그만둠",
  unreachable: "연락 안 됨",
  consent_withdrawn: "정보를 넘기는 동의를 거둠",
  member_left: "회원이 탈퇴함",
};

/** Why a request ends before a sale; one sold ends from its own contract. */
export const CLOSING: { value: DealClosing; label: string; note?: string }[] = [
  { value: "traded_elsewhere", label: END_REASON.traded_elsewhere },
  { value: "withdrawn", label: END_REASON.withdrawn, note: "회원이 그만 찾거나 그만 팔겠다고 했습니다" },
  { value: "unreachable", label: END_REASON.unreachable, note: "서로 다른 날 세 번 전화했는데 받지 않았습니다" },
];

/** "10억~30억원", "1,000㎡부터", "20억원까지"; nothing when neither end is asked. */
function between(
  least: number | null | undefined,
  most: number | null | undefined,
  say: (value: number) => string,
): string | undefined {
  if (least != null && most != null) return least === most ? say(most) : `${say(least).replace(/(원|㎡)$/, "")}~${say(most)}`;
  if (least != null) return `${say(least)}부터`;
  return most == null ? undefined : `${say(most)}까지`;
}

/** The conditions a member gave, in words; what they left open is not there. */
export function wanted(conditions: DealConditions): {
  categories: string;
  price: string | undefined;
  land: string | undefined;
  building: string | undefined;
} {
  const c = conditions;
  return {
    categories: (c.categories ?? []).map((category) => CATEGORY_LABEL[category]).join(", ") || "공장, 창고, 토지 모두",
    price: between(c.price_min_krw, c.price_max_krw, formatPriceKrw),
    land: between(c.land_area_min_m2, c.land_area_max_m2, formatAreaM2),
    building: between(c.building_area_min_m2, c.building_area_max_m2, formatAreaM2),
  };
}

/** The regions of a request in words, or that their names are on the way. */
export function regionsText(regions: readonly string[], nameOf: NameOf): string {
  if (regions.length === 0) return "어디든";
  const names = regions.map(nameOf);
  return names.includes(undefined) ? "이름을 불러오는 중입니다" : names.join(", ");
}

/** What a buyer asked for, a row each; the member's own words are not among them. */
export function asked({ conditions, purpose }: StaffDealRequest, where: string): [string, string][] {
  const { categories, price, land, building } = wanted(conditions);
  return [
    ["쓸 일", PURPOSE[purpose]],
    ["지역", where],
    ["종류", categories],
    ["매매가", price ?? "정하지 않음"],
    ...(land ? [["토지 면적", land] satisfies [string, string]] : []),
    ...(building ? [["건물 면적", building] satisfies [string, string]] : []),
  ];
}

/** How many offices a telling reached that no earlier one had. */
export const toldOffices = ({ detail }: DealStep): number => (detail as { offices?: number }).offices ?? 0;

const INSIDE = { yes: "안에 있음", no: "밖에 있음", unknown: "모름" };

/** What a seller asked for, in words; what they left open is not there. */
export function offers({ conditions: { site, leaseback, complex }, listing }: Pick<StaffDealRequest, "conditions" | "listing">): [string, string][] {
  const category = listing?.category ?? site?.category;
  const price = listing?.price_krw ?? site?.price_krw;
  const rows: [string, string | null | undefined | false][] = [
    ["종류", category && CATEGORY_LABEL[category]],
    ["바라는 가격", price != null && formatPriceKrw(price)],
    ["바라는 보증금", leaseback?.deposit_krw != null && formatPriceKrw(leaseback.deposit_krw)],
    ["바라는 월세", leaseback?.monthly_rent_krw != null && formatPriceKrw(leaseback.monthly_rent_krw)],
    ["나갈 날", leaseback?.leave_on && formatDay(leaseback.leave_on)],
    ["산업단지", complex && INSIDE[complex.inside]],
    ["공장설립 완료신고", complex?.completed_on && formatDay(complex.completed_on)],
  ];
  return rows.filter((row): row is [string, string] => Boolean(row[1]));
}

/** Of a listing the API gives no card of. */
export const NOT_SHOWN = "지금은 볼 수 없는 매물";

/** The card of a listing a request knows of: its own, or one that was sent. */
export const listingIn = (deal: StaffDealRequest, id: string): DealListingCard | null | undefined =>
  id === deal.listing_id ? deal.listing : deal.listings.find(({ listing_id }) => listing_id === id)?.card;

/** A listing as its address and what it is: "가람시 솔안리 300 공장". */
export function cardTitle(card: DealListingCard): string {
  return `${card.address ?? "주소 모름"} ${(card.category && CATEGORY_LABEL[card.category]) || "매물"}`;
}

export const cardPrice = (card: DealListingCard): string => (card.price_krw === null ? "가격 없음" : formatPriceKrw(card.price_krw));

/** The price and the area that says most of the place: "22억 1,500만원 · 토지 1,710㎡". */
export function cardSize(card: DealListingCard): string {
  const area =
    card.land_area_m2 !== null
      ? `토지 ${formatAreaM2(card.land_area_m2)}`
      : card.building_area_m2 !== null && `건물 ${formatAreaM2(card.building_area_m2)}`;
  return [cardPrice(card), area].filter(Boolean).join(" · ");
}

/** What it lifts, heaviest first: "5t 2대, 크레인 2.8t 1대". */
export function cardHoists({ hoists }: DealListingCard): string {
  return hoists
    .map(({ lifting_type, capacity_ton, count }) =>
      [lifting_type === "crane" && "크레인", capacity_ton === null ? "하중 모름" : `${capacity_ton}t`, `${count}대`].filter(Boolean).join(" "),
    )
    .join(", ");
}

/** The days of a contract, its first and its last. */
export const runs = ({ starts_on, ends_on }: { starts_on: string; ends_on: string }): string =>
  `${formatDay(starts_on)}부터 ${formatDay(ends_on)}까지`;

/** How long a contract still runs, as Seoul counts days: "9일", or "오늘까지". */
export function daysLeft(endsOn: string, now: Date = new Date()): string {
  const days = (Date.parse(endsOn) - Date.parse(koreaToday(now))) / 86_400_000;
  if (days === 0) return "오늘까지";
  return days > 0 ? `${days}일` : "지남";
}

/** The days, as Seoul counts them, since `at`: "2일", or "오늘". */
export function waited(at: string, now: Date = new Date()): string {
  const days = (Date.parse(koreaToday(now)) - Date.parse(koreaToday(new Date(at)))) / 86_400_000;
  return days > 0 ? `${days}일` : "오늘";
}

/** Who took a step: "한지우 · 통화했습니다". */
export function stepText(step: DealStep, staffName: StaffNameOf, listing: (id: string) => string): string {
  if (step.kind === "seller_refused") return whatText(step, staffName, listing);
  const who = step.actor === "member" ? "회원" : step.actor === "system" ? "자동으로" : staffName(step.actor);
  return `${who} · ${whatText(step, staffName, listing)}`;
}

function whatText(
  step: DealStep,
  staffName: StaffNameOf,
  listing: (id: string) => string,
): string {
  const { kind, detail, actor, listing_id } = step;
  const said = detail as { to?: string; reached?: boolean; answer?: keyof typeof ANSWER; on?: string | null; reason?: keyof typeof END_REASON; starts_on?: string; ends_on?: string; settle_on?: string };
  const which = listing_id ? ` · ${listing(listing_id)}` : "";
  switch (kind) {
    case "asked":
      return "의뢰했습니다";
    case "changed":
      return "조건을 고쳤습니다";
    case "assigned":
      return said.to && said.to !== actor ? `맡은 사람이 바뀌었습니다 · ${staffName(said.to)}` : "맡았습니다";
    case "unassigned":
      return "맡은 사람이 없어졌습니다";
    case "called":
      return said.reached ? "통화했습니다" : "전화를 받지 않았습니다";
    case "sent":
      return `매물을 보냈습니다${which}`;
    case "unsent":
      return `보낸 매물을 거뒀습니다${which}`;
    case "answered":
      return `「${(said.answer && ANSWER[said.answer]) || "대답"}」${which}`;
    case "listed":
      return `맡은 곳을 매물로 올렸습니다${which}`;
    case "offices_told":
      return toldOffices(step) > 0 ? `지역 중개사무소 ${toldOffices(step)}곳에 알렸습니다` : "새로 알릴 지역 중개사무소가 없었습니다";
    case "confirmed":
      return "아직 찾고 있다고 했습니다";
    case "contracted":
      return `매수자와 중개 계약을 했습니다${said.starts_on && said.ends_on ? ` · ${runs({ starts_on: said.starts_on, ends_on: said.ends_on })}` : ""}`;
    case "sale_signed":
      return `매매 계약을 했습니다${which}${said.settle_on ? ` · 잔금 ${formatDay(said.settle_on)}` : ""}`;
    case "sale_broken":
      return "매매 계약이 깨졌습니다";
    case "next_contact":
      return said.on ? `다음에 연락할 날을 정했습니다 · ${formatDay(said.on)}` : "다음에 연락할 날을 지웠습니다";
    case "memo":
      return "메모를 남겼습니다";
    case "seller_refused":
      return `매도자가 중개법인의 연락을 그만 받기로 했습니다${which}`;
    case "agreed":
      return "다시 동의했습니다";
    case "ended":
      return `의뢰를 끝냈습니다${said.reason ? ` · ${END_REASON[said.reason]}` : ""}`;
    default:
      return "이 화면이 아직 모르는 일입니다";
  }
}

const AGREE_AGAIN: Record<NonNullable<StaffDealRequest["must_agree_again"]>, string> = {
  brokerage_changed: "의뢰를 맡는 중개법인이 바뀌어 회원이 다시 동의해야 합니다.",
  terms_changed: "중개법인에 정보를 넘기는 약관이 바뀌어 회원이 다시 동의해야 합니다.",
};

/** Why nothing may be sent for an open request now, one sentence or two for each reason; empty when it may. */
export function onHold({ status, suspended, resting, must_agree_again: again }: StaffDealRequest): string[] {
  if (status === "ended") return [];
  return [
    ...(again
      ? [`${AGREE_AGAIN[again]} 동의할 때까지 연락처와 회원의 말, 메모를 볼 수 없고 매물을 보낼 수 없습니다. 회원에게는 알림이 갑니다.`]
      : []),
    ...(resting
      ? ["아직 찾는지 물었는데 회원이 오래 답하지 않아 쉬는 의뢰입니다. 회원이 답하면 다시 이어집니다. 그때까지 연락처를 볼 수 없고 매물을 보낼 수 없습니다."]
      : []),
    ...(suspended ? ["정지된 회원입니다. 정지가 풀릴 때까지 매물을 새로 보낼 수 없습니다."] : []),
  ];
}

/** Of a listing left to us whose owner takes no word from us. */
export const DIRECT_ONLY = "매도자가 중개법인의 연락을 받지 않기로 했습니다. 매수자가 직접 연락할 수만 있습니다.";

const REASON: Record<string, string> = {
  consent_required: "회원이 다시 동의해야 합니다. 동의할 때까지 연락처를 볼 수 없고 매물을 보낼 수 없습니다.",
  request_ended: "끝났거나, 회원이 오래 답하지 않아 쉬는 의뢰입니다.",
  not_offered: "지금 나와 있지 않은 매물입니다. 내렸거나 공개 범위가 바뀌었습니다.",
  member_suspended: "정지된 회원입니다. 정지가 풀릴 때까지 할 수 없습니다.",
  not_asked: "매수자가 중개를 맡기지 않은 매물입니다.",
  direct_only: DIRECT_ONLY,
  seller_not_consented: "매도자가 번호를 알려 주는 데 동의하지 않았습니다.",
  too_many_sellers: "하루에 볼 수 있는 매도자의 연락처를 다 보았습니다. 내일 다시 보거나 채팅으로 연락하세요.",
  conversation_closed: "매도자와의 대화가 닫혀 글을 보낼 수 없습니다.",
  already_entrusted: "다른 의뢰가 이미 파는 매물입니다.",
  wrong_stage: "지금 단계에서는 적을 수 없습니다. 의뢰를 맡았는지, 매매 계약을 적었는지 확인하세요.",
  called_too_few: "서로 다른 날 세 번 전화한 기록이 있어야 이 이유로 끝낼 수 있습니다.",
  no_such_listing: "없는 매물입니다.",
  version_changed: "그 사이에 의뢰가 바뀌었습니다. 바뀐 내용을 확인한 뒤 다시 누르세요.",
};

/** What the listing service refuses an act on a listing for: the version is the listing's, not the request's. */
export const LISTING_REASON: Record<string, string> = {
  version_changed: "그 사이에 매물이 바뀌었습니다. 바뀐 내용을 확인한 뒤 다시 누르세요.",
  not_published: "공개된 적이 없거나 끝낸 매물입니다. 매도자가 매물을 공개한 뒤에 맡을 수 있습니다.",
  in_review: "직원이 이 매물을 검토하고 있습니다. 검토가 끝나면 맡을 수 있습니다.",
  being_changed: "매도자가 고치던 내용이 남아 있습니다. 마저 저장하거나 지워 달라고 하세요.",
  sent_back: "직원이 돌려보낸 매물입니다. 매도자가 고칠 곳을 고친 뒤에 맡을 수 있습니다.",
  request_ended: "끝났거나 회원이 다시 동의해야 하는 의뢰입니다.",
  not_the_sellers: "의뢰한 회원이 지금 이 매물을 담당하지 않습니다. 매물의 담당이 바뀌었는지 회원에게 확인하세요.",
  bad_contract: "시작하는 날은 오늘이나 그 전, 끝나는 날은 오늘이나 그 뒤여야 합니다.",
};

/** What a refused look or act on a request means to staff; `here` says it for one act where the common words mislead. */
export const dealRefusal = (error: Error, here: Words = {}): string =>
  refusal(error, {
    ...REASON,
    403: "의뢰 담당만 할 수 있습니다. 관리자에게 권한을 받아 주세요.",
    404: "없는 의뢰입니다.",
    422: "적은 글이 너무 길거나 날짜가 맞지 않습니다.",
    ...here,
  });

/** What a refused look at the requests means to staff: more than those who act on them may look. */
export const dealUnread = (error: Error): string => dealRefusal(error, { 403: noRight("의뢰를 볼") });
