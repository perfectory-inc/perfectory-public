/** @jsxImportSource @perfectory/ui */
"use client";

import { Checkbox, Select, Skeleton, Stack } from "@perfectory/ui";
import { useAddresses } from "@/lib/api/use-addresses";
import sellStepsWords from "@/lib/i18n/messages/sell-steps.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { isUnread } from "@/lib/listings/answers";
import { facilitiesOf, type Options, withOption } from "@/lib/listings/facilities";
import type { Place, Space } from "@/lib/listings/schema";
import { type Terms, withMoveIn } from "@/lib/listings/terms";
import { listingWords } from "@/lib/listings/words";
import { useSpaceLines } from "./facility-step";
import { Named } from "./named";
import { NumberField, unitOf } from "./number-field";
import { type Asked, useLacks } from "./steps";
import { MoveIn, User } from "./terms";

const useTranslations = translationsFrom(listingWords, sellStepsWords);

const DIRECTIONS = [
  "north",
  "northeast",
  "east",
  "southeast",
  "south",
  "southwest",
  "west",
  "northwest",
] as const;

/** 방향이나 화장실 수를 말한 건물인가. */
const isTold = (options: Options) =>
  options.directions !== undefined || options.toilet_count !== undefined;

/**
 * 중개 매물이 꼭 말할 것: 언제 들어갈 수 있는지, 건물 하나의 출입구 방향과 화장실 수. 누가 쓰는지를 알면 입주는 채워져
 * 있어요. 사무소가 올릴 때는 위반건축물인지도 건물마다 골라요: 안 골라도 막지 않아요.
 */
export function AdvertisedStep({ answers, change }: Asked): React.ReactElement {
  const { places, category, advertises } = answers;
  const addresses = useAddresses(places);
  if (isUnread(answers)) return <Skeleton size="block" />;
  const built = places.filter(({ spaces }) => spaces && spaces.length > 0);
  const told = built.find(({ spaces }) => spaces?.some((space) => isTold(facilitiesOf(space))));
  const asked = told ?? built[0];
  const { kind, ends_on } = answers.terms.occupancy ?? {};
  return (
    <Stack gap="32">
      <User
        answers={answers}
        change={(to) =>
          change((now) => {
            const next = typeof to === "function" ? to(now) : { ...now, ...to };
            return { ...next, terms: withMoveIn(next.terms as Terms, now.terms) };
          })
        }
      />
      {/* 누가 쓰는지가 입주를 채우면, 칸 밑에 남은 「골라 주세요」도 새로 그려 지워요. */}
      <MoveIn key={`${kind} ${ends_on}`} answers={answers} change={change} />
      {built.map((place) => (
        <Buildings
          key={place.pnu}
          answers={answers}
          change={change}
          place={place}
          address={built.length > 1 ? addresses[places.indexOf(place)] : undefined}
          warehouse={category === "warehouse"}
          asks={place === asked}
          violations={advertises === "office"}
        />
      ))}
    </Stack>
  );
}

/** 한 주소의 건물과 호: 하나에만 방향과 화장실 수를 묻고, 위반건축물은 모두에 물어요. */
function Buildings({
  answers,
  change,
  place,
  address,
  warehouse,
  asks,
  violations,
}: Asked & {
  readonly place: Place;
  readonly address: string | undefined;
  readonly warehouse: boolean;
  readonly asks: boolean;
  readonly violations: boolean;
}) {
  const t = useTranslations("sell.advertised");
  const lines = useSpaceLines(place, warehouse, (spaces) =>
    change((now) => ({
      ...now,
      places: now.places.map((other) => (other.pnu === place.pnu ? { ...other, spaces } : other)),
    })),
  );
  const one = asks ? (lines.find(({ options }) => isTold(options)) ?? lines[0]) : undefined;
  const alone = lines.length === 1 && !address;
  const entrance = one && <Entrance answers={answers} options={one.options} onChange={one.write} />;
  const marks = (
    <Stack gap="8">
      {lines.map((line) => (
        <Checkbox
          key={line.name}
          label={alone ? t("violation") : line.name}
          {...(line === lines.at(-1) && { help: t("violationWhat") })}
          checked={line.of.some((space) => space.violation_on_register === true)}
          onChange={(on) => line.change((space) => violating(space, on))}
        />
      ))}
    </Stack>
  );
  const fields = (
    <Stack gap="24">
      {entrance && (alone ? entrance : <Named name={one.name}>{entrance}</Named>)}
      {violations && (alone ? marks : <Named name={t("violationWhich")}>{marks}</Named>)}
    </Stack>
  );
  if (!one && !violations) return null;
  return address ? <Named name={address}>{fields}</Named> : fields;
}

function violating(space: Space, on: boolean): Space {
  const { violation_on_register: _before, ...rest } = space;
  return on ? { ...rest, violation_on_register: true } : rest;
}

function Entrance({
  answers,
  options,
  onChange,
}: Pick<Asked, "answers"> & {
  readonly options: Options;
  readonly onChange: (options: Options) => void;
}) {
  const t = useTranslations("sell.advertised");
  const words = useTranslations("listings");
  const lack = useLacks(answers);
  const [direction] = (options.directions ?? []) as (typeof DIRECTIONS)[number][];
  const { name, unit } = unitOf(words("fields.toilet_count"));
  return (
    <Stack gap="16">
      <Select
        above
        size="m"
        label={words("fields.directions")}
        none={t("pick")}
        options={DIRECTIONS.map((value) => ({ value, label: words(`values.directions.${value}`) }))}
        value={direction}
        onChange={(to) => onChange(withOption(options, "directions", to ? [to] : null))}
        {...lack("directions")}
      />
      <NumberField
        whole
        label={name}
        unit={unit}
        value={options.toilet_count as number | undefined}
        onChange={(to) => onChange(withOption(options, "toilet_count", to))}
        {...lack("toilet_count")}
      />
    </Stack>
  );
}
