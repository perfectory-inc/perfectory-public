/** @jsxImportSource @perfectory/ui */
"use client";

import {
  Accordion,
  Button,
  Checkbox,
  SegmentedControl,
  Skeleton,
  Stack,
  Text,
  TextField,
} from "@perfectory/ui";
import { useRead } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import { type ReactNode, useState } from "react";
import { parcelBuildingsQuery, useBuildingWords } from "@/features/parcel";
import type { BuildingUnit } from "@/lib/api/building-units";
import type { BuildingsResponse } from "@/lib/api/buildings";
import { useAddresses } from "@/lib/api/use-addresses";
import { isUnit, type Place, type Space, writtenAt } from "@/lib/listings/schema";
import { type OfferedFloor, useUnitWords } from "@/lib/listings/units";
import {
  type BuildingLine,
  buildingState,
  type FloorLine,
  floorState,
  linesOf,
  type Picked,
  pickedOf,
  pressBuilding,
  pressFloor,
  pressUnits,
  type Said,
  spacesFor,
  unitsIn,
  withFloors,
} from "@/lib/listings/where";
import { Failed } from "../frame/read-panel";
import { Named } from "./named";
import { NumberField, unitOf } from "./number-field";
import type { Asked } from "./steps";
import { NO_REGISTER, placeWith } from "./writing";

/** 한 번에 그리는, 번호로 찾은 호의 수. 호가 이보다 많으면 찾는 칸이 있어요. */
const SHOWN = 30;

/** 일부만 내놓을 때 그 자리: 대장에 적힌 건물과 층과 호. 주소가 여럿이면 주소마다 골라요. */
export function PartStep({ answers, change }: Asked): React.ReactElement {
  const { places } = answers;
  const addresses = useAddresses(places);
  return (
    <Stack gap="24">
      {places.map((place, at) => {
        const where = (
          <Where
            key={place.pnu}
            place={place}
            onChange={(spaces) => change((now) => placeWith(now, place.pnu, spaces))}
          />
        );
        return places.length > 1 ? (
          <Named key={place.pnu} name={addresses[at] ?? ""}>
            {where}
          </Named>
        ) : (
          where
        );
      })}
    </Stack>
  );
}

type OnSpaces = (spaces: Space[]) => void;

function Where({ place, onChange }: { readonly place: Place; readonly onChange: OnSpaces }) {
  const buildings = (register: BuildingsResponse) => (
    <Buildings place={place} register={register} onChange={onChange} />
  );
  const { spaces } = place;
  // 대장의 건물이나 호를 골라 두었으면 대장 없이는 무엇을 골랐는지 보일 수 없어요.
  const named = spaces?.some((space) => space.building_register_key ?? space.unit_id);
  return useRead(parcelBuildingsQuery(place.pnu)).match<ReactNode>({
    waiting: () => <Skeleton size="block" />,
    lost: (lost) => {
      if (named) return <Failed lost={lost} />;
      // 아직 안 적었으면 판의 아래에서 말해요. 그래도 적겠다면 건물 이름 없이 적어요.
      return spaces && buildings(NO_REGISTER);
    },
    read: buildings,
  });
}

