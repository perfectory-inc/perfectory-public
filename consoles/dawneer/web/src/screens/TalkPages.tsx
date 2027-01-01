/** @jsxImportSource @perfectory/ui */
import { formatAgo, formatDay } from "@perfectory/korean";
import { Badge, Card, type Column, Count, Grid, SearchField, SegmentedControl, Select, Stack, Text, TextButton } from "@perfectory/ui";
import { useConversationNews } from "@perfectory/ui/news";
import { type InfiniteData, useQueryClient } from "@tanstack/react-query";
import { useRouter } from "next/navigation";
import { useRef, useState } from "react";

import { type Conversation, type PageConversation, staffConversation } from "@perfectory/platform/member";
import type { SessionInfo } from "../api/session";
import { SIDE, sideOf } from "../lib/deals";
import { lastText, listingName, talkOf, talkUnread } from "../lib/talk";
import { Talk } from "./Talk";
import { staffConversationOptions, staffConversationsInfiniteOptions } from "@perfectory/platform/member/query";
import { usePages, useRead } from "@perfectory/ui/read";
import { paged, readNow, rowsOf } from "../lib/asks";
import { talkNews } from "../lib/useTalk";
import { Screen } from "../parts/Screen";
import { Listed } from "../parts/Shown";

/** The lists of the 의뢰 menu. */
export function DealTabs({ current }: { current: "deals" | "talks" | "held" }) {
  const router = useRouter();
  return (
    <SegmentedControl
      label="볼 것"
      value={current}
      items={[
        { value: "deals", label: "의뢰" },
        { value: "talks", label: "대화" },
        { value: "held", label: "맡은 매물" },
      ]}
      onChange={(to) => {
        router.push(`/${to}`);
      }}
    />
  );
}

/** The brokerage's conversations, of requests and of listings together. */
export function TalksPage({ me }: { me: SessionInfo }) {
  const [shown, setShown] = useState<{ unread?: "yes" | undefined; mine?: "yes" | undefined; q: string }>({ q: "" });
  const show = (change: Partial<typeof shown>) => setShown({ ...shown, ...change });
  const query = { ...(shown.unread && { unread: true }), ...(shown.mine && { mine: true }), ...(shown.q && { q: shown.q }) };
  const queries = useQueryClient();
  const asked = staffConversationsInfiniteOptions({ query });
  const { queryKey } = asked;
  const read = usePages(paged(asked));
  const again = () => void queries.invalidateQueries({ queryKey });
  // One after another: an answer that came late would put back what was.
  const turn = useRef<Promise<void>>(Promise.resolve());
  /** Reads again the one that changed alone: staff's every look goes on the audit record, with all it showed. */
  const readOne = async (id: string) => {
    const { data: now } = await staffConversation({ path: { conversation_id: id } });
    queries.setQueryData<InfiniteData<PageConversation>>(queryKey, (had) => had && { ...had, pages: withChanged(had.pages, now) });
  };
  useConversationNews(talkNews, (changed, _now, heard) => {
    // What the other side read is not in the list.
    if (heard && !heard.mine) return;
    // Whether one is among those picked the service says.
    if (changed && queries.getQueryData(queryKey) && !queries.isFetching({ queryKey, exact: true }) && Object.keys(query).length === 0)
      turn.current = turn.current.then(() => readOne(changed)).catch(again);
    else again();
  });
  return (
    <Screen title="대화" note="마지막 글이 새것인 대화가 위에 있습니다." beside={<DealTabs current="talks" />}>
      <Card gap="16">
        <Stack row wrap gap="8">
          <SearchField label="이름, 주소, 의뢰 번호" value={shown.q} onSearch={(q) => show({ q })} />
          <Select
            label="글"
            none="모두"
            value={shown.unread}
            options={[{ value: "yes", label: "안 읽은 것만" }]}
            onChange={(unread) => show({ unread })}
          />
          {me.can.includes("staffSendMessage") && (
            <Select
              label="맡은 사람"
              none="모두"
              value={shown.mine}
              options={[{ value: "yes", label: "나" }]}
              onChange={(mine) => show({ mine })}
            />
          )}
        </Stack>
        <Listed
          read={read}
          rows={rowsOf(read)}
          lost={{ title: "대화를 불러오지 못했습니다", why: talkUnread }}
          none={Object.keys(query).length > 0 ? "조건에 맞는 대화가 없습니다" : "아직 주고받은 대화가 없습니다"}
          label="대화"
          rowKey={(row) => row.conversation_id}
          columns={COLUMNS}
        />
      </Card>
    </Screen>
  );
}

