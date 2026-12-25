"use client";

import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { debounce } from "es-toolkit";
import { useEffect, useMemo, useState } from "react";
import {
  fetchPlace,
  fetchSearch,
  type HitTarget,
  isUnfinished,
  placeTarget,
  SEARCH_PAUSE_MS,
  type SearchResponse,
} from "./data-api";

/** 치는 대로 찾아요: 잠깐 멈추면 묻고, 다음 답이 올 때까지 앞의 것을 보여요. */
export function useSearch(): {
  readonly text: string;
  readonly setText: (text: string) => void;
  /** 지금 적힌 글로 찾은 것. 지운 칸에는 앞의 것이 남지 않아요. */
  readonly found: SearchResponse | undefined;
  readonly loading: boolean;
  readonly failed: boolean;
} {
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
  return {
    text,
    setText: (next) => {
      setText(next);
      settle(next);
      if (!next.trim()) setQuery("");
    },
    found: query ? results.data : undefined,
    loading: results.isFetching || text.trim() !== query,
    failed: results.isError,
  };
}

/** 고른 것이 가리키는 판이나 자리. 장소의 이름은 그 장소를 읽어야 알아요. 갈 수 없으면 `null`. */
export async function targetOf(target: HitTarget): Promise<Exclude<HitTarget, { place: string }>> {
  const read =
    target && "place" in target
      ? await fetchPlace(target.place).then(placeTarget, () => null)
      : target;
  return read && "place" in read ? null : read;
}
