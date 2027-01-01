/** 「팔기」 시험이 같이 쓰는, 지어낸 땅과 건축물대장과 매물. */

import type { MyListing } from "@/lib/listings/mutations";
import type { Listing, ListingCard } from "@/lib/listings/platform";
import { isPart, isUnit } from "@/lib/listings/schema";
// 화면이 나중에 받는 판들: 바쁜 기계에서 받는 시간이 시험의 기다림을 넘지 않게 미리 받아요.
import "@/screens/sell/address-step";
import "@/screens/sell/advertised-step";
import "@/screens/sell/check-step";
import "@/screens/sell/edit-step";
import "@/screens/sell/facility-step";
import "@/screens/sell/hand-over";
import "@/screens/sell/manage";
import "@/screens/sell/papers";
import "@/screens/sell/part-step";
import "@/screens/sell/photo-step";

export const PNU = "9999900101100120003";
export const LOT = "9999900101100130000";
export const ADDRESS = "가상도 가상시 가상동 12-3";

export const unit = (ho: number, floor_number: number) => ({
  id: `00000000-0000-8000-8000-000000000${ho}`,
  parcel_id: "00000000-0000-8000-8000-000000000009",
  building_id: null,
  building_name: "가상센터",
  dong_name: "",
  ho_name: String(ho),
  ho_number: ho,
  floor_kind: "above_ground",
  floor_number,
  exclusive_area_m2: 84,
  usage_name: "공장",
  structure_name: "",
});

/** 층 하나의 줄들. 대장은 쓰임마다 한 줄이라 한 층이 여러 줄일 수 있어요. */
const floor = (floor_kind: string, floor_number: number, uses = 1) =>
  Array.from({ length: uses }, (_, use) => ({
    floor_row_id: `${floor_kind}:${floor_number}:${use}`,
    floor_kind,
    floor_number,
    floor_index: floor_number,
  }));

export const building = (register_pk: string, floor_area_m2: number) => ({
  id: `00000000-0000-8000-8000-00000000000${register_pk.at(-1)}`,
  parcel_id: "00000000-0000-8000-8000-000000000009",
  register_pk,
  purpose_code: "17000",
  structure_code: null,
  purpose_name: "공장",
  floor_area_m2,
  stories: 2,
  below_ground_floors: 0,
  has_rooftop: false,
  rooftop_usage: [],
  built_year: 2001,
  floors: [...floor("above_ground", 2), ...floor("above_ground", 1, 2), ...floor("basement", 1)],
  units: [],
});

export const register = (buildings: unknown[], unlinked_units: unknown[] = []) => ({
  schema_version: "foundation-platform.building_by_pnu_profile.v4",
  pnu: PNU,
  source: { table: "gold.building_panel", iceberg_snapshot_id: "1" },
  buildings,
  unlinked_units,
});

/** 주소를 찾고 읽는 답들. `buildings` 는 대장의 답, `sites` 는 건물이 함께 서 있는 땅이에요. */
export function landAnswer(
  call: string,
  buildings: () => Response = () => Response.json(register([building("99999-1", 100)])),
  sites: readonly object[] = [],
): Response | undefined {
  if (call.includes("/v1/buildings/by-pnu/")) return buildings();
  if (call.includes("/building-sites")) {
    return Response.json({ pnu: PNU, place_id: "p_0012", area_m2: 330.5, sites });
  }
  // 장소 번호는 본번에서 지어요(`p_0012`).
  const asked = /\/v1\/places:lookup\?pnu=(\d{19})/.exec(call)?.[1];
  if (asked) return Response.json({ place_id: `p_${asked.slice(11, 15)}`, history: [] });
  if (call.includes("/v1/search")) {
    return Response.json({
      lots: [{ pnu: PNU, place_id: "p1", label: "가상로 1", matched: "exact" }],
      ended_lots: [],
      groups: [
        {
          kind: "region",
          hits: [
            { name_id: "r:1", name: "가상동", display_name: "가상동", lat: 36.123, lon: 127.123 },
          ],
        },
      ],
    });
  }
  if (call.includes("/v1/regions:lookup")) {
    return Response.json({
      found: [{ asked: "9999900101", region: { full_name: "가상도 가상시 가상동" } }],
    });
  }
  const pnu = /\/v1\/parcels\/by-pnu\/(\d{19})/.exec(call)?.[1];
  if (pnu) {
    return Response.json({
      schema_version: "1",
      pnu,
      characteristics: { area_m2: 330.5, land_category: "공장용지" },
    });
  }
  return undefined;
}

/** 서비스가 매물에 적힌 것에서 읽어 함께 말하는 칸들. 호실의 이름은 대장의 것이라 시험이 따로 줘요. */
export function factsOf({ parcels, spaces = [], photos }: Partial<Listing>) {
  const kind = spaces.every(isUnit) ? "unit" : spaces.some(isPart) ? "part" : "building";
  return {
    pnu: parcels?.[0]?.pnu ?? null,
    offered: spaces.length > 0 ? { kind, count: spaces.length, name: null } : null,
    excerpt: null,
    photo: photos?.[0] ?? null,
    violation_on_register: spaces.some((space) => space.violation_on_register),
  } satisfies Partial<ListingCard>;
}

/** 내 매물 하나. 토지의 매매라 건축물대장을 읽지 않아요. */
export const held = (
  listing: object = {},
  state: object = {},
  view: Partial<MyListing> = {},
): MyListing =>
  ({
    listing: {
      listing_id: "one",
      version: 3,
      category: "land",
      deal_type: "sale",
      scope: "all",
      sale_price_krw: 480_000_000,
      price_negotiable: false,
      transaction_method: "direct",
      visibility: "public",
      description: { type: "doc", content: [] },
      parcels: [{ pnu: PNU }],
      spaces: [],
      ...listing,
    },
    state: {
      publication: "unpublished",
      revision: "draft",
      hidden: null,
      closed_reason: null,
      rejection_reason: null,
      to_mend: [],
      missing: [],
      organization_id: null,
      owner_member_id: "m",
      can_edit: true,
      co_brokerage: false,
      contract: null,
      asked_at: null,
      needs_answer: false,
      ...state,
    },
    address: ADDRESS,
    area: { land_m2: 330.5, floor_m2: null, main: "land" },
    building: { built_year: null, floor: null, name: null },
    photos: { items: [], expires_at: "2099-01-01T00:00:00Z" },
    ...factsOf({ parcels: [{ pnu: PNU }], ...listing }),
    ...view,
  }) as unknown as MyListing;

/** 회원 서비스가 답하는, 역할마다 할 수 있는 일. */
const writes = ["write_listings"];
const answers = [...writes, "take_charge", "answer"];
const brokers = [...answers, "offer"];
export const canOf = (kind: string, role: string): readonly string[] => {
  if (kind === "business") return ["oversee", ...answers];
  if (role === "assistant") return writes;
  return role === "broker" ? brokers : ["oversee", "manage_people", ...brokers];
};

export const membership = (
  kind: "brokerage" | "business",
  { role = "representative", standing = "open", id = kind } = {},
) => ({
  member_id: "m",
  can: canOf(kind, role),
  organization: {
    organization_id: id,
    kind,
    name: kind === "brokerage" ? "합성 중개" : "합성 상회",
    sigungu_code: null,
    registration_number: kind === "brokerage" ? "99999-2026-00001" : null,
    corporate_registration_number: null,
    workplaces:
      kind === "brokerage"
        ? []
        : [{ registration_number: "9999900001", trade_name: "합성 상회", standing }],
    standing,
  },
  role,
  joined_at: "2026-12-01T00:00:00Z",
});
