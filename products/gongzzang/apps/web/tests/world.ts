/**
 * 화면이 묻는 모든 것에 답하는, 지어낸 세상. 어느 화면이든 그대로 세워 볼 수 있어요. 화면이 새로 묻는 것이 생기면 그 답을
 * 여기에 적어요.
 */

import type {
  ComplexListingCount,
  Listing,
  ListingCount,
  ListingPage,
  ListingState,
  ListingsInCharge,
  ListingView,
  PostingRestriction,
} from "@perfectory/platform/listing";
import type {
  Alias,
  BrokerageContact,
  BrokerageNotice,
  Colleague,
  Consent,
  ConsentAction,
  ConsentTerms,
  Conversation,
  ConversationMessages,
  DealNoticeNow,
  DealRequest,
  Duty,
  Interest,
  Invite,
  InvitedTo,
  Member,
  MyDocument,
  Notification,
  OrganizationMember,
  SavedReplies,
  UnreadNotifications,
} from "@perfectory/platform/member";
import type { components } from "@/lib/api/foundation-data.generated";
import { dealOf, detailOf, leadOf, NOTICE, REGION, sentListing } from "./deals";
import { documentOf } from "./documents";
import { edgeRegions } from "./regions";
import { ADDRESS, building, canOf, factsOf, LOT, membership, PNU, register, unit } from "./selling";

type Data = components["schemas"];

/** 소속이 없는 회원, 사업자, 중개사무소의 대표. */
export type Who = "guest" | "business" | "office";

/** 지어낸 매물의 번호. */
export const listingId = (n: number) => `00000000-0000-7000-8000-${String(n).padStart(12, "0")}`;
export const COMPLEX = "7df3859c-1e0a-51fa-8b7d-9a1c2e3f4a5b";
export const BUILDING = building("99999-1", 100);
const UNIT = unit(101, 1);
/** 법원과 온비드에서 파는 것 하나씩의 번호. */
export const COURT = "2026-1";
export const ONBID = "2026-2";
const AT = "2026-12-24T01:00:00Z";
/** 아직 오지 않은 때. */
const LATER = "2099-01-13T01:00:00Z";

const OFFERED_WHOLE: Pick<Listing, "parcels" | "spaces"> = {
  parcels: [{ pnu: PNU, place_id: "p_0012" }],
  spaces: [{ pnu: PNU, building_register_key: "99999-1" }],
};
const listing = (
  n: number,
  own: Partial<Listing> = {},
  state: Partial<ListingState> = {},
): ListingView => ({
  listing: {
    listing_id: listingId(n),
    version: 3,
    updated_at: AT,
    published_at: AT,
    category: "factory",
    deal_type: "sale",
    scope: "all",
    sale_price_krw: 2_000_000_000 + n,
    price_negotiable: false,
    transaction_method: "direct",
    visibility: "public",
    ...OFFERED_WHOLE,
    photos: [],
    ...own,
  },
  state: {
    publication: "published",
    published_version: 3,
    revision: "none",
    hidden: null,
    closed_reason: null,
    rejection_reason: null,
    removed: null,
    to_mend: [],
    missing: [],
    organization_id: null,
    organization_kind: null,
    owner_member_id: "m",
    can_edit: true,
    co_brokerage: false,
    contract: null,
    asked_at: null,
    needs_answer: false,
    ...state,
  },
  address: `${ADDRESS}${n}`,
  area: { land_m2: 330.5, floor_m2: 100, main: "land" },
  building: { built_year: 2001, floor: null, name: null },
  enclosing_complex_id: COMPLEX,
  enclosing_complex_name: "가상산업단지",
  industries: [],
  organization_id: null,
  photos: { items: [], expires_at: LATER },
  point: [127.123, 36.123],
  unit_price: null,
  zone_name: "일반공업지역",
  ...factsOf({ ...OFFERED_WHOLE, ...own }),
});

