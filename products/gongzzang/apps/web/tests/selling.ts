/** 「팔기」 시험이 같이 쓰는, 지어낸 땅과 건축물대장과 매물. */

import type { MyListing } from "@/lib/listings/mutations";
import { jibunOf } from "@/lib/parcels/address";
import type { Parcel, Unit } from "@/lib/parcels/parcel";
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
import { PNU } from "./documents";
import { parcel, placeOf, type Said, unitsOf } from "./parcels";

export { PNU };
export const LOT = "9999900101100130000";
export const ADDRESS = "가상도 가상시 가상동 12-3";

/** 호 하나. `register_pk` 가 없으면 대장이 어느 건물인지 말하지 않은 호예요. */
export const unit = (ho: number, floor_number: number, register_pk: string | null = null): Unit =>
  unitsOf([
    {
      id: `00000000-0000-8000-8000-000000000${ho}`,
      register_pk,
      ho_name: String(ho),
      floor_kind: "above_ground",
      floor_number,
      floor_index: floor_number,
      exclusive_area_m2: 84,
      usage_name: "공장",
    },
  ])[0] as Unit;

const floor = (floor_kind: "above_ground" | "basement", floor_number: number) => ({
  floor_kind,
  floor_number,
  floor_index: floor_kind === "basement" ? -floor_number : floor_number,
});

/** 건물 하나. 대장은 쓰임마다 한 줄이라 1층이 두 줄이에요. */
export const building = (register_pk: string, floor_area_m2: number) => ({
  register_pk,
  purpose_name: "공장",
  floor_area_m2,
  stories: 2,
  below_ground_floors: 0,
  built_year: 2001,
  unit_count: 0,
  floors: [
    floor("basement", 1),
    floor("above_ground", 1),
    floor("above_ground", 1),
    floor("above_ground", 2),
  ],
});

/** 땅에 선 건물들과 그 호들. */
export const register = (
  buildings: readonly ReturnType<typeof building>[],
  units: readonly Unit[] = [],
) => ({ buildings, units });
export type Standing = ReturnType<typeof register>;
const FACTORY = register([building("99999-1", 100)]);

/** 지번에서 지은 장소 번호의 땅 번호. */
export const pnuOf = (name: string) =>
  name.length === 19 ? name : `${PNU.slice(0, 7)}${name.slice(-12)}`;

type Sites = Exclude<Said["building_sites"], string | undefined>;

/** 공장용지 하나. `sites` 는 건물이 함께 서 있는 땅이에요. */
export const landOf = (
  name: string = PNU,
  { buildings, units }: Standing = FACTORY,
  sites: Sites = [],
): Parcel => {
  const pnu = pnuOf(name);
  return parcel(
    {
      land_register: { area_m2: 330.5, land_category: "공장용지" },
      buildings: {
        buildings,
        unlinked_unit_count: units.filter(({ register_pk }) => register_pk === null).length,
      },
      building_sites: sites,
    },
    { pnu, address: { region: "가상도 가상시 가상동", lot: jibunOf(pnu, "산") } },
  );
};

/** 주소를 찾고 읽는 답들. `standing` 이 수이면 그 까닭으로 대장을 못 읽어요. */
export function landAnswer(
  call: string,
  standing: Standing | number = FACTORY,
  sites: Sites = [],
): Response | undefined {
  const [, name, units] = /\/v1\/parcels\/([^/?]+)(\/units)?$/.exec(call) ?? [];
  if (name) {
    if (typeof standing === "number") return new Response(null, { status: standing });
    return Response.json(
      units ? { state: "given", value: standing.units } : landOf(name, standing, sites),
    );
  }
  if (call.includes("/v1/search")) {
    return Response.json({
      lots: [{ pnu: PNU, place_id: placeOf(PNU), label: "가상로 1", matched: "exact" }],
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
  return undefined;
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
    photos: { items: [], expires_at: "2099-01-01T00:00:00Z" },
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