function Buildings({
  place,
  register,
  onChange,
}: {
  readonly place: Place;
  readonly register: BuildingsResponse;
  readonly onChange: OnSpaces;
}) {
  const t = useTranslations("sell.part");
  const { floorText } = useUnitWords();
  const aboutOf = useAbout();
  const [typed, setTyped] = useState("");
  const spaces = place.spaces ?? [];
  const lines = linesOf(register, floorText);
  const picked = pickedOf(lines, spaces);
  const [only] = spaces.length === 1 ? spaces : [];
  const said: Said = { area_m2: only?.area_m2, name: only?.name };
  const say = (to: Picked, written: Said = said) =>
    onChange(spacesFor(lines, to, written, place.pnu, writtenAt(place)));
  const [line] = lines;
  const single = lines.length === 1 ? line : undefined;
  const units = lines.flatMap(unitsIn);
  const gone = spaces.filter(
    ({ unit_id }) => unit_id !== undefined && !units.some(({ id }) => id === unit_id),
  );
  return (
    <Stack gap="16">
      {gone.map(({ unit_id }, at) => (
        <Stack key={unit_id} row between align="center">
          <Text typography="body-small">{t("gone", { n: at + 1 })}</Text>
          <Button
            size="s"
            color="neutral"
            variant="weak"
            aria-label={t("removeGone", { n: at + 1 })}
            onPress={() =>
              say({ ...picked, units: new Set([...picked.units].filter((id) => id !== unit_id)) })
            }
          >
            {t("remove")}
          </Button>
        </Stack>
      ))}
      {units.length > SHOWN && (
        <TextField label={t("find")} value={typed} onChange={setTyped} maxLength={30} />
      )}
      {typed.trim() ? (
        <Found units={units} typed={typed} picked={picked} onChange={say} />
      ) : single ? (
        <Floors line={single} picked={picked} onChange={say} />
      ) : (
        <Accordion
          level={4}
          items={lines.map((each) => {
            const { name, facts } = aboutOf(each);
            const state = buildingState(picked, each);
            return {
              id: each.building?.register_pk ?? "none",
              title: name,
              summary: state === "none" ? facts.join(" · ") || t("notYet") : t(`state.${state}`),
              open: state === "some",
              children: (
                <Stack gap="12">
                  <Checkbox
                    label={t("whole", { name })}
                    checked={state === "all"}
                    onChange={() => say(pressBuilding(picked, each))}
                  />
                  {each.floors.length > 0 && <Floors line={each} picked={picked} onChange={say} />}
                </Stack>
              ),
            };
          })}
        />
      )}
      {only && !isUnit(only) && !single?.divided && (
        <PartFields
          key={place.pnu}
          said={said}
          hint={t(single ? "either" : "some")}
          onChange={(to) => say(picked, { ...said, ...to })}
        />
      )}
    </Stack>
  );
}

/** 건물의 이름과 사실. 호마다 적힌 동 이름이 손님이 아는 이름이에요: 건물의 대장에는 없어요. */
function useAbout(): (line: BuildingLine) => {
  readonly name: string;
  readonly facts: readonly string[];
} {
  const t = useTranslations("sell.part");
  const words = useBuildingWords();
  return ({ building, divided }) => {
    if (!building) return { name: t("noBuilding"), facts: [] };
    const about = words(building);
    const dong = divided && building.units[0]?.dong_name.trim();
    return dong ? { name: dong, facts: [about.name, ...about.facts] } : about;
  };
}

type Pick = {
  readonly picked: Picked;
  readonly onChange: (picked: Picked) => void;
};

/** 건물의 층들. 호로 나뉜 건물은 층마다 펼쳐 호를 고르고, 대장에 층이 없으면 적어요. */
function Floors({ line, picked, onChange }: Pick & { readonly line: BuildingLine }) {
  const t = useTranslations("sell.part");
  const { floors, divided, building } = line;
  const chosen = picked.floors.get(building?.register_pk ?? "") ?? [];
  if (floors.length === 0) {
    return (
      <WrittenFloor
        floor={chosen[0]}
        onChange={(floor) => onChange(withFloors(picked, line, floor ? [floor] : []))}
      />
    );
  }
  if (!divided) {
    return (
      <Stack gap="12">
        {floors.map(
          (each) =>
            each.floor && (
              <Checkbox
                key={each.text}
                label={each.text ?? t("noFloor")}
                checked={floorState(picked, line, each) === "all"}
                onChange={() => each.floor && onChange(pressFloor(picked, line, each.floor))}
              />
            ),
        )}
      </Stack>
    );
  }
  return (
    <Accordion
      level={4}
      items={floors.map((floor) => {
        const on = floor.units.filter(({ id }) => picked.units.has(id)).length;
        const count = floor.units.length;
        const name = floor.text ?? t("noFloor");
        return {
          id: name,
          title: name,
          summary: on > 0 ? t("someOf", { count, on }) : t("units", { count }),
          open: floors.length === 1 || floorState(picked, line, floor) === "some",
          children: <Units floor={floor} name={name} picked={picked} onChange={onChange} />,
        };
      })}
    />
  );
}

