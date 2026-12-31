/** @jsxImportSource @perfectory/ui */
"use client";

import { useQuery } from "@tanstack/react-query";
import type { Route } from "next";
import dynamic from "next/dynamic";
import { useRouter, useSearchParams } from "next/navigation";
import { useEffect, useState } from "react";
import { dealNoticeQuery, dealQuery, useDeals } from "@/lib/data/deals";
import dealsWords from "@/lib/i18n/messages/deals.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { ROUTES } from "@/lib/routes";
import { useWayOut } from "../me/way-out";
import { areRead, Before, Opening } from "./before";
import { isOpenBuy } from "./conditions";
import { memberQuery } from "./draft";

const useTranslations = translationsFrom(dealsWords);

// 의뢰를 읽는 동안에는 물음들이 없어도 돼요.
const Ask = dynamic(() => import("./buy-ask").then((loaded) => loaded.Ask), {
  loading: () => <Opening of="help" />,
});

/**
 * 공장 찾기 도움받기(`/me/help`). 찾고 있는 의뢰가 있으면 그 의뢰를 보여요. `?more` 는 하나 더, `?edit=` 는 그
 * 의뢰를 고치기, `?like=` 는 끝난 의뢰의 조건으로 새로 의뢰하기예요.
 */
export function Help(): React.ReactElement {
  const t = useTranslations("deals.help");
  const router = useRouter();
  const asked = useSearchParams();
  const way = useWayOut(undefined, ROUTES.listings.index);
  const edit = asked.get("edit");
  const from = edit ?? asked.get("like");
  const fresh = from === null && !asked.has("more");
  const notice = useQuery(dealNoticeQuery());
  const base = useQuery({ ...dealQuery(from ?? ""), enabled: from !== null });
  const deals = useDeals(fresh);
  const me = useQuery(memberQuery);
  // 들어올 때 한 번만 봐요: 방금 보낸 의뢰로 끌려가지 않아요.
  const [there, setThere] = useState<string | null>();
  if (there === undefined && deals.data) {
    setThere(deals.data.pages.flatMap(({ items }) => items).find(isOpenBuy)?.request_id ?? null);
  }
  useEffect(() => {
    if (there) router.replace(ROUTES.me.deal(there) as Route);
  }, [there, router]);

  const reads = [me, ...(fresh ? [deals] : []), ...(from === null ? [] : [base])];
  const { data } = base;
  if (!notice.data || !me.data || !areRead(reads) || there || (from !== null && !data)) {
    return (
      <Before title={t("title")} way={way} notice={notice} reads={reads} going={Boolean(there)} />
    );
  }
  return (
    <Ask
      key={from ?? "new"}
      member={me.data.member_id}
      notice={notice.data}
      from={data}
      editing={edit !== null}
    />
  );
}
