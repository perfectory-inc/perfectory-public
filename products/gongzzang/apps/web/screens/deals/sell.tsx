/** @jsxImportSource @perfectory/ui */
"use client";

import { useQuery } from "@tanstack/react-query";
import dynamic from "next/dynamic";
import { useSearchParams } from "next/navigation";
import { useTranslations } from "next-intl";
import { useEffect } from "react";
import { dealNoticeQuery, dealQuery } from "@/lib/data/deals";
import { fetchNewestListing, newestListingKey } from "@/lib/listings/mutations";
import { WaitingPanel } from "../frame/waiting-panel";
import { useSellOut } from "../me/way-out";
import { AskingBoard } from "../sell/asking-board";
import { useMyListings } from "../sell/use-my-listings";
import { areRead, Before } from "./before";
import { isEntrustable } from "./entrustable";

// 매물과 의뢰를 읽는 동안에는 물음들이 없어도 돼요.
const Ask = dynamic(() => import("./sell-ask").then((loaded) => loaded.Ask), {
  loading: Opening,
});

function Opening() {
  const t = useTranslations("deals.agent");
  return (
    <AskingBoard onMap={false}>
      <WaitingPanel
        title={t("title")}
        way={useSellOut()}
        read={{ loading: true, failed: false, again: () => {} }}
      />
    </AskingBoard>
  );
}

const heldQuery = (id: string) => ({
  queryKey: newestListingKey(id),
  queryFn: () => fetchNewestListing(id),
});

/**
 * 중개 맡기기(`/me/agent`). `?listing=` 은 맡길 내 매물, `?edit=` 는 그 의뢰를 고치기, `?like=` 는 끝난 의뢰의
 * 답으로 다시 맡기기예요.
 */
export function Agent(): React.ReactElement {
  const t = useTranslations("deals.agent");
  const asked = useSearchParams();
  const way = useSellOut();
  const edit = asked.get("edit");
  const from = edit ?? asked.get("like");
  const given = asked.get("listing");
  const notice = useQuery(dealNoticeQuery());
  const base = useQuery({ ...dealQuery(from ?? ""), enabled: from !== null });
  const mine = useMyListings("own", from === null);
  const { hasNextPage, isFetching, isError, fetchNextPage } = mine;
  // 고를 수 있는 매물을 모두 보여야 해서 끝까지 읽어요.
  useEffect(() => {
    if (hasNextPage && !isFetching && !isError) void fetchNextPage();
  }, [hasNextPage, isFetching, isError, fetchNextPage]);
  const id = base.data?.request.listing_id ?? given;
  const one = useQuery({ ...heldQuery(id ?? ""), enabled: id !== null });

  const more = hasNextPage && !isError;
  const reads = [from === null ? mine : base, ...(id === null ? [] : [one])];
  if (!notice.data || !areRead(reads) || more || (from !== null && !base.data)) {
    return <Before title={t("title")} way={way} notice={notice} reads={reads} going={more} />;
  }
  const held = one.data ? [one.data] : [];
  const all = mine.data?.pages.flatMap(({ items }) => items).filter(isEntrustable) ?? [];
  return (
    <Ask
      key={`${from}:${given}`}
      notice={notice.data}
      mine={from === null ? all : held}
      deal={base.data}
      held={held.find(isEntrustable)}
      editing={edit !== null}
    />
  );
}
