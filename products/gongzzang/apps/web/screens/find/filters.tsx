/** @jsxImportSource @perfectory/ui */
"use client";

import { formatPriceShort } from "@perfectory/korean";
import {
  Button,
  Checkbox,
  Chip,
  ChipGroup,
  Popover,
  RangeSlider,
  Stack,
  Text,
} from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { Fragment, type ReactNode } from "react";
import {
  applyFiltersPatch,
  DEFAULT_LISTING_FILTERS,
  LISTING_FILTERS,
  type RangeValue,
} from "@/lib/listings/filters";
import { formatAreaRound } from "@/lib/listings/format";
import { changeFind, useFind } from "@/lib/listings/use-find";
import { countText, useListings } from "@/lib/listings/use-listings";
import { ChipRow } from "@/parts/ground";
import { useMapStore } from "@/stores/map";

const specOf = (name: string) => LISTING_FILTERS.find((spec) => spec.name === name);

/** 칩 하나가 고르는 것들, 매물 계약의 이름으로. */
const GROUPS = [
  { id: "deal", names: ["deal_type"] },
  { id: "kind", names: ["category"] },
  { id: "price", names: ["sale_price_krw", "deposit_krw", "monthly_rent_krw"] },
  { id: "area", names: ["area_m2", "floor_area_m2"] },
  { id: "form", names: ["form"] },
  { id: "zone", names: ["zone_code"] },
  { id: "from", names: ["transaction_method"] },
] as const;
type Name = (typeof GROUPS)[number]["names"][number];

/** 값의 말이 있는 자리: `listings.values.<묶음>.<값>`. */
const VALUES = {
  deal_type: "DealType",
  category: "Category",
  form: "Form",
  transaction_method: "TransactionMethod",
} as const;
/** 공장과 창고를 찾는 분이 고르는 용도지역의 코드. 이름은 `find.filter.zone` 에 있어요. */
const ZONES = ["UQA310", "UQA320", "UQA330", "UQB100", "UQB200", "UQA430"] as const;
const isPicked = (name: string): name is keyof typeof VALUES | "zone_code" =>
  name === "zone_code" || name in VALUES;

/** 지도 위의 조건들. 칩마다 창이 하나이고, 「필터」는 모두를 한 창에 모아요. 고르면 바로 목록과 지도에 닿아요. */
export function Filters(): React.ReactElement {
  const t = useTranslations("find.filter");
  const words = useTranslations("listings.values");
  const { filters } = useFind();
  const pyeong = useMapStore((state) => state.pyeong);
  const count = useListings().count;
  const change = (patch: Parameters<typeof applyFiltersPatch>[1]) =>
    changeFind({ filters: applyFiltersPatch(filters, patch) });

  const picked = (name: string) => (filters[name] as readonly string[] | undefined) ?? [];
  const say = (name: Name) => (value: number) =>
    name.endsWith("_krw") ? formatPriceShort(value) : formatAreaRound(value, pyeong);
  // 임대만 찾으면 매매가를, 매매만 찾으면 보증금과 월세를 묻지 않아요. 토지에는 건물의 것이 없어요.
  const asked = (name: Name) => {
    if (name in filters) return true;
    const [deal, kind] = [picked("deal_type"), picked("category")];
    if (name === "sale_price_krw") return String(deal) !== "lease";
    if (name === "deposit_krw" || name === "monthly_rent_krw") return String(deal) !== "sale";
    return !(String(kind) === "land" && (name === "form" || name === "floor_area_m2"));
  };

  const between = ([low, high]: RangeValue, words: (value: number) => string) => {
    if (low === undefined) return high === undefined ? "" : t("to", { most: words(high) });
    if (high === undefined) return t("from", { least: words(low) });
    return t("between", { least: words(low), most: words(high) });
  };

  const wordOf = (name: keyof typeof VALUES | "zone_code", value: unknown) => {
    if (name !== "zone_code")
      return words(`${VALUES[name]}.${value}` as Parameters<typeof words>[0]);
    const zone = ZONES.find((one) => one === value);
    // 주소로만 온 다른 용도지역.
    return zone ? t(`zone.${zone}`) : t("group.zone");
  };

  /** 고른 것을 칩에 적는 짧은 말. 고르지 않았으면 없어요. */
  const saidOf = (name: Name): string | undefined => {
    if (!(name in filters)) return undefined;
    if (isPicked(name)) {
      const [first, ...others] = picked(name);
      const one = wordOf(name, first);
      return others.length > 0 ? t("andMore", { one, count: others.length }) : one;
    }
    const what = name === "sale_price_krw" ? "" : `${t(`short.${name}`)} `;
    return what + between(filters[name] as RangeValue, say(name));
  };

  const draw = (name: Name): ReactNode => {
    const spec = specOf(name);
    if (!spec || !asked(name)) return null;
    if (isPicked(name)) {
      return (
        <ChipGroup
          label={t(`name.${name}`)}
          options={(name === "zone_code" ? ZONES : (spec.values ?? [])).map((value) => ({
            value: String(value),
            label: wordOf(name, value),
          }))}
          value={[...picked(name)]}
          onChange={(value) => change({ [name]: value })}
        />
      );
    }
    const [min, max] = (filters[name] as RangeValue | undefined) ?? [];
    return (
      <RangeSlider
        label={t(`name.${name}`)}
        stops={[...(spec.slider?.stops ?? [])]}
        value={{ ...(min !== undefined && { min }), ...(max !== undefined && { max }) }}
        onChange={(range) => change({ [name]: [range.min, range.max] })}
        say={say(name)}
      />
    );
  };

  const show = count ? t("show", { count: countText(count) }) : t("showAny");
  const footer = (on: boolean, reset: () => void) => (close: () => void) => (
    <>
      {on && (
        <Button size="l" color="neutral" variant="weak" onPress={reset}>
          {t("reset")}
        </Button>
      )}
      <Button block size="l" onPress={close}>
        {show}
      </Button>
    </>
  );
  const groups = GROUPS.filter(({ names }) => names.some(asked));
  const drawn = (names: readonly Name[]) => (
    <Stack gap="24">
      {names.map((name) => (
        <Fragment key={name}>{draw(name)}</Fragment>
      ))}
    </Stack>
  );
  const on = Object.keys(filters).length;
  return (
    <ChipRow label={t("label")}>
      <Popover
        wide
        title={t("label")}
        trigger={
          <Chip icon="filter" on={on > 0}>
            {on > 0 ? t("on", { count: on }) : t("label")}
          </Chip>
        }
        footer={footer(on > 0, () => changeFind({ filters: DEFAULT_LISTING_FILTERS }))}
      >
        <Stack gap="24">
          {groups.map(({ id, names }) => (
            <Stack key={id} gap="8">
              <Text typography="body-small" strong>
                {t(`group.${id}`)}
              </Text>
              {drawn(names)}
              {id === "price" && (
                <Checkbox
                  label={t("name.price_negotiable")}
                  checked={filters.price_negotiable === true}
                  onChange={(checked) => change({ price_negotiable: checked || undefined })}
                />
              )}
            </Stack>
          ))}
        </Stack>
      </Popover>
      {groups.map(({ id, names }) => {
        const said = names.map(saidOf).find(Boolean);
        const clear = Object.fromEntries(names.map((name) => [name, undefined]));
        return (
          <Popover
            key={id}
            wide
            title={t(`group.${id}`)}
            trigger={<Chip on={Boolean(said)}>{said ?? t(`group.${id}`)}</Chip>}
            footer={footer(Boolean(said), () => change(clear))}
          >
            {drawn(names)}
          </Popover>
        );
      })}
    </ChipRow>
  );
}