function Units({
  floor,
  name,
  picked,
  onChange,
}: Pick & { readonly floor: FloorLine; readonly name: string }) {
  const t = useTranslations("sell.part");
  const words = useUnitWords();
  const { units } = floor;
  return (
    <Stack gap="12">
      {units.length > 1 && (
        <Checkbox
          label={t("whole", { name })}
          checked={units.every(({ id }) => picked.units.has(id))}
          onChange={() => onChange(pressUnits(picked, units))}
        />
      )}
      {units.map((unit) => {
        const { ho, area } = words.unit(unit);
        return (
          <UnitRow
            key={unit.id}
            name={ho}
            facts={area ?? ""}
            on={picked.units.has(unit.id)}
            onChange={() => onChange(pressUnits(picked, [unit]))}
          />
        );
      })}
    </Stack>
  );
}

const UnitRow = ({
  name,
  facts,
  on,
  onChange,
}: {
  readonly name: string;
  readonly facts: string;
  readonly on: boolean;
  readonly onChange: () => void;
}) => (
  <Stack row between align="center">
    <Checkbox label={name} checked={on} onChange={onChange} />
    <Text typography="caption" color="tertiary">
      {facts}
    </Text>
  </Stack>
);

/** 적은 번호가 들어 있는 호들, 어느 건물 어느 층이든. */
function Found({
  units,
  typed,
  picked,
  onChange,
}: Pick & { readonly units: readonly BuildingUnit[]; readonly typed: string }) {
  const t = useTranslations("sell.part");
  const words = useUnitWords();
  const wanted = typed.replace(/\s/g, "");
  const found = units
    .map((unit) => ({ unit, ...words.unit(unit) }))
    .filter(({ name }) => name.replace(/\s/g, "").includes(wanted));
  return (
    <Stack gap="12">
      {found.slice(0, SHOWN).map(({ unit, name, facts }) => (
        <UnitRow
          key={unit.id}
          name={name}
          facts={facts.join(" · ")}
          on={picked.units.has(unit.id)}
          onChange={() => onChange(pressUnits(picked, [unit]))}
        />
      ))}
      {(found.length === 0 || found.length > SHOWN) && (
        <Text as="p" typography="body-small" color="tertiary" role="status">
          {found.length === 0 ? t("none") : t("rest", { count: found.length - SHOWN })}
        </Text>
      )}
    </Stack>
  );
}

/** 호로 나뉘지 않은 건물의 일부: 넓이와 호 번호. */
function PartFields({
  said: { area_m2, name },
  hint,
  onChange,
}: {
  readonly said: Said;
  readonly hint: string;
  readonly onChange: (said: Said) => void;
}) {
  const t = useTranslations("sell.part");
  const { name: area, unit } = unitOf(t("area"));
  return (
    <Stack gap="8">
      <Text as="p" typography="caption" color="tertiary">
        {hint}
      </Text>
      <NumberField
        label={area}
        unit={unit}
        value={area_m2}
        onChange={(to) => onChange({ area_m2: to || undefined })}
      />
      <TextField
        label={t("unitName")}
        help={t("unitNameHelp")}
        maxLength={30}
        value={name ?? ""}
        onChange={(to) => onChange({ name: to })}
      />
    </Stack>
  );
}

/** 대장에 층이 없는 건물의 층. */
function WrittenFloor({
  floor,
  onChange,
}: {
  readonly floor: OfferedFloor | undefined;
  readonly onChange: (floor: OfferedFloor | undefined) => void;
}) {
  const t = useTranslations("sell.part");
  const [kind, setKind] = useState<"above_ground" | "basement">(
    floor?.floor_kind === "basement" ? "basement" : "above_ground",
  );
  return (
    <Stack gap="8">
      <SegmentedControl
        label={t("floorKind")}
        size="m"
        value={kind}
        onChange={(to) => {
          setKind(to);
          if (floor) onChange({ ...floor, floor_kind: to });
        }}
        items={[
          { value: "above_ground", label: t("aboveGround") },
          { value: "basement", label: t("basement") },
        ]}
      />
      <NumberField
        whole
        label={t("floorNumber")}
        unit={t("floorUnit")}
        value={floor?.floor_number}
        onChange={(to) => onChange(to ? { floor_kind: kind, floor_number: to } : undefined)}
      />
    </Stack>
  );
}
