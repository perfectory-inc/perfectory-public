/** @jsxImportSource @perfectory/ui */
"use client";

import {
  formatArea,
  formatAreaM2,
  formatNumber,
  formatPrice,
  formatSourceDay,
  UNITS,
} from "@perfectory/korean";
import { Stack } from "@perfectory/ui";
import { useRead } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import type { ReactNode } from "react";
import { useAside } from "@/lib/aside";
import {
  asOf,
  editionQuery,
  isAnswered,
  type Parcel,
  type SectionOf,
  saidOf,
} from "@/lib/parcels/parcel";
import { Group, type ParcelFact, Quiet, Records, Rows, UNSAID, useSource } from "../../fact";
import text from "./ko.json";

export const land: ParcelFact<"land"> = {
  id: "land",
  text,
  fold: {
    under: "land",
    say: (parcel) => ({
      summary: [
        saidOf(parcel, "land_use_plan")?.main_zone?.zone_name,
        saidOf(parcel, "land_register")?.area_m2,
      ]
        .flatMap((said) =>
          said == null ? [] : typeof said === "number" ? formatAreaM2(said) : said,
        )
        .join(" · "),
      content: <LandSection parcel={parcel} />,
      open: true,
    }),
  },
};

/** 지목 and 면적 of the register with 토지특성's four fields, "-" where neither says it. */
function characteristicRows(
  t: ReturnType<typeof useTranslations<"parcel.land">>,
  parcel: Parcel,
): [string, ReactNode][] {
  const register = saidOf(parcel, "land_register");
  const c = saidOf(parcel, "characteristics");
  const area = register?.area_m2;
  return [
    [t("category"), register?.land_category ?? UNSAID],
    [t("area"), area != null ? formatArea(area) : UNSAID],
    [t("useSituation"), c?.land_use_situation ?? UNSAID],
    [t("terrainHeight"), c?.terrain_height ?? UNSAID],
    [t("terrainShape"), c?.terrain_shape ?? UNSAID],
    [t("roadContact"), c?.road_contact ?? UNSAID],
  ];
}

/** People by what they are (소유구분), most first. */
type OwnerKinds = SectionOf<"ownership">["owner_kinds"];
type Ownership = { readonly parcel: Parcel; readonly of: SectionOf<"ownership"> };

const namesOf = (kinds: OwnerKinds) => kinds.map(({ name }) => name ?? UNSAID).join(" · ");

/** 소유 of a parcel the 토지소유 file has no row of, as the 토지(임야)대장 says it. */
function LedgerOwnership({ parcel, of }: Ownership) {
  const t = useTranslations("parcel.land");
  const source = useSource(parcel);
  return (
    <Group title={t("name")} note={source("ownership", t("ownershipSource"))}>
      <Rows
        rows={[
          [t("ownershipKind"), namesOf(of.owner_kinds)],
          [t("coOwners"), t("coOwnerCount", { count: of.owner_total })],
        ]}
      />
    </Group>
  );
}

/**
 * 소유 of the 토지소유 file: the parcel's own owners counted by 소유구분, how many co-owners, the newest change, and for a
 * collective building on it how many unit owners of each 소유구분.
 */
function FileOwnership({ parcel, of }: Ownership) {
  const t = useTranslations("parcel.land");
  const edition = useAside(useRead(editionQuery), "edition");
  const month = asOf(edition, parcel, "ownership");
  const change = of.latest_change;
  const rows: [string, ReactNode][] = [];
  if (of.owner_total > 0) {
    rows.push([
      t("ownerKinds"),
      of.owner_kinds
        .map(({ name, count }) => (count > 1 ? `${name ?? UNSAID} ${count}` : (name ?? UNSAID)))
        .join(" · "),
    ]);
    rows.push([t("ownerCount"), t("coOwnerCount", { count: of.owner_total })]);
    rows.push([
      t("latestChange"),
      change
        ? [formatSourceDay(change.changed_on), change.reason].filter(Boolean).join(" ")
        : UNSAID,
    ]);
  }
  if (of.unit_owner_total > 0) {
    const units = of.unit_owner_kinds
      .map(({ name, count }) => `${name ?? UNSAID} ${formatNumber(count)}`)
      .join(" · ");
    rows.push([
      t("unitOwners"),
      `${units} (${t("unitOwnerCount", { count: formatNumber(of.unit_owner_total) })})`,
    ]);
  }
  if (rows.length === 0) return null;
  return (
    <Group
      title={t("name")}
      note={
        month
          ? t("ownershipLaneSource", { month: formatSourceDay(month) })
          : t("ownershipLaneSourceUndated")
      }
    >
      <Rows rows={rows} />
    </Group>
  );
}

function LandSection({ parcel }: { parcel: Parcel }) {
  const t = useTranslations("parcel.land");
  const source = useSource(parcel);
  const price = saidOf(parcel, "official_price");
  const moves = saidOf(parcel, "movements") ?? [];
  const ownership = saidOf(parcel, "ownership");
  const Owners = parcel.sections.ownership?.source ? LedgerOwnership : FileOwnership;
  return (
    <Stack gap="24">
      <Group title={t("characteristics")} note={source("characteristics")}>
        <Rows rows={characteristicRows(t, parcel)} />
      </Group>
      {isAnswered(parcel, "official_price") && (
        <Group
          title={t("price")}
          note={
            price
              ? t("priceBase", {
                  year: price.base_year,
                  month: price.base_month,
                  announced: formatSourceDay(price.announced_date ?? UNSAID),
                })
              : undefined
          }
        >
          {price ? (
            <Rows
              rows={[
                [t("pricePerM2"), `${formatNumber(price.price_per_m2)}${UNITS.krw}`],
                ...(price.total_krw != null
                  ? ([[t("priceTotal"), formatPrice(price.total_krw)]] as [string, ReactNode][])
                  : []),
              ]}
            />
          ) : (
            <Quiet>{t("noPrice")}</Quiet>
          )}
        </Group>
      )}
      {ownership && <Owners parcel={parcel} of={ownership} />}
      {isAnswered(parcel, "movements") && (
        <Group title={t("moves")} note={source("movements", t("movesSource"))}>
          {moves.length > 0 ? (
            <Records
              of={moves.map(({ reason, moved_at }) => ({
                title: reason ?? UNSAID,
                notes: [formatSourceDay(moved_at ?? UNSAID)],
              }))}
            />
          ) : (
            <Quiet>{t("noMoves")}</Quiet>
          )}
        </Group>
      )}
    </Stack>
  );
}
