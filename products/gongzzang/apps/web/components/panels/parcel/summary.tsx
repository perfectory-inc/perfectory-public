// apps/web/components/panels/parcel/summary.tsx
"use client";
import { groupBy } from "es-toolkit";
import { useTranslations } from "next-intl";
import type { ReactNode } from "react";
import { Group, type Parcel, type ParcelFact, Rows } from "@/features/parcel/fact";
import type { Building, BuildingsResponse } from "@/lib/api/buildings";
import { type CourtAuction, courtAuctionTotal } from "@/lib/api/court-auction";
import { distanceLabel, NEAREST, type Nearby } from "@/lib/api/nearby";
import { latestChange, type Ownership, ownerKinds } from "@/lib/api/ownership";
import type { ParcelDocument } from "@/lib/api/parcels";
import type { PublicAuctionRound } from "@/lib/api/public-auction";
import type { RealTransaction } from "@/lib/api/real-transaction";
import type { RegulationZone, RegulationZones } from "@/lib/api/regulation-zones";
import { jibunLabel, type SubParcelLink, type SubParcels } from "@/lib/api/sub-parcels";
import ko from "@/lib/i18n/ko.json";
import { formatArea, formatPriceKrw, UNITS } from "@/lib/listings/format";
import type { ListingPage } from "@/lib/listings/platform";
import {
  ZONING_FAMILIES,
  ZONING_PENDING_LAYER_CODES,
  zoningFamilyOf,
} from "@/lib/map/zoning-families";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { Facts } from "../facts";
import { useBuildingWords } from "./building-words";
import { ParcelCourtAuctionCard } from "./court-auction";
import { ParcelListingsCard } from "./listings";
import { ParcelPublicAuctionCard } from "./public-auction";
import {
  parcelBuildingsQuery,
  parcelCourtAuctionQuery,
  parcelListingsQuery,
  parcelNearbyQuery,
  parcelOwnershipQuery,
  parcelPublicAuctionQuery,
  parcelRealTransactionQuery,
  parcelRegulationZonesQuery,
  parcelSubParcelsQuery,
} from "./queries";
import { ParcelComparablesCard, ParcelRealTransactionsCard } from "./real-transaction";

const words = ko.panels.parcel.summary;

const land: ParcelFact<Ownership | null> = {
  id: "land",
  text: { name: words.land.ownership },
  query: parcelOwnershipQuery,
  sections(answer, { data }) {
    const content = <LandSection data={data} ownership={answer ?? null} />;
    return [{ id: "land", label: words.sections.land, content }];
  },
};

/** Answered with none, not still asked for or failed, under the number the parcel has now: a retired one has none. */
function hasNoBuilding({ pnu, place }: Parcel, answer: BuildingsResponse | undefined): boolean {
  if (!answer || place?.current_code !== pnu) return false;
  return answer.buildings.length + answer.unlinked_units.length === 0;
}

const buildings: ParcelFact<BuildingsResponse> = {
  id: "buildings",
  text: { name: words.sections.buildings },
  query: parcelBuildingsQuery,
  sections(answer, parcel) {
    const listed = answer?.buildings ?? [];
    const landRights = parcel.data.land_right_total ?? 0;
    const none = hasNoBuilding(parcel, answer);
    if (listed.length === 0 && landRights === 0 && !none) return [];
    const content = (
      <BuildingsSection pnu={parcel.pnu} buildings={listed} none={none} landRights={landRights} />
    );
    return [{ id: "buildings", label: words.sections.buildings, content }];
  },
};

const nearby: ParcelFact<Nearby | null> = {
  id: "nearby",
  text: { name: words.sections.nearby },
  query: parcelNearbyQuery,
  sections(answer) {
    if (!answer) return [];
    return [
      { id: "nearby", label: words.sections.nearby, content: <NearbySection nearby={answer} /> },
    ];
  },
};

const subParcels: ParcelFact<SubParcels | null> = {
  id: "subParcels",
  text: { name: words.sections.subParcels },
  query: parcelSubParcelsQuery,
  sections(answer) {
    if (!(answer && answer.on_other_total + answer.from_other_total > 0)) return [];
    return [
      {
        id: "subParcels",
        label: words.sections.subParcels,
        content: <SubParcelsSection links={answer} />,
      },
    ];
  },
};

