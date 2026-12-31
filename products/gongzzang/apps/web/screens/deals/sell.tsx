/** @jsxImportSource @perfectory/ui */
"use client";

import { Read, useRead, useWhole } from "@perfectory/ui/read";
import dynamic from "next/dynamic";
import { useSearchParams } from "next/navigation";
import { useTranslations } from "next-intl";
import { dealNoticeQuery, dealQuery } from "@/lib/data/deals";
import { myListingsQuery, newestListingQuery } from "@/lib/listings/mutations";
import { ReadPanel } from "../frame/read-panel";
import { useSellOut } from "../me/way-out";
import { BeforeAsking } from "../sell/asking-board";
import { Opening } from "./before";
import { memberQuery } from "./draft";
import { isEntrustable } from "./entrustable";
import { Closed } from "./terms";

// 매물과 의뢰를 읽는 동안에는 물음들이 없어도 돼요.
const Ask = dynamic(() => import("./sell-ask").then((loaded) => loaded.Ask), {
  loading: () => <Opening of="agent" />,
});

const none = () => undefined;

/**
 * 중개 맡기기(`/me/agent`). `?listing=` 은 맡길 내 매물, `?edit=` 는 그 의뢰를 고치기, `?like=` 는 끝난 의뢰의
 * 답으로 다시 맡기기예요.
 */
export function Agent(): React.ReactElement {
  const title = useTranslations("deals.agent")("title");
  const asked = useSearchParams();
  const way = useSellOut();
  const edit = asked.get("edit");
  const from = edit ?? asked.get("like");
  const given = asked.get("listing");
  const notice = useRead(dealNoticeQuery());
  const me = useRead(memberQuery);
  const base = useRead(from === null ? null : dealQuery(from));
  // 고를 수 있는 매물을 모두 보여야 해서 끝까지 읽어요.
  const mine = useWhole(from === null ? myListingsQuery("own") : null);
  const of = base.match({ waiting: none, lost: none, read: (deal) => deal?.request.listing_id });
  const id = of ?? given;
  const one = useRead(id === null ? null : newestListingQuery(id));
  const read = Read.all({ notice, me, base, mine, one }).map((all) =>
    all.base === null ? null : all,
  );

  return (
    <ReadPanel title={title} way={way} read={read} board={BeforeAsking}>
      {({ notice, me: { member_id }, base, mine, one }) => {
        const held = one ? [one] : [];
        const all = mine?.flatMap(({ items }) => items).filter(isEntrustable);
        return notice ? (
          <Ask
            key={`${from}:${given}`}
            member={member_id}
            notice={notice}
            mine={all ?? held}
            deal={base}
            held={held.find(isEntrustable)}
            editing={edit !== null}
          />
        ) : (
          <BeforeAsking>
            <Closed title={title} way={way} />
          </BeforeAsking>
        );
      }}
    </ReadPanel>
  );
}