/** 올린 쪽이 보는 매물. 사무소의 것은 사무소의 다른 분이 맡았고, 하나는 아직 내놓은 것인지 답을 기다려요. */
const mine = (n: number, who: Who): ListingView =>
  who === "office"
    ? listing(
        n,
        { transaction_method: "brokerage" },
        {
          organization_id: "brokerage",
          organization_kind: "brokerage",
          owner_member_id: "x",
          ...(n === 2 && { needs_answer: true, asked_at: AT }),
        },
      )
    : listing(n);

const PARCELS = [PNU, LOT].map((pnu) => ({ pnu, place_id: `p_${pnu.slice(11, 15)}` }));
/** 중개사무소가 올린 공장 말고: 회원이 직접 파는 필지 둘의 토지, 건물을 적지 않은 창고, 호실 하나. */
const OTHERS: Readonly<Record<number, Partial<Listing>>> = {
  3: { category: "land", transaction_method: "direct", parcels: PARCELS, spaces: [] },
  4: { category: "warehouse", parcels: PARCELS, spaces: [] },
  5: { scope: "part", spaces: [{ pnu: PNU, unit_id: UNIT.id }] },
};
/** 누구나 보는 매물. 중개사무소가 올렸으면 그 사무소가 어디인지 함께 말해요. */
const shown = (n: number): ListingView => {
  const { state: _, ...view } = listing(n, { transaction_method: "brokerage", ...OTHERS[n] });
  return { ...view, organization_id: OTHERS[n]?.transaction_method === "direct" ? null : "other" };
};

export const talk = (n: number): Conversation => ({
  conversation_id: `c${n}`,
  for_a_buyer: false,
  last_message: {
    mine: false,
    photos: 0,
    unsent: false,
    visit: null,
    listing: false,
    sent_at: AT,
    text: `합성: 아직 있어요 ${n}`,
  },
  listing: {
    listing_id: listingId(n),
    address: `가람시 다다동 ${n}`,
    category: "factory",
    photo: null,
    published: true,
  },
  mine_to_open: false,
  other: { kind: "brokerage", name: `합성 중개 ${n}`, changed_at: null, changed_to: null },
  visit: null,
  read_only: false,
  request: null,
  state: "open",
  unread: 0,
});

const messages: ConversationMessages = {
  messages: [
    {
      number: 1,
      text: "합성: 아직 있어요",
      mine: false,
      by_me: false,
      idempotency_key: null,
      author: null,
      photos: [],
      unsent: false,
      unsend_until: null,
      visit: null,
      listing: null,
      reply_to: null,
      sent_at: AT,
    },
  ],
  visits: [],
  more: false,
  mine_to_open: false,
  other_read: 0,
  read_only: false,
  state: "open",
  unsent: [],
};

const terms = (terms_id: string, kind: ConsentTerms["kind"], title: string): ConsentTerms => ({
  terms_id,
  kind,
  title,
  body: "합성 전문",
  effective_from: "2026-12-01",
  major: false,
  recipients: [],
  refusal_right: "합성: 고르지 않아도 돼요",
  refusal_consequence: "합성: 그대로 올라가요",
});
const REQUIRED = terms("t1", "terms_of_service", "합성 이용약관");
const OFFERED = terms("t2", "marketing", "합성 새 소식 받기");
const consent = (action: string, required: ConsentTerms[]): ConsentAction => ({
  action,
  published: true,
  identity_ready: true,
  required,
  offered: [OFFERED],
});

/**
 * 끝난 의뢰와, 맡긴 매물과, 찾는 중인 의뢰. 찾는 중인 것은 의뢰의 목록에 없어요: 있으면 새로 의뢰하는 화면이 그것을
 * 열어요.
 */
const DEALS: Readonly<Record<string, Partial<DealRequest>>> = {
  r1: { status: "ended" },
  r2: { side: "sell", listing_id: listingId(2), conditions: {} },
  r3: {},
};
const deal = (request_id: string) => ({ request_id, ...DEALS[request_id] });
/** 모두에게 보이지 않는 매물도 하나 받았어요. */
const { card, ...sent } = sentListing(listingId(2));
const SENT = [sentListing(listingId(1)), { ...sent, card: card && { ...card, not_public: true } }];

