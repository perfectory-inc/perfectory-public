/** @jsxImportSource @perfectory/ui */
"use client";

import { formatArea, formatAreaM2, formatPrice } from "@perfectory/korean";
import {
  Accordion,
  Alert,
  Button,
  InfoList,
  Panel,
  PanelName,
  PanelSection,
  Select,
  Stack,
  Text,
} from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { parcelBuildingsQuery } from "@/features/parcel";
import { NO_BUILDING, unitPricesQuery } from "@/features/parcel/facts/buildings/price-query";
import { dayLabel } from "@/features/parcel/provider-values";
import type { BuildingUnit } from "@/lib/api/building-units";
import type { Building } from "@/lib/api/buildings";
import { compareHoName, unitFloorRank, unitFloorText } from "@/lib/api/unit-floor";
import { useAddresses } from "@/lib/api/use-addresses";
import findBuildingWords from "@/lib/i18n/messages/find-building.ko.json";
import panelsWords from "@/lib/i18n/messages/panels.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { useUnitWords } from "@/lib/listings/units";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import type { OfParcel } from "@/lib/parcels/place";
import { WaitingPanel, waitOn } from "../frame/waiting-panel";

const useTranslations = translationsFrom(findBuildingWords, panelsWords);

const PNU_LENGTH = 19;
/** 한 번에 보여 주는 호실. */
const UNITS = 20;

/** 필지의 건물 하나와 그 호실. `…-loose` 는 어느 동인지 모르는 호실들이에요. */
export default function BuildingPanel({ id, place }: OfParcel): React.ReactElement {
  const t = useTranslations("find.building");
  const pnu = id.slice(0, PNU_LENGTH);
  const key = id.slice(PNU_LENGTH + 1);
  const way = usePanelWay();
  const read = useQuery(parcelBuildingsQuery(pnu));
  const [address = ""] = useAddresses([place?.current_code ?? pnu]);
  const loose = key === "loose";
  const building = read.data?.buildings.find((one) => one.id === key);
  const title = t(loose ? "looseTitle" : "title");
  if (!read.data || (!building && !loose))
    return <WaitingPanel title={title} way={way} read={waitOn(read, place === undefined)} />;
  return (
    <Panel title={title} {...way}>
      {building ? <About of={building} address={address} /> : <Loose address={address} />}
      <Units
        pnu={pnu}
        building={building?.id ?? NO_BUILDING}
        units={building?.units ?? read.data.unlinked_units}
      />
    </Panel>
  );
}

function Loose({ address }: { readonly address: string }) {
  const t = useTranslations("find.building");
  return (
    <PanelSection>
      <Stack gap="4">
        <Text typography="body-small" color="secondary">
          {address}
        </Text>
        <Text as="p" typography="body-small">
          {t("looseWhy")}
        </Text>
      </Stack>
    </PanelSection>
  );
}

/** 대장이 적은 건물에만 있는 줄들. */
function useMoreRows(of: Building): readonly ([string, string] | false)[] {
  const t = useTranslations("find.building");
  const elevators = [
    of.passenger_elevator_count && t("passenger", { count: of.passenger_elevator_count }),
    of.emergency_elevator_count && t("emergency", { count: of.emergency_elevator_count }),
  ]
    .filter(Boolean)
    .join(" · ");
  const sewage = (one: NonNullable<Building["sewage_facilities"]>[number]) =>
    [
      one.method_name,
      one.capacity_persons != null && t("sewagePersons", { count: one.capacity_persons }),
      one.capacity_m3 != null && t("sewageVolume", { volume: one.capacity_m3 }),
    ]
      .filter(Boolean)
      .join(" · ");
  return [
    of.height_m != null && [t("height"), t("meters", { height: of.height_m })],
    elevators !== "" && [t("elevators"), elevators],
    !!of.sewage_facilities?.length && [t("sewage"), of.sewage_facilities.map(sewage).join("\n")],
  ];
}