const rules: ParcelFact<RegulationZones | null> = {
  id: "rules",
  text: { name: words.sections.rules },
  query: parcelRegulationZonesQuery,
  sections(answer, { data }) {
    if ((data.zonings?.length ?? 0) === 0 && !answer) return [];
    const content = <RulesSection data={data} mapZones={answer ?? null} />;
    return [{ id: "rules", label: words.sections.rules, content }];
  },
};

const listings: ParcelFact<ListingPage> = {
  id: "listings",
  text: { name: words.categories.listings },
  query: parcelListingsQuery,
  count: (answer) => answer.number_matched || null,
  sections: (answer) =>
    answer
      ? [
          {
            id: "listings",
            label: words.categories.listings,
            content: <ParcelListingsCard data={answer} />,
          },
        ]
      : [],
};

const publicAuction: ParcelFact<PublicAuctionRound[]> = {
  id: "publicAuction",
  text: { name: words.categories.publicAuction },
  query: parcelPublicAuctionQuery,
  count: (answer) => answer.length || null,
  sections: (answer) =>
    answer
      ? [
          {
            id: "publicAuction",
            label: words.categories.publicAuction,
            content: <ParcelPublicAuctionCard rounds={answer} />,
          },
        ]
      : [],
};

const courtAuction: ParcelFact<CourtAuction | null> = {
  id: "courtAuction",
  text: { name: words.categories.courtAuction },
  query: parcelCourtAuctionQuery,
  count: (answer) => (answer && courtAuctionTotal(answer)) || null,
  sections: (answer) =>
    answer
      ? [
          {
            id: "courtAuction",
            label: words.categories.courtAuction,
            content: <ParcelCourtAuctionCard data={answer} />,
          },
        ]
      : [],
};

/** The parcel's own deals, then its 법정동's 공장·창고 deals when the document carries them. */
const realTransaction: ParcelFact<RealTransaction | null> = {
  id: "realTransaction",
  text: { name: words.categories.realTransaction },
  query: parcelRealTransactionQuery,
  count: (answer) => answer?.transactionTotal ?? null,
  sections(answer) {
    if (!answer) return [];
    const { ownSection, comparablesSection } = ko.panels.parcel.realTransaction;
    const own = {
      id: "realTransactionOwn",
      label: ownSection,
      content: <ParcelRealTransactionsCard data={answer} />,
    };
    if (answer.comparables.length === 0) return [own];
    const content = <ParcelComparablesCard data={answer} />;
    return [own, { id: "realTransactionComparables", label: comparablesSection, content }];
  },
};

/** The facts still here; each moves to a folder of its own under `features/parcel/facts`. */
export const OLD_FACTS = {
  land,
  buildings,
  nearby,
  subParcels,
  rules,
  listings,
  publicAuction,
  courtAuction,
  realTransaction,
};

type Translate = ReturnType<typeof useTranslations<"panels.parcel.summary">>;

/** 토지특성's six fields in the source's order, "-" where it says nothing. */
function characteristicRows(
  t: Translate,
  data: ParcelDocument,
  dash: string,
): [string, ReactNode][] {
  const c = data.characteristics;
  const area = c?.area_m2;
  return [
    [t("land.category"), c?.land_category ?? dash],
    [t("land.area"), area != null ? formatArea(area) : dash],
    [t("land.useSituation"), c?.land_use_situation ?? dash],
    [t("land.terrainHeight"), c?.terrain_height ?? dash],
    [t("land.terrainShape"), c?.terrain_shape ?? dash],
    [t("land.roadContact"), c?.road_contact ?? dash],
  ];
}

/**
 * 소유 from the 토지소유 lane: the parcel's own owners counted by 소유구분, how many
 * co-owners, the newest change, where the owners live relative to the land, and for a collective
 * building on it how many unit owners of each 소유구분. Every value is the provider's word; a field
 * the source leaves out is "-" or not shown.
 */