const PEOPLE = [
  ["m", "가대표", "representative"],
  ["x", "나중개", "broker"],
] as const;
const can = (role: string) => [...canOf("brokerage", role)] as Duty[];

const news = (n: number, one: Pick<Notification, "kind" | "target_kind" | "target_id">) => ({
  notification_id: `n${n}`,
  detail: null,
  read_at: null,
  created_at: AT,
  ...one,
});

interface Asked {
  readonly query: URLSearchParams;
  readonly who: Who;
  /** 주소의 `*` 자리에 있던 것. */
  readonly id: string;
}
type Answer = (asked: Asked) => unknown;
/** 한 쪽씩 읽는 목록: 첫 쪽에 하나, 다음 쪽에 하나. */
const paged =
  <One>(one: (n: number, asked: Asked) => One) =>
  (asked: Asked): { items: One[]; next_page_token: string | null } =>
    asked.query.has("page_token")
      ? { items: [one(2, asked)], next_page_token: null }
      : { items: [one(1, asked)], next_page_token: "2" };

const MEMBER: Readonly<Record<string, Answer>> = {
  "/me": (): Member => ({
    member_id: "m",
    kind: "person",
    joined_at: AT,
    contact: {
      contact_id: "k",
      member_id: "m",
      name: "합성 사람",
      email: null,
      phone: "01000000000",
    },
  }),
  // 사진은 열리는데 글을 못 읽은 등록증.
  "/me/documents/*": ({ id }): MyDocument => ({
    document_id: id,
    kind: "business_certificate",
    state: "failed",
    certificate: null,
    reason: "no_text",
    recorded_at: AT,
  }),
  "/me/memberships": ({ who }) =>
    who === "guest" ? [] : [membership(who === "office" ? "brokerage" : "business")],
  "/me/claims": () => [],
  "/me/alias": (): Alias => ({ name: "조용한 공장", of_business: false }),
  "/me/brokerage-contact": (): BrokerageContact => ({ brokerage: "합성 중개법인", refused: false }),
  "/me/notifications": (): Notification[] => [
    news(1, { kind: "listing_approved", target_kind: "listing", target_id: listingId(1) }),
    news(2, { kind: "deal_listing_sent", target_kind: "deal_request", target_id: "r1" }),
  ],
  "/me/notifications/unread": (): UnreadNotifications => ({ count: 7, contacts: 5, deal_leads: 3 }),
  "/me/interests": ({ query }): Interest[] =>
    query.get("target_kind") === "listing"
      ? [1, 2].map((n) => ({ target_kind: "listing", target_id: listingId(n), since: AT }))
      : [{ target_kind: "industrial_complex", target_id: COMPLEX, since: AT }],
  "/me/conversations": (asked) =>
    asked.query.has("listing_id")
      ? { items: [], next_page_token: null }
      : paged((n) => talk(n))(asked),
  "/me/conversations/*": ({ id }) => talk(Number(id.slice(1))),
  "/me/conversations/*/messages": () => messages,
  "/me/conversations/*/messages/search": () => ({ messages: messages.messages, more: false }),
  "/me/saved-replies": (): SavedReplies => ({ texts: ["합성: 네, 아직 있어요"] }),
  "/me/deal-requests": paged((n) => dealOf(deal(`r${n}`))),
  "/me/deal-requests/*": ({ id }) => detailOf(deal(id), id === "r2" ? [] : SENT),
  "/me/consents": (): Consent[] => [
    { terms_id: "t1", kind: "terms_of_service", given: true, at: AT },
  ],
  "/me/consents/actions/*": ({ id }) => consent(id, []),
  "/terms": () => [REQUIRED, OFFERED],
  "/terms/actions/*": ({ id }) => consent(id, [REQUIRED]),
  "/deal-notice": (): DealNoticeNow => ({ notice: NOTICE }),
  "/organizations/*/notice": (): BrokerageNotice => ({
    name: "합성 중개",
    registration_number: "99999-2026-00001",
    representative_name: "가대표",
    address: "가람시 다다동 1",
    phone: "02-000-0000",
  }),
  "/organizations/*/members": (): OrganizationMember[] =>
    PEOPLE.map(([member_id, name, role]) => ({
      member_id,
      name,
      role,
      contact_hint: null,
      joined_at: AT,
      may_be: [{ role, can: can(role) }],
      roster: null,
    })),
  "/organizations/*/colleagues": (): Colleague[] =>
    PEOPLE.map(([member_id, name, role]) => ({ member_id, name, role, can: can(role) })),
  "/organizations/*/invite": (): Invite => ({ code: "K7QM2XRD", made_at: AT, expires_at: LATER }),
  "/organizations/*/deal-leads": paged((n) => leadOf({ lead_id: `l${n}` })),
  "/organizations/*/activity-areas": () => ({ areas: [REGION, "99888"], version: 1 }),
  "/invites/*": (): InvitedTo => ({ name: "합성 중개", organization_id: "brokerage" }),
};