function About({ of, address }: { readonly of: Building; readonly address: string }) {
  const t = useTranslations("find.building");
  const more = useMoreRows(of);
  const unsaid = t("unsaid");
  const area = of.total_area_m2;
  const year = of.built_year == null ? unsaid : t("year", { year: of.built_year });
  const approved = of.approved_at ? dayLabel(of.approved_at) : year;
  const above = of.stories != null && t("above", { count: of.stories });
  const below = !!of.below_ground_floors && t("below", { count: of.below_ground_floors });
  const rooftop = of.floors.some(({ floor_kind }) => floor_kind === "rooftop") && t("rooftop");
  const floors = (...said: (string | false)[]) => said.filter(Boolean).join(" · ") || unsaid;
  return (
    <>
      <PanelSection>
        <Stack gap="16">
          <Stack gap="4">
            <Text typography="body-small" color="secondary">
              {address}
            </Text>
            <PanelName>{of.name.trim() || of.purpose || t("title")}</PanelName>
          </Stack>
          <InfoList
            look="cells"
            rows={[
              [t("floorArea"), area == null ? unsaid : formatAreaM2(area)],
              [t("floors"), floors(above, below)],
              [t("approved"), approved],
            ]}
          />
        </Stack>
      </PanelSection>
      <PanelSection title={t("register")}>
        <InfoList
          look="lines"
          rows={[
            of.is_annex === true && [t("kind"), t("annex")],
            [t("purpose"), of.purpose || unsaid],
            [t("structure"), of.structure || unsaid],
            [t("floorArea"), area == null ? unsaid : formatArea(area)],
            [t("floors"), floors(above, below, rooftop)],
            [t("approved"), approved],
            ...more,
          ]}
        />
      </PanelSection>
    </>
  );
}

function Units({
  pnu,
  building,
  units,
}: {
  readonly pnu: string;
  readonly building: string;
  readonly units: readonly BuildingUnit[];
}) {
  const t = useTranslations("find.building");
  const tFloor = useTranslations("panels.parcel.floors");
  const words = useUnitWords();
  const [floor, setFloor] = useState<string>();
  const [many, setMany] = useState(UNITS);
  // 공시가격은 건물마다 따로 받는 문서예요. 답이 올 때까지, 그리고 못 받으면 건물 문서에 적힌 것을 보여요.
  const prices = useQuery({ ...unitPricesQuery(pnu, building), enabled: units.length > 0 });
  const historyOf = (unit: BuildingUnit) =>
    prices.data?.get(unit.id) ?? unit.official_price_history ?? [];
  if (units.length === 0) {
    return (
      <PanelSection title={t("units")}>
        <Text as="p" typography="body-small" color="tertiary">
          {t("noUnits")}
        </Text>
      </PanelSection>
    );
  }
  const floorOf = (unit: BuildingUnit) => unitFloorText(unit, tFloor);
  const inOrder = [...units].sort(
    (a, b) =>
      a.dong_name.localeCompare(b.dong_name, "ko", { numeric: true }) ||
      unitFloorRank(a) - unitFloorRank(b) ||
      compareHoName(a, b),
  );
  const levels = [...new Set(inOrder.map(floorOf))].filter((level) => level !== null);
  const shown = floor ? inOrder.filter((unit) => floorOf(unit) === floor) : inOrder;
  const lost = prices.isError && !units.some((unit) => historyOf(unit).length > 0);
  const itemOf = (unit: BuildingUnit) => {
    const history = historyOf(unit);
    const [latest] = history;
    const area = unit.exclusive_area_m2;
    const own = area != null && t("own", { area: formatAreaM2(area) });
    return {
      id: unit.id,
      title: words.unit(unit).name,
      summary: [
        // 호 번호도 층도 없는 것은 「경비실1」처럼 건물 하나를 통째로 적은 것이라, 모르는 층이 아니에요.
        floorOf(unit) ?? (unit.ho_name.trim() !== "" && tFloor("unknownFloor")),
        own,
        latest && t("price", { price: formatPrice(latest.price_won) }),
      ]
        .filter(Boolean)
        .join(" · "),
      children: (
        <InfoList
          look="lines"
          rows={[
            [t("purpose"), unit.usage_name || t("unsaid")],
            [t("ownArea"), area == null ? t("unsaid") : formatArea(area)],
            !latest && [t("prices"), t("unsaid")],
            ...history.map((row): [string, string] => [
              t("priceOn", { day: dayLabel(row.base_date) }),
              formatPrice(row.price_won),
            ]),
          ]}
        />
      ),
    };
  };
  return (
    <PanelSection
      title={t("unitCount", { count: shown.length })}
      side={
        levels.length > 1 && (
          <Select
            label={t("floor")}
            none={t("allFloors")}
            value={floor}
            options={levels.map((level) => ({ value: level, label: level }))}
            onChange={(next) => {
              setFloor(next);
              setMany(UNITS);
            }}
          />
        )
      }
    >
      <Stack gap="12">
        {lost && (
          <Alert color="red" icon="warning" title={t("pricesFailed")}>
            {t("pricesFailedWhat")}
          </Alert>
        )}
        <Accordion items={shown.slice(0, many).map(itemOf)} />
        {shown.length > many && (
          <Button block color="neutral" variant="weak" onPress={() => setMany(many + UNITS)}>
            {t("moreUnits", { count: shown.length - many })}
          </Button>
        )}
      </Stack>
    </PanelSection>
  );
}
