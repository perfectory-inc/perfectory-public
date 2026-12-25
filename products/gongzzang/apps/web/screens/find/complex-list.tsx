/** @jsxImportSource @perfectory/ui */
"use client";

import { formatNumber } from "@perfectory/korean";
import { type PanelCard, type PanelProps, Result, Skeleton, Stack, Text } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { type ComplexIndex, complexIndexQuery, wholeSquareMetres } from "@/lib/api/complexes";
import {
  COMPLEX_VALUES_NAMESPACE,
  complexKindLabel,
  developmentStageLabel,
  stated,
} from "@/lib/complexes/wire-values";
import { formatAreaWide } from "@/lib/listings/format";
import { fetchComplexCounts } from "@/lib/listings/platform";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { Seen, Split } from "@/parts/card";
import { useMapStore } from "@/stores/map";
import { Failed } from "./listing-list";

type Complex = ComplexIndex["complexes"][number];
type Cards = NonNullable<PanelProps["cards"]>;

/** 한 번에 그리는 단지의 수. 끝까지 굴리면 그만큼 더 그려요. */
const STEP = 30;

/** 지도에 보이는 산업단지, 넓은 것부터. 단지와 그 안의 구역이 같이 보이면 단지 하나로 세고, 지도가 없으면 전국이에요. */
export function useComplexesInSight() {
  const seen = useMapStore((state) => state.complexes);
  const mapless = useMapStore((state) => state.box === null);
  const read = useQuery(complexIndexQuery);
  const inSight = (complexes: readonly Complex[]) => {
    const ids = seen && new Set(seen);
    const shown = ids ? complexes.filter((one) => ids.has(one.complex_id)) : complexes;
    const codes = new Set(shown.map((one) => one.official_complex_code));
    return shown
      .filter(({ parent_official_complex_code: parent }) => !parent || !codes.has(parent))
      .map((one) => ({ ...one, area_m2: wholeSquareMetres(one.official_area_sqm) }))
      .sort((a, b) => (b.area_m2 ?? -1) - (a.area_m2 ?? -1));
  };
  const known = seen !== null || mapless;
  return { read, complexes: known && read.data ? inSight(read.data.complexes) : undefined };
}

/** 단지에 나온 매물의 수. 구역으로 나눠 그린 단지는 구역의 것을 더해요. 아직 모르면 null. */
export function useComplexCounts(): (
  one: Pick<Complex, "complex_id" | "part_complex_ids">,
) => number | null {
  const counts = useQuery({
    queryKey: ["listing-count", "complexes"],
    queryFn: ({ signal }) => fetchComplexCounts(signal),
    staleTime: 60_000,
  }).data;
  return ({ complex_id, part_complex_ids }) =>
    counts
      ? [complex_id, ...(part_complex_ids ?? [])].reduce(
          (sum, id) => sum + (counts.get(id) ?? 0),
          0,
        )
      : null;
}

/** 지도에 보이는 산업단지들: 판의 회색 몸통. */
export function useComplexCards(): { readonly cards: Cards; readonly failed: boolean } {
  const t = useTranslations("find.list");
  const tComplex = useTranslations("find.complex");
  const tValues = useTranslations(COMPLEX_VALUES_NAMESPACE);
  const pyeong = useMapStore((state) => state.pyeong);
  const { stack, open } = usePanelStack();
  const { read, complexes } = useComplexesInSight();
  const countOf = useComplexCounts();
  const [shown, setShown] = useState(STEP);
  const opened = stack.entries.findLast(({ kind }) => kind === "complex")?.id;
  const failed = read.isLoadingError;

  const cardOf = (one: Complex & { area_m2: number | null }): PanelCard => {
    const count = countOf(one);
    const listings = count !== null && count > 0 && t("count", { count: formatNumber(count) });
    return {
      id: one.complex_id,
      label: [one.name, listings].filter(Boolean).join(", "),
      current: one.complex_id === opened,
      onPress: () => open({ kind: "complex", id: one.complex_id, view: "summary" }),
      children: (
        <Stack gap="4">
          <Text typography="caption" color="secondary">
            <Split items={[complexKindLabel(tValues, one.kind), stated(one.address_text)]} />
          </Text>
          <Stack row between gap="8">
            <Text typography="title-small">{one.name}</Text>
            {listings && (
              <Text typography="body-small" color="brand" strong>
                {listings}
              </Text>
            )}
          </Stack>
          <Text typography="body-small">
            <Split
              items={[
                one.area_m2 !== null &&
                  tComplex("areaOf", { area: formatAreaWide(one.area_m2, pyeong) }),
                developmentStageLabel(tValues, one.development_stage),
              ]}
            />
          </Text>
          {count === 0 && (
            <Text typography="caption" color="tertiary">
              {tComplex("listings.none.all")}
            </Text>
          )}
        </Stack>
      ),
    };
  };
  const items = ((): PanelCard[] => {
    if (failed) return [{ id: "failed", children: <Failed again={() => void read.refetch()} /> }];
    if (!complexes) return [];
    if (complexes.length === 0) {
      const none = <Result title={t("noComplexes")} description={t("noComplexesWhat")} />;
      return [{ id: "none", children: none }];
    }
    const cards = complexes.slice(0, shown).map(cardOf);
    if (complexes.length <= shown) return cards;
    const more = (
      <Seen key={shown} onSeen={() => setShown(shown + STEP)}>
        <Skeleton size="block" />
      </Seen>
    );
    return [...cards, { id: "more", children: more }];
  })();
  return {
    failed,
    cards: {
      title: complexes ? t("complexCount", { count: complexes.length }) : t("complexes"),
      loading: !failed && !complexes,
      items,
    },
  };
}