const COUNT: ListingCount = { count: 2, more: false, locked_count: 1 };
const LISTING: Readonly<Record<string, Answer>> = {
  "/listings": (asked): ListingPage => ({
    ...paged((n, { query, who }) => (query.has("view") ? mine(n, who) : shown(n)))(asked),
    count: ["view", "pnu", "page_token"].some((one) => asked.query.has(one)) ? null : COUNT,
  }),
  "/listings/complex-counts": (): ComplexListingCount[] => [
    { enclosing_complex_id: COMPLEX, count: 3 },
  ],
  "/listings/*": ({ id, query, who }) => {
    const n = Number(id.slice(-2));
    return query.has("view") ? mine(n, who) : shown(n);
  },
  "/organizations/*/listing-counts": (): ListingsInCharge[] => [
    { member_id: "m", count: 2 },
    { member_id: "x", count: 1 },
  ],
  "/organizations/*/posting-restriction": (): PostingRestriction => ({
    restricted_until: null,
    reasons: [],
    told: [],
  }),
};

const place = (pnu: string): Data["Place"] => ({
  place_id: `p_${pnu.slice(11, 15)}`,
  current_code: pnu,
  enclosing_complex_id: COMPLEX,
  history: [],
  lat: 36.123,
  lon: 127.123,
  scope: "parcel",
  status: "active",
  unit: "parcel",
});
const priced = { basis: "land" as const, deal_count: 1, median_10k_krw_per_m2: 100 };
const TOWN = PNU.slice(0, 10);
const year = {
  year: 2026,
  deal_count: 1,
  unit_price: priced,
  whole_price: priced,
  whole_price_by_building: priced,
};

