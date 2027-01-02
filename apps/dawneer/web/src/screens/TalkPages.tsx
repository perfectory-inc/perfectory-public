/** @jsxImportSource @perfectory/ui */
import { formatAgo, formatDay } from "@perfectory/korean";
import { Badge, Card, Count, Grid, Result, SearchField, SegmentedControl, Select, Stack, Table, Text, TextButton } from "@perfectory/ui";
import { useConversationNews } from "@perfectory/ui/news";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useRouter } from "next/navigation";
import { useRef, useState } from "react";

import type { Conversation, DawneerClient, SessionInfo } from "../api/client";
import { SIDE, sideOf } from "../lib/deals";
import { lastText, listingName, talkOf, talkUnread } from "../lib/talk";
import { Failed } from "../parts/Failed";
import { PageButtons } from "../parts/PageButtons";
import { Talk } from "./Talk";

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
export function TalksPage({ client, me }: { client: DawneerClient; me: SessionInfo }) {
  const [shown, setShown] = useState<{ unread?: "yes" | undefined; mine?: "yes" | undefined; q: string }>({ q: "" });
  const [cursors, setCursors] = useState<string[]>([]);
  const show = (change: Partial<typeof shown>) => {
    setShown({ ...shown, ...change });
    setCursors([]);
  };
  const filter = { unread: shown.unread === "yes", mine: shown.mine === "yes", q: shown.q || undefined, after: cursors.at(-1) };
  const queries = useQueryClient();
  const key = ["conversations", filter];
  const page = useQuery({ queryKey: key, queryFn: () => client.conversations(filter) });
  // One after another: an answer that came late would put back what was.
  const turn = useRef<Promise<void>>(Promise.resolve());
  /** Reads again the one that changed alone: staff's every look goes on the audit record, with all it showed. */
  const readOne = async (id: string) => {
    const now = await client.conversation(id);
    queries.setQueryData<typeof page.data>(key, (had) => had && { ...had, items: withChanged(had.items, now) });
  };
  useConversationNews(
    (...stream) => client.conversationNews(...stream),
    (changed, _now, read) => {
      // What the other side read is not in the list.
      if (read && !read.mine) return;
      // Whether one is among those picked, or on a later page, the service says.
      if (changed && page.data && !queries.isFetching({ queryKey: key, exact: true }) && !filter.unread && !filter.mine && !filter.q && !filter.after)
        turn.current = turn.current.then(() => readOne(changed)).catch(() => void page.refetch());
      else void page.refetch();
    },
  );
  const next = page.data?.next_page_token;
  return (
    <Stack as="section" gap="16">
      <Stack row between align="end" gap="16" wrap>
        <Stack gap="4">
          <Text as="h1" typography="title">
            대화
          </Text>
          <Text as="p" typography="body-small" color="tertiary">
            마지막 글이 새것인 대화가 위에 있습니다.
          </Text>
        </Stack>
        <DealTabs current="talks" />
      </Stack>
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
          {me.roles.includes("DealAgent") && (
            <Select
              label="맡은 사람"
              none="모두"
              value={shown.mine}
              options={[{ value: "yes", label: "나" }]}
              onChange={(mine) => show({ mine })}
            />
          )}
        </Stack>
        {page.isError ? (
          <Failed title="대화를 불러오지 못했습니다" why={talkUnread(page.error)} query={page} />
        ) : page.data?.items.length === 0 ? (
          <Result
            title={
              shown.unread || shown.mine || shown.q || cursors.length > 0 ? "조건에 맞는 대화가 없습니다" : "아직 주고받은 대화가 없습니다"
            }
          />
        ) : (
          <TalkTable rows={page.data?.items} />
        )}
        <PageButtons
          previous={cursors.length > 0 && (() => setCursors(cursors.slice(0, -1)))}
          next={Boolean(next) && (() => next && setCursors([...cursors, next]))}
        />
      </Card>
    </Stack>
  );
}

/** The first page with `now` as it is now: at the top when nothing newer was said, where it was otherwise. */
export function withChanged(items: Conversation[], now: Conversation): Conversation[] {
  const at = (one: Conversation | undefined) => Date.parse(one?.last_message?.sent_at ?? "") || 0;
  const same = (one: Conversation) => one.conversation_id === now.conversation_id;
  return at(now) > at(items[0]) ? [now, ...items.filter((one) => !same(one))] : items.map((one) => (same(one) ? now : one));
}

function TalkTable({ rows }: { rows: Conversation[] | undefined }) {
  return (
    <Table
      label="대화"
      rows={rows}
      rowKey={(row) => row.conversation_id}
      columns={[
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
      ]}
    />
  );
}

/** A conversation about a listing; a request's is on the request's own screen. */
export function TalkPage({ client, conversationId, me }: { client: DawneerClient; conversationId: string; me: SessionInfo }) {
  const { data: found } = useQuery({
    queryKey: ["conversation", conversationId],
    queryFn: () => client.conversation(conversationId),
  });
  const { who, role, about } = found ? talkOf(found) : { who: "상대", role: "", about: "" };
  return (
    <Stack as="section" gap="16">
      <Text typography="body-small">
        <TextButton href="/talks" back color="neutral">
          대화
        </TextButton>
      </Text>
      <Stack gap="4">
        <Text as="h1" typography="title">
          {found ? who : "대화"}
        </Text>
        <Text as="p" typography="body-small" color="tertiary">
          {[role, about].filter(Boolean).join(" · ")}
        </Text>
        {found?.other.changed_at && (
          <Text as="p" typography="body-small" color="tertiary">
            {`${formatDay(found.other.changed_at)}에 상대 쪽의 담당하는 분이 바뀌었습니다.`}
          </Text>
        )}
      </Stack>
      <Grid min="480">
        <Talk client={client} id={conversationId} title="주고받은 글" who={who} acts={me.roles.includes("DealAgent")} />
        {found?.listing && <About {...found} listing={found.listing} me={me} />}
      </Grid>
    </Stack>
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
