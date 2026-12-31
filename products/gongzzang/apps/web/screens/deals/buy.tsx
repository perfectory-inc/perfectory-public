/** @jsxImportSource @perfectory/ui */
"use client";

import { Read, useRead } from "@perfectory/ui/read";
import type { Route } from "next";
import dynamic from "next/dynamic";
import { useRouter, useSearchParams } from "next/navigation";
import { useTranslations } from "next-intl";
import { useEffect, useState } from "react";
import { dealNoticeQuery, dealQuery, useMyDeal } from "@/lib/data/deals";
import { ROUTES } from "@/lib/routes";
import { ReadPanel } from "../frame/read-panel";
import { useWayOut } from "../me/way-out";
import { BeforeAsking } from "../sell/asking-board";
import { Opening } from "./before";
import { isOpenBuy } from "./conditions";
import { memberQuery } from "./draft";
import { Closed } from "./terms";

// 의뢰를 읽는 동안에는 물음들이 없어도 돼요.
const Ask = dynamic(() => import("./buy-ask").then((loaded) => loaded.Ask), {
  loading: () => <Opening of="help" />,
});

const none = () => undefined;

/**
 * 공장 찾기 도움받기(`/me/help`). 찾고 있는 의뢰가 있으면 그 의뢰를 보여요. `?more` 는 하나 더, `?edit=` 는 그
 * 의뢰를 고치기, `?like=` 는 끝난 의뢰의 조건으로 새로 의뢰하기예요.
 */
export function Help(): React.ReactElement {
  const title = useTranslations("deals.help")("title");
  const router = useRouter();
  const asked = useSearchParams();
  const way = useWayOut(undefined, ROUTES.listings.index);
  const edit = asked.get("edit");
  const from = edit ?? asked.get("like");
  const fresh = from === null && !asked.has("more");
  const notice = useRead(dealNoticeQuery());
  const me = useRead(memberQuery);
  const base = useRead(from === null ? null : dealQuery(from));
  const open = useMyDeal(isOpenBuy, fresh).map((deal) => deal?.request_id ?? null);
  // 들어올 때 한 번만 봐요: 방금 보낸 의뢰로 끌려가지 않아요.
  const [there, setThere] = useState<string | null>();
  const first = open.match<typeof there>({ waiting: none, lost: none, read: (id) => id });
  if (there === undefined && first !== undefined) setThere(first);
  useEffect(() => {
    if (there) router.replace(ROUTES.me.deal(there) as Route);
  }, [there, router]);
  // 그 의뢰로 가는 동안은 아직 기다리는 것이에요.
  const read = there
    ? Read.waiting
    : Read.all({ notice, me, base, open }).map((all) => (all.base === null ? null : all));

  return (
    <ReadPanel title={title} way={way} read={read} board={BeforeAsking}>
      {({ notice, me: { member_id }, base }) =>
        notice ? (
          <Ask
            key={from ?? "new"}
            member={member_id}
            notice={notice}
            from={base}
            editing={edit !== null}
          />
        ) : (
          <BeforeAsking>
            <Closed title={title} way={way} />
          </BeforeAsking>
        )
      }
    </ReadPanel>
  );
}