const DATA: Readonly<Record<string, Answer>> = {
  "/places:lookup": ({ query }) => place(query.get("pnu") ?? ""),
  "/places/*": () => place(PNU),
  "/places/*/building-sites": (): Data["BuildingSites"] => ({
    pnu: PNU,
    place_id: "p_0012",
    area_m2: 330.5,
    sites: [
      {
        lots: [{ pnu: LOT, place_id: "p_0013", role: "attached", state: "live", area_m2: 1000 }],
        land_area_m2: 1330.5,
      },
    ],
  }),
  "/places/*/nearby": (): Data["Nearby"] => ({
    located: true,
    nearest: [{ kind: "subway_station", name: "합성역", detail: "합성선", distance_m: 850 }],
    stores: [{ reach_m: 500, count: 42 }],
    highway_access_points: {
      total: 1,
      records: [{ route_name: "합성선", facility_name: "합성IC" }],
    },
  }),
  "/deals": ({ query }): Data["DealsResponse"] => ({
    as_of: "2026-12-01",
    kind: (query.get("kind") ?? "land") as Data["DealKind"],
    regions: [{ chosen_by: "request", legal_dong_code: TOWN, name: "다다동", full_name: "다다동" }],
    regions_partial: false,
    years: [year],
    // 용도지역을 말하지 않고 물은 토지는 모두 섞은 답이에요.
    zone: (query.get("zone") ??
      (query.has("land_use") ? "industrial" : null)) as Data["DealsResponse"]["zone"],
    zones: {
      from: "2026-01-01",
      to: "2026-12-31",
      groups: [{ zone: "industrial", deal_count: 1, unit_price: priced, whole_price: priced }],
    },
    deals: [
      {
        deal_amount_10k_krw: 50_000,
        deal_date: "2026-11-03",
        legal_dong_code: TOWN,
        land_area_m2: 500,
        price_10k_krw_per_m2: 100,
        price_basis: "land",
        sold: "whole",
        land_use: "일반공업지역",
      },
    ],
  }),
  "/deals/regions": ({ query }): Data["DealRegionsResponse"] => ({
    from: "2025-12-01",
    to: "2026-12-01",
    kind: (query.get("kind") ?? "land") as Data["DealKind"],
    level: (query.get("level") ?? "legal_dong") as Data["DealRegionLevel"],
    regions: [
      {
        code: TOWN.slice(0, 8),
        name: "다다동",
        lat: 36.123,
        lon: 127.123,
        deal_count: 1,
        placed_deal_count: 1,
        unit_price: priced,
        whole_price: priced,
        whole_price_by_building: priced,
        zone: "industrial",
      },
    ],
  }),
  "/buildings/by-pnu/*": () => register([{ ...BUILDING, units: [UNIT, unit(201, 2)] }]),
  "/unit-prices/by-pnu/*/*": () =>
    documentOf("unit_price_by_pnu", { building_id: BUILDING.id, id: UNIT.id }),
  "/parcels/by-pnu/*": () => documentOf("parcel_by_pnu_profile"),
  "/parcels/ownership/by-pnu/*": () => documentOf("parcel_ownership_by_pnu"),
  // 이 땅의 거래로 정해진 공장 하나.
  "/parcels/real-transaction/by-pnu/*": () =>
    documentOf("parcel_real_transaction_by_pnu", {
      dataset_slug: "real_transaction_industrial_trade",
      cancelled: false,
      transactions_omitted: 0,
    }),
  // 끝난 물건은 화면이 빼요.
  "/parcels/court-auction/by-pnu/*": () =>
    documentOf("parcel_court_auction_by_pnu", { case_no: COURT, sale_results: [] }),
  "/parcels/public-auction/by-pnu/*": () =>
    documentOf("parcel_public_auction_by_pnu", { cltr_mng_no: ONBID, bid_ends_at: LATER }),
  "/parcels/*/by-pnu/*": ({ id }) => documentOf(`parcel_${id.replaceAll("-", "_")}_by_pnu`),
  "/industrial-complexes/index/current.json": () =>
    documentOf("industrial_complex_index", {
      complex_id: COMPLEX,
      official_area_sqm: "3000000",
      profile_object_key: "serving/industrial_complex/profile.json",
    }),
  "/industrial-complexes/profile.json": () =>
    documentOf("industrial_complex_gold_profile", {
      complex_id: COMPLEX,
      official_area_sqm: "3000000",
    }),
};

const ANSWERS = Object.entries({ ...MEMBER, ...LISTING, ...DATA }).map(
  ([at, answer]) =>
    [new RegExp(`^${at.replaceAll(".", "\\.").replaceAll("*", "([^/]+)")}$`), answer] as const,
);

/** `address` 에 물은 것의 답. 이 세상에 없는 물음이면 `null`. */
export async function worldAnswer(address: string, who: Who): Promise<Response | null> {
  const { pathname, searchParams: query } = new URL(address, "http://x");
  const at = pathname.replace("/api/platform", "").replace(/^\/v1/, "");
  if (at.startsWith("/regions")) return Response.json(await edgeRegions("", address));
  for (const [is, answer] of ANSWERS) {
    const found = is.exec(at);
    if (found) return Response.json(answer({ query, who, id: found[1] ?? "" }));
  }
  return null;
}
