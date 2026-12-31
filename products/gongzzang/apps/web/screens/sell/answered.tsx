/** @jsxImportSource @perfectory/ui */
"use client";

import { formatArea, formatPriceKrw } from "@perfectory/korean";
import { List, ListRow, type ListRowProps } from "@perfectory/ui";
import { dayLabel } from "@/features/parcel/provider-values";
import { useAddresses } from "@/lib/api/use-addresses";
import sellWords from "@/lib/i18n/messages/sell.ko.json";
import sellStepsWords from "@/lib/i18n/messages/sell-steps.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { wordOf } from "@/lib/i18n/word-of";
import {
  firstLacking,
  isAdvertised,
  STEPS,
  type Step,
  stepsOf,
  wordedAs,
} from "@/lib/listings/answers";
import { facilitiesOf, type Options } from "@/lib/listings/facilities";
import { useListingLand } from "@/lib/listings/land";
import { useOfferedParts } from "@/lib/listings/offered";
import { optionRows } from "@/lib/listings/options";
import { useDealWord } from "@/lib/listings/price";
import { type Answers, DEAL_AMOUNTS, keepsLand } from "@/lib/listings/schema";
import { movesOn, termsOf } from "@/lib/listings/terms";
import { listingWords } from "@/lib/listings/words";
import { unitOf } from "./number-field";

const useTranslations = translationsFrom(listingWords, sellWords, sellStepsWords);

/** 한 줄에 말하는 시설의 수. */
const FACTS = 4;

/** 이 물음부터는 없어도 올릴 수 있어요. */
const SPARE_FROM = STEPS.indexOf("photo");

/**
 * 적은 답을 물음마다 한 줄로. 올리기의 오른쪽과 매물 고치기가 같이 써요. `at` 은 지금 묻는 것이고, 그 뒤의 물음은 아직
 * 비어 있어요.
 */
export function Answered({
  answers,
  at = "check",
  marks = {},
  only,
  onGo,
}: {
  readonly answers: Answers;
  readonly at?: Step;
  readonly marks?: Readonly<Partial<Record<Step, ListRowProps["mark"]>>>;
  /** 이 물음들의 줄만. */
  readonly only?: (step: Step) => boolean;
  readonly onGo?: ((step: Step) => void) | undefined;
}): React.ReactElement {
  const t = useTranslations("sell.answers");
  const said = useSaid(answers);
  const now = STEPS.indexOf(at);
  const steps = stepsOf(answers)
    .filter((step): step is Exclude<Step, "check"> => step !== "check")
    .filter((step) => only?.(step) ?? true);
  // 다음 물음의 답이 있어도, 앞의 답을 고치는 동안에는 그 답을 다시 볼 수 있어요.
  const lacking = firstLacking(answers);
  return (
    <List>
      {steps.map((step) => {
        const place = STEPS.indexOf(step);
        const { value = "", note = "" } = said[step] ?? {};
        const later = place > now && !value;
        const none = place === now || later ? "" : t(place >= SPARE_FROM ? "none" : "notYet");
        const open = onGo && step !== at && !later && !(lacking && place > STEPS.indexOf(lacking));
        const mark = marks[step];
        return (
          <ListRow
            key={step}
            name={t(`names.${wordedAs(step, answers)}`)}
            title={value || none}
            empty={!value}
            current={step === at}
            {...(note && { note })}
            {...(mark && { mark })}
            {...(open && { onPress: () => onGo(step) })}
          />
        );
      })}
    </List>
  );
}

/** 가격 말고 적은 조건들, 짧은 말로: 언제 들어갈 수 있는지(`moves`)와 나머지(`deal`). */
function useTerms(answers: Answers): Readonly<Record<"moves" | "deal", readonly string[]>> {
  const t = useTranslations("sell");
  const words = useTranslations("listings.values");
  const { occupancy, leaseback, equipment_included: equipment, ...terms } = termsOf(answers);
  const from = movesOn(terms);
  const said = (some: readonly unknown[]) => some.filter((term) => typeof term === "string");
  return {
    moves: said([
      occupancy && words(`OccupancyKind.${occupancy.kind}`),
      from &&
        (from === "now"
          ? words("MoveInType.immediate")
          : t("answers.from", { day: dayLabel(from) })),
      terms.move_in_negotiable && t("terms.moveInAsk"),
    ]),
    deal: said([leaseback && t("terms.leaseback"), equipment && t("terms.equipment")]),
  };
}

