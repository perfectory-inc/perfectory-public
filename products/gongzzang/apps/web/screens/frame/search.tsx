/** @jsxImportSource @perfectory/ui */
"use client";

import { type IconName, SearchSuggest, toast } from "@perfectory/ui";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { debounce } from "es-toolkit";
import type { Route } from "next";
import { usePathname, useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useEffect, useMemo, useState } from "react";
import { g1Codec } from "@/lib/panel/codec";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { ROUTES } from "@/lib/routes";
import {
  fetchPlace,
  fetchSearch,
  type HitTarget,
  isUnfinished,
  lotTarget,
  nameTarget,
  placeTarget,
  SEARCH_PAUSE_MS,
  type SearchResponse,
} from "@/lib/search/data-api";
import { useListingsStore } from "@/stores/listings";

type Found = { id: string; icon: IconName; label: string; target: HitTarget };

const ICONS: Record<string, IconName> = { complex: "factory", region: "map", factory: "factory" };

/** 찾은 것을 묶음으로: 산업단지와 지역이 먼저, 주소는 그다음이에요. */
function groupsOf(found: SearchResponse, title: (kind: string) => string) {
  const lots = (matched: "exact" | "similar") =>
    found.lots
      .filter((lot) => lot.matched === matched)
      .map(
        (lot): Found => ({
          id: `lot:${lot.pnu}`,
          icon: "locate",
          label: lot.label,
          target: lotTarget(lot),
        }),
      );
  return [
    ...found.groups.map(({ kind, hits }) => ({
      title: title(kind),
      items: hits.map(
        (hit): Found => ({
          id: `name:${hit.name_id}`,
          icon: ICONS[kind] ?? "locate",
          label: hit.display_name,
          target: nameTarget(hit),
        }),
      ),
    })),
    { title: title("lot"), items: lots("exact") },
    { title: title("lotSimilar"), items: lots("similar") },
  ];
}

/** 머리의 찾기: 고른 것의 판을 열거나 지도를 그리로 옮겨요. 지도가 아닌 화면에서는 지도로 가요. */
export function Search(): React.ReactElement {
  const t = useTranslations("frame.search");
  const router = useRouter();
  const onMap = usePathname() === ROUTES.listings.index;
  const { push } = usePanelStack();
  const focusMap = useListingsStore((state) => state.focusMap);
  const [text, setText] = useState("");
  const [query, setQuery] = useState("");
  const settle = useMemo(
    () => debounce((next: string) => isUnfinished(next) || setQuery(next.trim()), SEARCH_PAUSE_MS),
    [],
  );
  useEffect(() => () => settle.cancel(), [settle]);
  const results = useQuery({
    queryKey: ["data-api-search", query],
    queryFn: ({ signal }) => fetchSearch(query, signal),
    placeholderData: keepPreviousData,
    enabled: query !== "",
  });
  const groups =
    query && results.data
      ? groupsOf(results.data, (kind) => (t.has(`group.${kind}`) ? t(`group.${kind}`) : kind))
      : [];

  const pick = async (id: string) => {
    let target = groups.flatMap(({ items }) => items).find((item) => item.id === id)?.target;
    setText("");
    setQuery("");
    if (target && "place" in target) {
      target = await fetchPlace(target.place).then(placeTarget, () => null);
    }
    if (!target || "place" in target) {
      return toast(t("unavailable"), { done: false });
    }
    if ("focus" in target) {
      focusMap(target.focus);
      if (!onMap) router.push(ROUTES.listings.index as Route);
      return;
    }
    if (onMap) return push(target.panel);
    const opened = new URLSearchParams({ p: g1Codec.serialize({ v: 1, entries: [target.panel] }) });
    router.push(`${ROUTES.listings.index}?${opened}` as Route);
  };

  return (
    <SearchSuggest
      label={t("label")}
      value={text}
      onChange={(next) => {
        setText(next);
        settle(next);
        // 지운 칸에 앞의 것이 남지 않아요.
        if (!next.trim()) setQuery("");
      }}
      groups={groups}
      loading={results.isFetching || text.trim() !== query}
      none={t(results.isError ? "failed" : "empty")}
      onPick={(id) => void pick(id)}
    />
  );
}
