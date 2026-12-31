/** @jsxImportSource @perfectory/ui */
"use client";

import {
  Accordion,
  Checkbox,
  ChipGroup,
  IconButton,
  Select,
  Stack,
  Text,
  TextButton,
} from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { parcelBuildingsQuery, useBuildingWords } from "@/features/parcel";
import { useAddresses } from "@/lib/api/use-addresses";
import sellStepsWords from "@/lib/i18n/messages/sell-steps.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { isAdvertised } from "@/lib/listings/answers";
import {
  FIELDS,
  FIRST_FIELDS,
  type FieldKind,
  type FieldName,
  facilitiesOf,
  type Options,
  withFacilities,
  withOption,
} from "@/lib/listings/facilities";
import { useOfferedParts } from "@/lib/listings/offered";
import { isUnit, type Place, type Space } from "@/lib/listings/schema";
import { listingWords } from "@/lib/listings/words";
import { Named } from "./named";
import { NumberField, unitOf } from "./number-field";
import type { Asked } from "./steps";
import { MoreTerms } from "./terms";

const useTranslations = translationsFrom(listingWords, sellStepsWords);

/** 시설을 한 번에 적는 것 하나: 땅, 건물, 호, 또는 적은 것이 같은 한 층의 호들. */
interface Line {
  readonly kind: keyof typeof FIELDS;
  readonly name: string;
  readonly options: Options;
  readonly write: (options: Options) => void;
}
/** 그 가운데 내놓는 건물과 호. */
interface SpaceLine extends Line {
  readonly of: readonly Space[];
  readonly change: (to: (space: Space) => Space) => void;
}

/** 중개 매물은 앞의 물음에서 이미 말했어요(`advertised-step`). */
const ADVERTISED: ReadonlySet<string> = new Set(["directions", "toilet_count"]);

const written = (options: Options) => Object.keys(options).length;

/** 거래의 다른 조건과, 내놓는 것마다의 시설. 꼭 적어야 하는 것은 없어요. */
export function FacilityStep({ answers, change }: Asked): React.ReactElement {
  const { places, category } = answers;
  const addresses = useAddresses(places);
  const asked = places.map((place) => ({
    place,
    // 땅의 전기·가스·물은 토지일 때와, 이미 적은 것이 있을 때 물어요.
    utilities: category === "land" || written(place.utilities as Options) > 0,
  }));
  const count = asked.reduce(
    (all, { place, utilities }) => all + (place.spaces?.length ?? 0) + (utilities ? 1 : 0),
    0,
  );
  return (
    <Stack gap="32">
      <MoreTerms answers={answers} change={change} />
      {asked.map(({ place, utilities }, at) => {
        const fields = (
          <PlaceFacilities
            key={place.pnu}
            place={place}
            warehouse={category === "warehouse"}
            utilities={utilities}
            alone={count === 1}
            advertised={isAdvertised(answers)}
            onChange={(to) =>
              change((now) => ({
                ...now,
                places: now.places.map((other) => (other.pnu === place.pnu ? to : other)),
              }))
            }
          />
        );
        return places.length > 1 ? (
          <Named key={place.pnu} name={addresses[at] ?? ""}>
            {fields}
          </Named>
        ) : (
          fields
        );
      })}
    </Stack>
  );
}