function OwnershipGroup({ ownership }: { ownership: Ownership }) {
  const t = useTranslations("panels.parcel.summary");
  const dash = t("none");
  const kinds = ownerKinds(ownership)
    .map(([kind, count]) => (count > 1 ? `${kind ?? dash} ${count}` : (kind ?? dash)))
    .join(" · ");
  const latest = latestChange(ownership);
  const residences = [
    ...new Set(ownership.owners.map((o) => o.residence_kind_name).filter((r): r is string => !!r)),
  ];
  const units = ownership.unit_owner_kinds
    .map((k) => `${k.ownership_kind_name ?? dash} ${k.count.toLocaleString("ko-KR")}`)
    .join(" · ");
  const rows: [string, ReactNode][] = [];
  if (ownership.owners.length > 0) {
    rows.push([t("land.ownerKinds"), kinds]);
    rows.push([t("land.ownerCount"), t("land.coOwnerCount", { count: ownership.ownerTotal })]);
    rows.push([
      t("land.latestChange"),
      latest
        ? `${latest.ownership_changed_on} ${latest.ownership_change_reason ?? ""}`.trim()
        : dash,
    ]);
    rows.push([t("land.residence"), residences.length > 0 ? residences.join(" · ") : dash]);
  }
  if (ownership.unit_owner_total > 0) {
    rows.push([
      t("land.unitOwners"),
      `${units} (${t("land.unitOwnerCount", { count: ownership.unit_owner_total.toLocaleString("ko-KR") })})`,
    ]);
  }
  if (rows.length === 0) return null;
  return (
    <Group
      title={t("land.ownership")}
      note={
        ownership.base_year_month
          ? t("land.ownershipLaneSource", { month: ownership.base_year_month })
          : t("land.ownershipLaneSourceUndated")
      }
    >
      <Rows rows={rows} />
    </Group>
  );
}

function LandSection({ data, ownership }: { data: ParcelDocument; ownership: Ownership | null }) {
  const t = useTranslations("panels.parcel.summary");
  // 원천이 말하지 않은 값은 "-" — 지어내지 않는다.
  const dash = t("none");
  const area = data.characteristics?.area_m2;
  const price = data.price;
  const moves = [...(data.transfer_history ?? [])].sort((a, b) =>
    (b.moved_at ?? "").localeCompare(a.moved_at ?? ""),
  );
  return (
    <div>
      <Group title={t("land.characteristics")} note={t("land.characteristicsSource")}>
        <Rows rows={characteristicRows(t, data, dash)} />
      </Group>
      <Group
        title={t("land.price")}
        note={
          price
            ? t("land.priceBase", {
                year: price.base_year,
                month: price.base_month,
                announced: price.announced_date ?? dash,
              })
            : undefined
        }
      >
        {price ? (
          <Rows
            rows={[
              [t("land.pricePerM2"), `${price.price_per_m2.toLocaleString("ko-KR")}${UNITS.krw}`],
              ...(area != null
                ? ([[t("land.priceTotal"), formatPriceKrw(price.price_per_m2 * area)]] as [
                    string,
                    ReactNode,
                  ][])
                : []),
            ]}
          />
        ) : (
          <p className="text-body-sm text-muted">{t("land.noPrice")}</p>
        )}
      </Group>
      {ownership ? (
        <OwnershipGroup ownership={ownership} />
      ) : (
        data.forest_ledger && (
          <Group title={t("land.ownership")} note={t("land.ownershipSource")}>
            <Rows
              rows={[
                [t("land.ownershipKind"), data.forest_ledger.ownership_kind_name ?? dash],
                [
                  t("land.coOwners"),
                  data.forest_ledger.co_owner_count != null
                    ? t("land.coOwnerCount", { count: data.forest_ledger.co_owner_count })
                    : dash,
                ],
              ]}
            />
          </Group>
        )
      )}
      <Group title={t("land.moves")} note={moves.length > 0 ? t("land.movesNote") : undefined}>
        {moves.length > 0 ? (
          <ol className="flex flex-col gap-1.5 text-body-sm">
            {moves.map((move, i) => (
              <li
                // biome-ignore lint/suspicious/noArrayIndexKey: two moves may share a date and a reason; their order is the identity.
                key={i}
                className="grid grid-cols-[6.5em_1fr] gap-3"
              >
                <time className="text-muted tabular-nums">{move.moved_at ?? dash}</time>
                <span className="text-ink">{move.reason ?? dash}</span>
              </li>
            ))}
          </ol>
        ) : (
          <p className="text-body-sm text-muted">{t("land.noMoves")}</p>
        )}
      </Group>
    </div>
  );
}

