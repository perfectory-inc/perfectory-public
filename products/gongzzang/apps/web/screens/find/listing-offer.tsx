/** @jsxImportSource @perfectory/ui */
"use client";

import { formatArea, formatPrice } from "@perfectory/korean";
import { Stack, Text } from "@perfectory/ui";
import { useQueries } from "@tanstack/react-query";
import type { ReactNode } from "react";
import {
  parcelBuildingsQuery,
  useBuildingWords,
  useFloorArea,
  useParking,
} from "@/features/parcel";
import { dayLabel } from "@/features/parcel/provider-values";
import { useAddresses } from "@/lib/api/use-addresses";
import { formatDay } from "@/lib/data/business";
import findCardWords from "@/lib/i18n/messages/find-card.ko.json";
import findListingWords from "@/lib/i18n/messages/find-listing.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { wordOf } from "@/lib/i18n/word-of";
import { facilitiesOf } from "@/lib/listings/facilities";
import { type Lot, useListingLand } from "@/lib/listings/land";
import { useLandWords, useOfferedBadges, useOfferedParts } from "@/lib/listings/offered";
import { optionRows } from "@/lib/listings/options";
import { type Listing, type ListingView, lacksBuilding, violatesOn } from "@/lib/listings/platform";
import { isPart, isUnit } from "@/lib/listings/schema";
import { movesOn } from "@/lib/listings/terms";
import { listingWords } from "@/lib/listings/words";

const useTranslations = translationsFrom(findCardWords, findListingWords, listingWords);

/** 올린 분이 적은 것: 거래 조건과, 내놓은 건물·호실·땅마다의 시설. */

type Row = [name: string, value: ReactNode];

/** 보증금과 월세 가운데 적힌 것만. */
function useRentWords() {
  const t = useTranslations("find.listing.deal");
  return ({ deposit_krw: deposit, monthly_rent_krw: rent }: Partial<Listing>) => [
    deposit && t("depositOf", { price: formatPrice(deposit) }),
    rent && t("rentOf", { price: formatPrice(rent) }),
  ];
}

const said = (words: readonly (string | false | null | undefined | 0)[]) =>
  [...new Set(words.filter(Boolean))].join(" · ");

/** 거래 조건의 줄들. 적지 않은 것은 줄도 없어요. `reads` 는 땅의 면적을 읽는 것들이에요. */
export function useDealRows(listing: Listing): {
  readonly rows: readonly (Row | false)[];
  readonly reads: ReturnType<typeof useListingLand>["reads"];
} {
  const t = useTranslations("find.listing.deal");
  const words = useTranslations("listings.values");
  const rent = useRentWords();
  const landWords = useLandWords();
  const badges = useOfferedBadges(listing);
  const land = useLandRows(listing);
  const building = useUnsaidBuilding(listing);
  const parking = useParkingRow(listing);
  const { leaseback, occupancy } = listing;
  const offered = said([
    landWords(listing),
    ...badges,
    listing.category === "land" && t("lots", { count: listing.parcels.length }),
  ]);
  const uses = occupancy && words(`OccupancyKind.${occupancy.kind}`);
  const from = movesOn(listing);
  const moves = said([
    from && (from === "now" ? words("MoveInType.immediate") : t("from", { day: dayLabel(from) })),
    listing.move_in_negotiable && t("moveInAsk"),
  ]);
  const leased = ({ months, ...rests }: NonNullable<Listing["leaseback"]>) =>
    said([...rent(rests), months && t("months", { count: months })]) || t("leasebackAsk");
  const won = (name: "sale" | "deposit" | "rent" | "fee", price: number | undefined) =>
    price !== undefined && ([t(name), formatPrice(price)] satisfies Row);
  return {
    reads: land.reads,
    rows: [
      won("sale", listing.sale_price_krw),
      won("deposit", listing.deposit_krw),
      // 전세예요.
      won("rent", listing.monthly_rent_krw || undefined),
      won("fee", listing.management_fee_krw),
      leaseback !== undefined && [t("leaseback"), leased(leaseback)],
      offered !== "" && [t("offered"), offered],
      ...land.rows,
      building !== null && [t("building"), building],
      parking,
      listing.equipment_included === true && [t("equipment"), t("equipmentIn")],
      listing.whole_company === true && [t("company"), t("companyIn")],
      uses !== undefined && [
        t("user"),
        said([
          uses,
          ...rent(occupancy ?? {}),
          occupancy?.ends_on && t("until", { day: dayLabel(occupancy.ends_on) }),
        ]),
      ],
      moves !== "" && [t("moveIn"), moves],
      [t("edited"), formatDay(listing.updated_at)],
    ],
  };
}

