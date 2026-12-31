/** @jsxImportSource @perfectory/ui */
"use client";

import { formatNumber } from "@perfectory/korean";
import { type PanelCard, type PanelProps, Result, Skeleton, Stack, Text } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { type ReactNode, useState } from "react";
import { type ComplexIndex, complexIndexQuery, wholeSquareMetres } from "@/lib/api/complexes";
import { complexKindLabel, developmentStageLabel, stated } from "@/lib/complexes/wire-values";
import findComplexListWords from "@/lib/i18n/messages/find-complex-list.ko.json";
import findListWords from "@/lib/i18n/messages/find-list.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { formatAreaWide } from "@/lib/listings/format";
import { fetchComplexCounts } from "@/lib/listings/platform";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { HeartRoom, Seen, Split } from "@/parts/card";
import { useMapStore } from "@/stores/map";
import { Failed } from "./listing-list";

const useTranslations = translationsFrom(findComplexListWords, findListWords);

type Complex = ComplexIndex["complexes"][number];
type Cards = NonNullable<PanelProps["cards"]>;
type CardMore = { readonly onPress?: () => void; readonly side?: ReactNode };

const areaOf = (one: Complex) => wholeSquareMetres(one.official_area_sqm);

/** 한 번에 그리는 단지의 수. 끝까지 굴리면 그만큼 더 그려요. */
const STEP = 30;

/** 지도에 보이는 산업단지, 넓은 것부터. 단지와 그 안의 구역이 같이 보이면 단지 하나로 세고, 지도에 못 그리면 전국이에요. */
export function useComplexesInSight() {
  const seen = useMapStore((state) => state.complexes);
  const read = useQuery(complexIndexQuery);
  const inSight = (complexes: readonly Complex[]) => {
    const ids = seen && new Set(seen);
    const shown = ids ? complexes.filter((one) => ids.has(one.complex_id)) : complexes;
    const codes = new Set(shown.map((one) => one.official_complex_code));
    return shown
      .filter(({ parent_official_complex_code: parent }) => !parent || !codes.has(parent))
      .sort((a, b) => (areaOf(b) ?? -1) - (areaOf(a) ?? -1));
  };
  return {
    read,
    complexes: seen !== undefined && read.data ? inSight(read.data.complexes) : undefined,
  };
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

/** 목록의 산업단지 하나. 누르면 그 판이 열려요. */
export function useComplexCard(): (one: Complex, more?: CardMore) => PanelCard {
  const t = useTranslations("find.complex");
  const tList = useTranslations("find.list");
  const pyeong = useMapStore((state) => state.pyeong);
  const countOf = useComplexCounts();
  const { stack, open } = usePanelStack();
  const opened = stack.entries.findLast(({ kind }) => kind === "complex")?.id;
  return (one, { onPress, side } = {}) => {
    const area = areaOf(one);
    const count = countOf(one);
    const listings = count !== null && count > 0 && tList("count", { count: formatNumber(count) });
    // 오른쪽에 하트가 있으면 매물의 수는 면적 옆에 적어요.
    const apart = !side && listings;
    return {
      id: one.complex_id,
      label: [one.name, listings].filter(Boolean).join(", "),
      current: one.complex_id === opened,
      onPress: () => {
        open({ kind: "complex", id: one.complex_id, view: "summary" });
        onPress?.();
      },
      ...(side && { side }),
      children: (
        <Stack row gap="12" align="start">
          <Stack gap="4" grow>
            <Text typography="caption" color="secondary">
              <Split items={[complexKindLabel(one.kind), stated(one.address_text)]} />
            </Text>
            <Stack row between gap="8">
              <Text typography="title-small">{one.name}</Text>
              {apart && (
                <Text typography="body-small" color="brand" strong>
                  {apart}
                </Text>
              )}
            </Stack>
            <Text typography="body-small">
              <Split
                items={[
                  area !== null && t("areaOf", { area: formatAreaWide(area, pyeong) }),
                  side ? listings : developmentStageLabel(one.development_stage),
                ]}
              />
            </Text>
            {count === 0 && (
              <Text typography="caption" color="tertiary">
                {t("listings.none.all")}
              </Text>
            )}
          </Stack>
          {side && <HeartRoom />}
        </Stack>
      ),
    };
  };
}

/** 지도에 보이는 산업단지들: 판의 회색 몸통. */
export function useComplexCards(): { readonly cards: Cards; readonly failed: boolean } {
  const t = useTranslations("find.list");
  const cardOf = useComplexCard();
  const { read, complexes } = useComplexesInSight();
  const [shown, setShown] = useState(STEP);
  const failed = read.isLoadingError;

  const items = ((): PanelCard[] => {
    if (failed) return [{ id: "failed", children: <Failed again={() => void read.refetch()} /> }];
    if (!complexes) return [];
    if (complexes.length === 0) {
      const none = <Result title={t("noComplexes")} description={t("noComplexesWhat")} />;
      return [{ id: "none", children: none }];
    }
    const cards = complexes.slice(0, shown).map((one) =>
      // 지도에 보이는 단지라 지도는 그대로 둬요.
      cardOf(one, { onPress: () => useMapStore.setState({ pressed: { id: one.complex_id } }) }),
    );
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
