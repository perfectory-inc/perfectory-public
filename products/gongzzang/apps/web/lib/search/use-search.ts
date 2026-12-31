"use client";

import { type Read, useRead } from "@perfectory/ui/read";
import { keepPreviousData, queryOptions } from "@tanstack/react-query";
import { debounce } from "es-toolkit";
import { useEffect, useMemo, useState } from "react";
import { fetchSearch, isUnfinished, SEARCH_PAUSE_MS, type SearchResponse } from "./data-api";

/** 치는 대로 찾아요: 잠깐 멈추면 묻고, 다음 답이 올 때까지 앞의 것을 보여요. */
export function useSearch(): {
  readonly text: string;
  readonly setText: (text: string) => void;
  /** 지금 적힌 글로 찾은 것. 지운 칸에는 앞의 것이 남지 않아요. */
  readonly found: Read<SearchResponse | undefined>;
  /** 적힌 글의 답이 아직 안 왔어요. */
  readonly loading: boolean;
} {
  const [text, setText] = useState("");
  const [query, setQuery] = useState("");
  const settle = useMemo(
    () => debounce((next: string) => isUnfinished(next) || setQuery(next.trim()), SEARCH_PAUSE_MS),
    [],
  );
  useEffect(() => () => settle.cancel(), [settle]);
  const asked = useRead(
    query === ""
      ? null
      : queryOptions({
          queryKey: ["data-api-search", query],
          queryFn: async ({ signal }) => ({ of: query, answer: await fetchSearch(query, signal) }),
          placeholderData: keepPreviousData,
        }),
  );
  const said = text.trim();
  return {
    text,
    setText: (next) => {
      setText(next);
      settle(next);
      if (!next.trim()) setQuery("");
    },
    found: asked.map((read) => read?.answer),
    loading:
      said !== query ||
      asked.match({
        waiting: () => true,
        lost: () => false,
        read: (read) => (read?.of ?? "") !== said,
      }),
  };
}