function BuildingsSection({
  pnu,
  buildings,
  none,
  landRights,
}: {
  pnu: string;
  buildings: Building[];
  /** The register names no building here. */
  none: boolean;
  landRights: number;
}) {
  const t = useTranslations("panels.parcel.summary");
  const noneWords = useTranslations("panels.parcel.buildings");
  const words = useBuildingWords();
  const { push } = usePanelStack();
  return (
    <div>
      {none && (
        <Group title={t("sections.buildings")}>
          <p className="text-body-sm text-muted">{noneWords("none")}</p>
        </Group>
      )}
      {buildings.length > 0 && (
        <Group
          title={t("buildings.title", { count: buildings.length })}
          note={t("buildings.source")}
        >
          <ul className="flex flex-col gap-2">
            {buildings.map((b) => {
              const { name, facts } = words(b);
              return (
                <li key={b.id} className="rounded-md border border-hairline px-3 py-2 text-body-sm">
                  <div className="font-semibold text-ink">{name}</div>
                  <div className="text-muted">
                    <Facts of={facts} />
                  </div>
                </li>
              );
            })}
          </ul>
          <div className="flex gap-2">
            <button
              type="button"
              onClick={() => push({ kind: "parcel", id: pnu, view: "buildings" })}
              className="rounded-md border border-hairline px-3 py-1.5 text-caption hover:bg-surface-cream-strong"
            >
              {t("buildings.units")} ›
            </button>
            <button
              type="button"
              onClick={() => push({ kind: "parcel", id: pnu, view: "floors" })}
              className="rounded-md border border-hairline px-3 py-1.5 text-caption hover:bg-surface-cream-strong"
            >
              {t("buildings.floors")} ›
            </button>
          </div>
        </Group>
      )}
      {landRights > 0 && (
        <Group title={t("buildings.landRights")} note={t("buildings.landRightsSource")}>
          <p className="text-body-sm text-ink">
            {t("buildings.landRightCount", { count: landRights })}
          </p>
        </Group>
      )}
    </div>
  );
}

/**
 * 부속지번 from the 부속지번 lane, both ways: the other parcels a register on this 대지
 * also stands on, and the registers on another 대지 that also stand here. Each names the register's
 * 대장종류 and the other parcel's 지번, and opens that parcel when Foundation knows its PNU.
 */
function SubParcelsSection({ links }: { links: SubParcels }) {
  const t = useTranslations("panels.parcel.summary");
  const { push } = usePanelStack();
  const list = (entries: SubParcelLink[], total: number) => (
    <ul className="flex flex-col gap-1.5">
      {entries.map((link) => (
        <li
          key={[link.mgmt_key, link.other_pnu, link.other_jibun].join("|")}
          className="flex items-center justify-between gap-2 text-body-sm"
        >
          <span className="text-ink">
            {[jibunLabel(link.other_jibun), link.register_kind_name].filter(Boolean).join(" · ")}
          </span>
          {link.other_pnu && (
            <button
              type="button"
              onClick={() =>
                push({ kind: "parcel", id: link.other_pnu as string, view: "summary" })
              }
              className="rounded-md border border-hairline px-2 py-0.5 text-caption hover:bg-surface-cream-strong"
            >
              {t("subParcels.open")} ›
            </button>
          )}
        </li>
      ))}
      {total > entries.length && (
        <li className="text-caption text-muted">
          {t("subParcels.more", { shown: entries.length, total })}
        </li>
      )}
    </ul>
  );
  return (
    <div>
      {links.on_other_total > 0 && (
        <Group
          title={t("subParcels.onOther", { count: links.on_other_total })}
          note={t("subParcels.source")}
        >
          {list(links.on_other_parcels, links.on_other_total)}
        </Group>
      )}
      {links.from_other_total > 0 && (
        <Group
          title={t("subParcels.fromOther", { count: links.from_other_total })}
          note={t("subParcels.source")}
        >
          {list(links.from_other_parcels, links.from_other_total)}
        </Group>
      )}
    </div>
  );
}

/**
 * 주변 from the nearby lane: the nearest 공항·철도역·도시철도역·초중등학교·대학 in the
 * providers' words with the distance from the parcel's centroid, the 상가 around it and the 고속도로
 * 출입시설 of its 시군구. An entry the files have nothing for is not shown.
 */
