/** @jsxImportSource @perfectory/ui */
"use client";

import { formatArea, formatAreaM2, formatPrice, formatSourceDay } from "@perfectory/korean";
import {
  Accordion,
  Button,
  InfoList,
  Panel,
  PanelName,
  PanelSection,
  Select,
  Stack,
  Text,
} from "@perfectory/ui";
import { Read, useRead } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { unitFloorText } from "@/lib/api/unit-floor";
import { useAside } from "@/lib/aside";
import { useUnitWords } from "@/lib/listings/units";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import { addressOf } from "@/lib/parcels/address";
import {
  type Building,
  nameOf,
  saidOf,
  type Unit,
  unitPricesQuery,
  unitsQuery,
} from "@/lib/parcels/parcel";
import type { OfParcel } from "@/lib/parcels/use-parcel";
import { ReadPanel, ReadSections } from "../frame/read-panel";

/** 한 번에 보여 주는 호실. */
const UNITS = 20;

/** 필지의 건물 하나와 그 호실. `…-loose` 는 어느 동인지 모르는 호실들이에요. */
export default function BuildingPanel({ parcel, of }: OfParcel): React.ReactElement {
  const t = useTranslations("find.building");
  const way = usePanelWay();
  const loose = of === "loose";
  const building = saidOf(parcel, "buildings")?.buildings.find((one) => one.register_pk === of);
  const name = nameOf(parcel);
  const units = useRead(unitsQuery(name));
  const address = addressOf(parcel);
  const title = t(loose ? "looseTitle" : "title");
  const register_pk = building?.register_pk ?? null;
  return (
    <ReadPanel title={title} way={way} read={Read.of(building || loose || null)}>
      {() => (
        <Panel title={title} {...way}>
          {building ? <About of={building} address={address} /> : <Loose address={address} />}
          <ReadSections read={units}>
            {(all) => (
              <Units
                parcel={name}
                building={register_pk}
                units={all.filter((unit) => unit.register_pk === register_pk)}
              />
            )}
          </ReadSections>
        </Panel>
      )}
    </ReadPanel>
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
  const sewage = (one: Building["sewage_facilities"][number]) =>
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
    of.sewage_facilities.length > 0 && [t("sewage"), of.sewage_facilities.map(sewage).join("\n")],
  ];
}

function About({ of, address }: { readonly of: Building; readonly address: string }) {
  const t = useTranslations("find.building");
  const more = useMoreRows(of);
  const unsaid = t("unsaid");
  const area = of.floor_area_m2;
  const year = of.built_year == null ? unsaid : t("year", { year: of.built_year });
  const approved = of.approval_date ? formatSourceDay(of.approval_date) : year;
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
            <PanelName>{of.dong_name || of.purpose_name || t("title")}</PanelName>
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
            of.is_annex && [t("kind"), t("annex")],
            [t("purpose"), of.purpose_name || unsaid],
            [t("structure"), of.structure_name || unsaid],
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
  parcel,
  building,
  units,
}: {
  readonly parcel: string;
  /** 어느 동인지 모르는 호실들이면 없어요. */
  readonly building: string | null;
  readonly units: readonly Unit[];
}) {
  const t = useTranslations("find.building");
  const tFloor = useTranslations("panels.parcel.floors");
  const words = useUnitWords();
  const [floor, setFloor] = useState<string>();
  const [many, setMany] = useState(UNITS);
  // 공시가격은 건물마다 따로 받아요.
  const prices = useAside(
    useRead(units.length > 0 ? unitPricesQuery(parcel, building) : null),
    "unitPrices",
  );
  if (units.length === 0) {
    return (
      <PanelSection title={t("units")}>
        <Text as="p" typography="body-small" color="tertiary">
          {t("noUnits")}
        </Text>
      </PanelSection>
    );
  }
  const floorOf = (unit: Unit) => unitFloorText(unit, tFloor);
  const levels = [...new Set(units.map(floorOf))].filter((level) => level !== null);
  const shown = floor ? units.filter((unit) => floorOf(unit) === floor) : units;
  const itemOf = (unit: Unit) => {
    const history = prices?.get(unit.id) ?? [];
    const [latest] = history;
    const area = unit.exclusive_area_m2;
    const own = area != null && t("own", { area: formatAreaM2(area) });
    return {
      id: unit.id,
      title: words.unit(unit).name,
      summary: [
        // 호 번호도 층도 없는 것은 「경비실1」처럼 건물 하나를 통째로 적은 것이라, 모르는 층이 아니에요.
        floorOf(unit) ?? (unit.ho_name !== null && tFloor("unknownFloor")),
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
            prices && !latest && [t("prices"), t("unsaid")],
            ...history.map((row): [string, string] => [
              t("priceOn", { day: formatSourceDay(row.base_date) }),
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