/** The pages with `now` as it is now: at the top when nothing newer was said, where it was otherwise. */
export function withChanged(pages: PageConversation[], now: Conversation): PageConversation[] {
  const at = (one: Conversation | undefined) => Date.parse(one?.last_message?.sent_at ?? "") || 0;
  const same = (one: Conversation) => one.conversation_id === now.conversation_id;
  const newest = at(now) > at(pages[0]?.items[0]);
  return pages.map((page, order) => ({
    ...page,
    items: newest
      ? [...(order === 0 ? [now] : []), ...page.items.filter((one) => !same(one))]
      : page.items.map((one) => (same(one) ? now : one)),
  }));
}

const COLUMNS: Column<Conversation>[] = [
  {
    title: "상대",
    rowHeader: true,
    nowrap: true,
    cell: (row) => {
      const { who, role, href } = talkOf(row);
      return (
        <Stack gap="4">
          <Stack row gap="8" align="center">
            <TextButton href={href}>{who}</TextButton>
            {row.unread > 0 && <Count value={row.unread} label="안 읽은 글" />}
          </Stack>
          {role && (
            <Text typography="caption" color="tertiary">
              {role}
            </Text>
          )}
        </Stack>
      );
    },
  },
  { title: "무엇에 대한 대화", wide: true, cell: (row) => talkOf(row).about },
  {
    title: "마지막 글",
    wide: true,
    cell: ({ last_message: last }) =>
      last && (lastText(last) ?? <Text color="tertiary">회원이 다시 동의할 때까지 볼 수 없습니다</Text>),
  },
  { title: "때", align: "end", nowrap: true, cell: ({ last_message: last }) => last && formatAgo(last.sent_at) },
];

/** A conversation about a listing; a request's is on the request's own screen. */
export function TalkPage({ conversationId, me }: { conversationId: string; me: SessionInfo }) {
  const found = readNow(useRead(staffConversationOptions({ path: { conversation_id: conversationId } })));
  const { who, role, about } = found ? talkOf(found) : { who: "상대", role: "", about: "" };
  return (
    <Screen
      back={{ href: "/talks", label: "대화" }}
      title={found ? who : "대화"}
      note={[role, about].filter(Boolean).join(" · ")}
    >
      {found?.other.changed_at && (
        <Text as="p" typography="body-small" color="tertiary">
          {`${formatDay(found.other.changed_at)}에 상대 쪽의 담당하는 분이 바뀌었습니다.`}
        </Text>
      )}
      <Grid min="480">
        <Talk id={conversationId} title="주고받은 글" who={who} acts={me.can.includes("staffSendMessage")} />
        {found?.listing && <About {...found} listing={found.listing} me={me} />}
      </Grid>
    </Screen>
  );
}

function About({
  for_a_buyer,
  listing,
  request,
  me,
}: Pick<Conversation, "for_a_buyer" | "request"> & { listing: NonNullable<Conversation["listing"]>; me: SessionInfo }) {
  return (
    <Card gap="12">
      <Text as="h2" typography="body" strong>
        매물
      </Text>
      <Stack row gap="8" align="center" wrap>
        <TextButton href={`${me.gongzzang}/listings/${listing.listing_id}`} newWindow>
          {listingName(listing)}
        </TextButton>
        {!listing.published && <Badge>지금 나와 있지 않음</Badge>}
      </Stack>
      {for_a_buyer && request && (
        <>
          <Text typography="body-small">
            <TextButton href={`/deals/${request.request_id}`}>{`${SIDE[sideOf(request.purpose)]} 의뢰 ${request.number}`}</TextButton>
          </Text>
          <Text as="p" typography="body-small" color="tertiary">
            매수자가 중개를 맡긴 매물입니다. 매수자는 이 대화를 볼 수 없습니다.
          </Text>
        </>
      )}
    </Card>
  );
}