function NearbySection({ nearby }: { nearby: Nearby }) {
  const t = useTranslations("panels.parcel.summary.nearby");
  const rows: [string, ReactNode][] = NEAREST.flatMap((key) => {
    const point = nearby[key];
    if (!point) return [];
    const detail =
      "route_name" in point
        ? point.route_name
        : "school_level" in point
          ? point.school_level
          : "school_kind" in point
            ? point.school_kind
            : null;
    const name = [point.name, detail].filter(Boolean).join(" · ") || t("unnamed");
    return [
      [t(key), t("point", { name, distance: distanceLabel(point.distance_m) })] as [
        string,
        ReactNode,
      ],
    ];
  });
  rows.push([t("stores"), t("storeCount", { count: nearby.commercial_store_count })]);
  const access = nearby.highway_access_points;
  return (
    <Group title={t("title")}>
      <Rows rows={rows} />
      {access && access.records.length > 0 && (
        <div className="flex flex-col gap-1 text-body-sm">
          <div className="text-muted">{t("highway", { count: access.total })}</div>
          <div className="text-ink">
            {access.records
              .map((r) => [r.route_name, r.facility_name].filter(Boolean).join(" "))
              .join(" · ")}
          </div>
        </div>
      )}
    </Group>
  );
}

function RulesSection({
  data,
  mapZones,
}: {
  data: ParcelDocument;
  mapZones: RegulationZones | null;
}) {
  const t = useTranslations("panels.parcel.summary");
  return (
    <div>
      {(data.zonings?.length ?? 0) > 0 && (
        <Group title={t("rules.zoning")} note={t("rules.zoningSource")}>
          <ul className="flex flex-col gap-1.5 text-body-sm">
            {(data.zonings ?? []).map((zone) => (
              <li key={zone.zone_code} className="flex items-center justify-between gap-2">
                <span className="text-ink">{zone.zone_name}</span>
                {(zone.inclusion_code === "1" || zone.inclusion_code === "2") && (
                  <span className="rounded border border-hairline px-1.5 text-caption text-muted">
                    {zone.inclusion_code === "1" ? t("rules.included") : t("rules.conflicting")}
                  </span>
                )}
              </li>
            ))}
          </ul>
        </Group>
      )}
      {mapZones !== null && <MapZonesGroup zones={mapZones} />}
    </div>
  );
}

/**
 * 지도 규제 구역: the zones the Foundation found covering part of the parcel, by
 * family in the map toggles' order, each in the provider's layer and zone names, with the newest
 * release date among them; and which layers are still not collected.
 */
function MapZonesGroup({ zones }: { zones: RegulationZones }) {
  const t = useTranslations("panels.parcel.summary.rules");
  const tMap = useTranslations("map.zoning");
  const byFamily = groupBy(zones.zones, (zone) => zoningFamilyOf(zone.layer_code) ?? "other");
  const groups = [
    ...ZONING_FAMILIES.map(({ key }) => [tMap(`families.${key}`), byFamily[key]] as const),
    [t("otherFamily"), byFamily.other] as const,
  ].filter((group): group is readonly [string, RegulationZone[]] => (group[1]?.length ?? 0) > 0);
  const pending = ZONING_PENDING_LAYER_CODES.map((code) => tMap(`pendingLayers.${code}`)).join("·");
  const asOf = zones.zones
    .map((zone) => zone.release_date)
    .filter((date): date is string => !!date)
    .sort()
    .at(-1);
  const more = zones.zoneTotal - zones.zones.length;
  return (
    <Group title={t("mapZones")} note={asOf ? t("mapZonesAsOf", { date: asOf }) : undefined}>
      {groups.map(([label, list]) => (
        <div key={label} className="flex flex-col gap-1">
          <h4 className="text-caption text-muted">{label}</h4>
          <ul className="flex flex-col gap-1 text-body-sm">
            {list.map((zone) => (
              <li key={zone.zone_id} className="flex items-baseline justify-between gap-2">
                <span className="text-ink">
                  {zone.zone_name || zone.layer_name || zone.layer_code}
                </span>
                <span className="text-caption text-muted">
                  {zone.layer_name ?? zone.layer_code}
                </span>
              </li>
            ))}
          </ul>
        </div>
      ))}
      {more > 0 && <p className="text-caption text-muted">{t("mapZonesMore", { count: more })}</p>}
      <p className="text-caption text-muted">{t("pendingNote", { layers: pending })}</p>
    </Group>
  );
}