function PlaceFacilities({
  place,
  warehouse,
  utilities,
  alone,
  advertised,
  onChange,
}: {
  readonly place: Place;
  readonly warehouse: boolean;
  readonly utilities: boolean;
  /** 매물에 하나뿐인 것: 이름도 접을 줄도 없이 칸을 바로 보여요. */
  readonly alone: boolean;
  readonly advertised: boolean;
  readonly onChange: (place: Place) => void;
}) {
  const t = useTranslations("sell.facility");
  const lines: Line[] = [
    ...useSpaceLines(place, warehouse, (spaces) => onChange({ ...place, spaces })),
    ...(utilities
      ? [
          {
            kind: "land" as const,
            name: t("land"),
            options: place.utilities as Options,
            write: (to: Options) => onChange({ ...place, utilities: to }),
          },
        ]
      : []),
  ];
  const [only] = lines;
  if (!only) return null;
  if (alone) return <Fields {...only} {...(advertised && { said: ADVERTISED })} />;
  return (
    <Accordion
      items={lines.map((line, at) => {
        const before = lines[at - 1];
        const count = written(line.options);
        const same = before?.kind === line.kind && count === 0 ? before.options : {};
        return {
          id: String(at),
          title: line.name,
          summary: count > 0 ? t("written", { count }) : t("notYet"),
          open: at === 0,
          children: (
            <Stack gap="12">
              {written(same) > 0 && (
                <TextButton size="body-small" onPress={() => line.write(same)}>
                  {t("sameAsBefore")}
                </TextButton>
              )}
              <Fields {...line} />
            </Stack>
          ),
        };
      })}
    />
  );
}

/** 한 주소에서 내놓는 건물과 호. 이름은 대장의 것이고, 모르면 차례예요. */
export function useSpaceLines(
  place: Place,
  warehouse: boolean,
  onChange: (spaces: Space[]) => void,
): SpaceLine[] {
  const t = useTranslations("sell.facility");
  const buildingWords = useBuildingWords();
  const spaces = place.spaces ?? [];
  const register = useQuery({
    ...parcelBuildingsQuery(place.pnu),
    enabled: spaces.length > 0,
  }).data;
  const units = spaces.filter(isUnit);
  const partsOf = useOfferedParts(units);
  const nameOf = (space: Space, at: number) => {
    const building = register?.buildings.find(
      ({ register_pk }) => register_pk === space.building_register_key,
    );
    if (!building) return t("building", { n: at + 1 });
    const { name, facts } = buildingWords(building);
    return [name, ...facts].join(" · ");
  };
  const alike = (some: readonly Space[]) =>
    new Set(some.map((space) => JSON.stringify(facilitiesOf(space)))).size === 1;
  const line = (kind: Line["kind"], name: string, of: readonly Space[]): SpaceLine[] => {
    const change = (to: (space: Space) => Space) =>
      onChange(spaces.map((space) => (of.includes(space) ? to(space) : space)));
    return of.slice(0, 1).map((first) => ({
      kind,
      name,
      of,
      options: facilitiesOf(first),
      write: (to) => change((space) => withFacilities(space, to)),
      change,
    }));
  };
  return [
    ...partsOf(units)
      .flatMap((part) =>
        alike(part.spaces) ? [part] : part.spaces.flatMap((unit) => partsOf([unit])),
      )
      .flatMap((part) => line(warehouse ? "warehouseUnit" : "unit", part.name, part.spaces)),
    ...spaces
      .filter((space) => !isUnit(space))
      .flatMap((space, at) => line("building", nameOf(space, at), [space])),
  ];
}

/** 많이 적는 칸 몇 개와, 「더 적기」 아래의 나머지. */
function Fields({
  kind,
  options,
  write,
  said,
}: Line & {
  /** 다른 물음에서 말한 칸들. */
  readonly said?: ReadonlySet<string>;
}) {
  const t = useTranslations("sell.facility");
  const words = useTranslations("listings");
  const asked = (Object.entries(FIELDS[kind]) as [FieldName, FieldKind][]).filter(
    ([name, how]) =>
      how !== "kept" && !said?.has(name) && (how !== "held" || options[name] === true),
  );
  const labelOf = (name: FieldName) => unitOf(words(`fields.${name}`)).name;
  const fields = (some: typeof asked) => (
    <Stack gap="16">
      {some.map(([name, how]) => (
        <Field
          key={name}
          name={name}
          how={how}
          value={options[name]}
          onChange={(value) => write(withOption(options, name, value))}
        />
      ))}
    </Stack>
  );
  const more = asked.slice(FIRST_FIELDS);
  return (
    <Stack gap="16">
      {fields(asked.slice(0, FIRST_FIELDS))}
      {more.length > 0 && (
        <Accordion
          items={[
            {
              id: "more",
              title: t("more"),
              summary: t("moreOf", {
                names: more
                  .slice(0, 3)
                  .map(([name]) => labelOf(name))
                  .join(", "),
                count: more.length,
              }),
              children: fields(more),
            },
          ]}
        />
      )}
    </Stack>
  );
}