/** 적은 시설들, 같은 것은 한 번만: 중개 매물이 꼭 말할 것(`entrance`)과 나머지(`rest`). */
function useFacts({ places }: Answers): Readonly<Record<"entrance" | "rest", readonly string[]>> {
  const words = useTranslations("listings");
  const yes = words("yes");
  const facilities = places.flatMap((place) => [
    ...(place.spaces ?? []).map(facilitiesOf),
    place.utilities as Options,
  ]);
  const factsOf = (options: Options) =>
    optionRows(options, (key) => wordOf(words, key) ?? null, yes).map(([label, value]) => {
      const { name, unit = "" } = unitOf(label);
      return value === yes ? name : `${name} ${value}${unit}`;
    });
  const all = (some: (options: Options) => Options) => [
    ...new Set(facilities.flatMap((options) => factsOf(some(options)))),
  ];
  return {
    entrance: all(({ directions, toilet_count }) => ({ directions, toilet_count })),
    // 업종은 여기서 묻지 않고, 답에는 이름 없이 코드만 있어요.
    rest: all(
      ({ directions: _direction, toilet_count: _toilets, industry_codes: _codes, ...rest }) => rest,
    ),
  };
}

/** 적은 값: 매매가, 또는 보증금과 월세. 하나만 적었거나 없다고 한 것은 이름을 붙여 말해요. */
function usePrice({ deal_type, ...answers }: Answers): string {
  const t = useTranslations("sell.answers");
  const words = useTranslations("listings");
  const said = (deal_type ? DEAL_AMOUNTS[deal_type] : []).flatMap((field) => {
    const won = answers[field];
    return won === null ? [] : [{ field, won, price: formatPriceKrw(won) }];
  });
  const [first, second] = said;
  if (deal_type === "sale") return first?.price ?? "";
  if (first?.won && second?.won) {
    return words("card.leasePrice", { deposit: first.price, rent: second.price });
  }
  return said
    .map(({ field, won, price }) => `${words(`fields.${field}`)} ${won === 0 ? t("free") : price}`)
    .join(" · ");
}

type Said = Partial<Record<Step, { readonly value: string; readonly note?: string }>>;

const when = (yes: boolean, word: string) => (yes ? word : "");

/** 중개 매물이 꼭 말하는 것과 나머지 조건·시설. */
function useTold(answers: Answers): Readonly<Record<"advertised" | "facts", readonly string[]>> {
  const t = useTranslations("sell.advertised");
  const terms = useTerms(answers);
  const told = useFacts(answers);
  const must = [...terms.moves, ...told.entrance];
  const rest = [...terms.deal, ...told.rest];
  if (!isAdvertised(answers)) return { advertised: [], facts: [...must, ...rest] };
  const violates = answers.places.some(({ spaces }) =>
    spaces?.some((space) => space.violation_on_register),
  );
  return { advertised: [...(violates ? [t("violation")] : []), ...must], facts: rest };
}

function useSaid(answers: Answers): Said {
  const t = useTranslations("sell");
  const words = useTranslations("listings");
  const { category, deal_type, places, photos, description, visibility } = answers;
  const scope = answers.scope === "unsaid" ? null : answers.scope;
  const addresses = useAddresses(places);
  const spaces = places.flatMap((place) => place.spaces ?? [{ pnu: place.pnu }]);
  const land = useListingLand({
    parcels: places.map(({ pnu }) => ({ pnu })),
    spaces: category === "land" ? [] : spaces,
    excluded_place_ids: [...answers.kept],
  }).land;
  const [part = "", ...parts] = useOfferedParts(spaces)(spaces).map(({ name }) => name);
  const landToo = category === "land" || keepsLand(answers);
  const price = usePrice(answers);
  const dealOf = useDealWord();
  const { advertised, facts } = useTold(answers);
  const fee = termsOf(answers).management_fee_krw;
  return {
    kind: {
      value: [
        category && words(`values.Category.${category}`),
        deal_type && dealOf({ deal_type, monthly_rent_krw: answers.monthly_rent_krw }),
      ]
        .filter(Boolean)
        .join(" · "),
    },
    address: {
      value: addresses[0] ?? "",
      note: [
        landToo && land?.total_m2 && formatArea(land.total_m2),
        places.length > 1 && t("answers.others", { count: places.length - 1 }),
      ]
        .filter(Boolean)
        .join(" · "),
    },
    scope: {
      value: wordOf(t, `scope.${deal_type}.${scope}`) ?? "",
    },
    part: {
      value:
        parts.length > 2
          ? words("offered.andOthers", { name: part, count: parts.length })
          : [part, ...parts].join(", "),
    },
    price: {
      value: price,
      note: [
        fee !== undefined && t("answers.fee", { price: formatPriceKrw(fee) }),
        answers.price_negotiable && price && t("answers.negotiable"),
      ]
        .filter(Boolean)
        .join(" · "),
    },
    advertised: { value: advertised.join(" · ") },
    photo: { value: photos.length > 0 ? t("answers.photos", { count: photos.length }) : "" },
    text: { value: description.trim() },
    // 처음부터 골라 둔 답이라, 바로 앞에서 꼭 답할 것까지 답한 뒤에 보여요.
    open: { value: when(price !== "", words(`values.Visibility.${visibility}`)) },
    facility: {
      value: [
        ...facts.slice(0, FACTS),
        facts.length > FACTS && t("answers.more", { count: facts.length - FACTS }),
      ]
        .filter(Boolean)
        .join(" · "),
    },
  };
}