/**
 * 매물의 땅: 적힌 필지와, 건물이 함께 서 있는 다른 필지. 땅을 내놓지 않거나 일부만 내놓으면 「건물이 선 땅」이에요:
 * 내놓는 면적으로 읽히면 안 돼요.
 */
function useLandRows(listing: Listing) {
  const t = useTranslations("find.listing.deal");
  const { land, parcels, reads, unread } = useListingLand(listing);
  if (land?.named_m2 == null) return { reads, rows: [] };
  const { scope, spaces } = listing;
  const offered =
    scope === "all" ||
    (!scope && (spaces.length === 0 || spaces.some((space) => !isUnit(space) && !isPart(space))));
  const others = land.others.length;
  const count = parcels + others;
  const area =
    unread || land.total_m2 === null
      ? t("landAlone", { area: formatArea(land.named_m2) })
      : count > 1
        ? t("landOf", { area: formatArea(land.total_m2), count })
        : formatArea(land.total_m2);
  const rows: Row[] = [
    [
      t(offered ? "land" : "landUnder"),
      said([area, others > 0 && land.total_m2 === null && t("landOthers", { count: others })]),
    ],
  ];
  if (land.kept.length > 0) rows.push([t("landKept"), <KeptLots key="kept" lots={land.kept} />]);
  return { reads, rows };
}

/** 매물의 필지들의 주소. 첫 필지의 것은 매물의 답이 말해요: 필지 문서가 아직 없는 곳도 알아요. */
export function useListingAddresses({ address, listing }: ListingView): string[] {
  const t = useTranslations("find.card");
  const [, ...others] = useAddresses(listing.parcels.map(({ pnu }) => pnu));
  return [address ?? t("addressWait"), ...others];
}

/** 건물이 함께 서 있지만 내놓지 않는 필지들. */
function KeptLots({ lots }: { readonly lots: readonly Lot[] }) {
  const addresses = useAddresses(lots.map(({ pnu }) => pnu));
  return (
    <Stack gap="4" align="end">
      {lots.map(({ pnu, area_m2 }, at) => (
        <Text key={pnu} typography="body-small">
          {said([addresses[at], area_m2 && formatArea(area_m2)])}
        </Text>
      ))}
    </Stack>
  );
}

/** 땅 전체의 주차 대수. 일부만 내놓은 매물에서도 그 매물의 것으로 읽히면 안 돼요. */
function useParkingRow({ category, parcels }: Listing): Row | false {
  const t = useTranslations("find.listing.deal");
  const count = useParking(category === "land" ? [] : parcels.map(({ pnu }) => pnu));
  return !!count && [t("parking"), t("parkingOf", { count })];
}

/** 공장이나 창고인데 건물을 적지 않은 매물: 대장에 있는 건물을 나란히 말해요. */
function useUnsaidBuilding(listing: Listing): string | null {
  const t = useTranslations("find.listing.deal");
  const pnus = lacksBuilding(listing) ? listing.parcels.map(({ pnu }) => pnu) : [];
  const read = useQueries({ queries: pnus.map(parcelBuildingsQuery) });
  const area = useFloorArea(pnus);
  if (pnus.length === 0) return null;
  const registered = read.map(({ data }) => data?.buildings);
  if (registered.includes(undefined)) return t("buildingUnsaid");
  const buildings = registered.flatMap((there) => there ?? []);
  if (buildings.length === 0) return t("buildingNone");
  return t("buildingThere", {
    found: said([t("buildings", { count: buildings.length }), area && formatArea(area)]),
  });
}

/** 내놓은 것 하나와 거기 적힌 시설. */
export interface OfferedThing {
  readonly id: string;
  readonly title: string;
  readonly note: string;
  readonly rows: [string, string][];
}