function Field({
  name,
  how,
  value,
  onChange,
}: {
  readonly name: FieldName;
  readonly how: FieldKind;
  readonly value: unknown;
  readonly onChange: (value: unknown) => void;
}) {
  const t = useTranslations("sell.facility");
  const words = useTranslations("listings");
  const { values } = listingWords.listings;
  const label = words(`fields.${name}`);
  if (how === "yes" || how === "held") {
    return <Checkbox label={label} checked={value === true} onChange={onChange} />;
  }
  if (how === "number" || how === "count") {
    const { name: called, unit } = unitOf(label);
    return (
      <NumberField
        whole={how === "count"}
        label={called}
        unit={unit}
        value={typeof value === "number" ? value : undefined}
        onChange={onChange}
      />
    );
  }
  if (how === "cranes") {
    return <Cranes name={label} cranes={(value ?? []) as Crane[]} onChange={onChange} />;
  }
  const options = Object.entries(values[name as FieldName & keyof typeof values]).map(
    ([key, word]) => ({ value: key, label: word }),
  );
  if (how === "one") {
    return (
      <Select
        above
        label={label}
        size="m"
        none={t("unsaid")}
        options={options}
        value={value as string | undefined}
        onChange={(to) => onChange(to ?? null)}
      />
    );
  }
  return (
    <Named name={label}>
      <ChipGroup
        label={label}
        options={options}
        value={(value ?? []) as string[]}
        onChange={onChange}
      />
    </Named>
  );
}

type Crane = { readonly lifting_type?: string; readonly capacity_ton?: number };

/** 호이스트와 크레인: 하나마다 종류와 정격 하중. */
function Cranes({
  name,
  cranes,
  onChange,
}: {
  readonly name: string;
  readonly cranes: readonly Crane[];
  readonly onChange: (cranes: readonly Crane[]) => void;
}) {
  const t = useTranslations("sell.facility.cranes");
  const unsaid = useTranslations("sell.facility")("unsaid");
  const words = useTranslations("listings.values.lifting_type");
  const change = (at: number, crane: Crane) =>
    onChange(cranes.map((other, index) => (index === at ? crane : other)));
  const kinds = (["hoist", "crane"] as const).map((value) => ({ value, label: words(value) }));
  return (
    <Named name={name}>
      {cranes.map((crane, at) => {
        const n = at + 1;
        const { name: capacity, unit } = unitOf(t("capacity"));
        return (
          // biome-ignore lint/suspicious/noArrayIndexKey: 크레인에는 번호가 없어요. 차례가 그 크레인이에요.
          <Stack key={at} gap="12">
            <Stack row between align="center">
              <Text typography="caption" color="tertiary">
                {t("nth", { n })}
              </Text>
              <IconButton
                icon="close"
                size="s"
                label={t("remove", { n })}
                onPress={() => onChange(cranes.filter((_, index) => index !== at))}
              />
            </Stack>
            <Select
              above
              label={t("kindOf", { n })}
              size="m"
              none={unsaid}
              options={kinds}
              value={kinds.find(({ value }) => value === crane.lifting_type)?.value}
              onChange={(to) => {
                const { lifting_type: _before, ...rest } = crane;
                change(at, to ? { ...rest, lifting_type: to } : rest);
              }}
            />
            <NumberField
              label={capacity}
              unit={unit}
              value={crane.capacity_ton}
              onChange={(tons) => {
                const { capacity_ton: _before, ...rest } = crane;
                change(at, tons === null ? rest : { ...rest, capacity_ton: tons });
              }}
            />
          </Stack>
        );
      })}
      <TextButton
        size="body-small"
        onPress={() => onChange([...cranes, { lifting_type: "hoist" }])}
      >
        {t("add")}
      </TextButton>
    </Named>
  );
}