/** 내놓은 건물·호실·땅마다 적힌 시설. 호실이 여럿이면 시설이 같은 것끼리 한 번만 말해요. */
export function useOfferedThings({ listing, industries }: ListingView): OfferedThing[] {
  const { spaces, parcels } = listing;
  const t = useTranslations("listings");
  const words = useBuildingWords();
  const partsOf = useOfferedParts(spaces);
  const addresses = useAddresses(parcels.map(({ pnu }) => pnu));
  const built = [...new Set(spaces.map(({ pnu }) => pnu))];
  const registers = useQueries({ queries: built.map(parcelBuildingsQuery) });
  const named = new Map(industries.map((one) => [`values.industry_codes.${one.code}`, one.name]));
  const rowsOf = (options: object) =>
    optionRows({ ...options }, (key) => named.get(key) ?? wordOf(t, key) ?? null, t("yes"));

  /** 대장에서 그 건물, 또는 그 호실이 든 건물. */
  const registerOf = ({ pnu, building_register_key, unit_id }: Listing["spaces"][number]) =>
    registers[built.indexOf(pnu)]?.data?.buildings.find(
      ({ register_pk, units }) =>
        register_pk === building_register_key || units.some(({ id }) => id === unit_id),
    );
  const approvedOf = (space: Listing["spaces"][number]) => {
    const building = registerOf(space);
    return building && words(building).approved;
  };

  const violation = useTranslations("find.listing")("violation");
  const units = spaces.filter(isUnit);
  const several = units.length > 1;
  const facilities = (unit: object) => JSON.stringify(unit);
  const alike = several ? [...new Set(units.map((unit) => facilities(facilitiesOf(unit))))] : [];
  const things = [
    ...alike.map((same) => {
      const those = units.filter((unit) => facilities(facilitiesOf(unit)) === same);
      const names = partsOf(those).map(({ name }) => name);
      return {
        id: `units-${same}`,
        title: t("offered.units", { count: those.length }),
        note: said([
          alike.length > 1 && names.join(", "),
          ...those.map(approvedOf),
          violatesOn({ spaces: those }) && violation,
        ]),
        rows: rowsOf(JSON.parse(same)),
      };
    }),
    ...spaces
      .filter((space) => !(several && isUnit(space)))
      .map((space, at) => {
        const building = isUnit(space) ? undefined : registerOf(space);
        const [part] = partsOf([space]);
        const partial = isPart(space);
        const kind = t(`values.AssetType.${isUnit(space) ? "unit" : "building"}`);
        const type = space.facility_type;
        return {
          id: space.space_id ?? `space-${at}`,
          title: said([kind, type && t(`values.FacilityType.${type}`)]),
          note: said([
            // 대장의 층과 면적은 건물 전체의 것이라, 일부만 내놓을 때는 적지 않아요.
            building && words(building).name,
            ...(building && !partial ? words(building).facts : []),
            part?.name,
            ...(part?.facts ?? []),
            part && approvedOf(space),
            partial && space.area_m2 === undefined && t("offered.areaUnsaid"),
            space.violation_on_register && violation,
          ]),
          rows: rowsOf(facilitiesOf(space)),
        };
      }),
  ].filter(({ note, rows }) => rows.length > 0 || note !== "");
  const lands = parcels.map(
    ({ pnu, place_id: _place, place_unresolved_reason: _reason, ...has }, at) => ({
      id: `land-${pnu}`,
      title: t("values.AssetType.land"),
      note: parcels.length > 1 ? (addresses[at] ?? "") : "",
      rows: rowsOf(has),
    }),
  );
  return [...things, ...lands.filter(({ rows }) => rows.length > 0)];
}

/** 함께 내놓은 호실들, 하나에 한 줄씩. 하나뿐이면 거래 조건이 이미 말했어요. */
export function useOfferedUnits({ spaces }: Listing): { title: string; notes: string[] }[] {
  const units = spaces.filter(isUnit);
  const partsOf = useOfferedParts(units);
  if (units.length < 2) return [];
  return partsOf(units).map(({ name, facts }) => ({ title: name, notes: facts }));
}

const TRUCKS = ["twenty_five_ton", "eleven_ton", "five_ton", "one_ton_or_less"] as const;

/** 맨 위에서 한눈에 볼 시설. 여러 곳을 내놓았으면 어느 곳의 것인지 몰라 적지 않아요. */
export function useTopFacilities({ spaces }: Listing): [string, string][] {
  const t = useTranslations("find.listing.top");
  const values = useTranslations("listings.values");
  const has = (spaces.length === 1 && spaces[0]?.facilities) || {};
  const truck = TRUCKS.find((size) => has.vehicle_access_types?.includes(size));
  const cells: [string, string | false][] = [
    [t("height"), has.floor_height_m ? t("m", { value: has.floor_height_m }) : false],
    [t("power"), has.contract_power_kw ? t("kw", { value: has.contract_power_kw }) : false],
    [t("dock"), has.dock_count ? t("docks", { count: has.dock_count }) : false],
    [t("truck"), truck ? values(`vehicle_access_types.${truck}`) : false],
  ];
  return cells.filter((cell): cell is [string, string] => cell[1] !== false);
}
