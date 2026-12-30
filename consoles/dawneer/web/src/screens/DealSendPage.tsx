/** @jsxImportSource @perfectory/ui */
import { formatAreaM2, formatDay } from "@perfectory/korean";
import { Alert, Badge, Card, Result, SegmentedControl, Select, Stack, Table, Text, TextButton } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";

import type { DawneerClient, Deal, DealCandidate, DealCard, SessionInfo } from "../api/client";
import { ConfirmAction } from "../components/ConfirmAction";
import { ANSWER, cardHoists, cardPrice, cardTitle, dealRefusal, dealUnread, HANDLED_BY, onHold, wanted } from "../lib/deals";
import { useRegionNames } from "../lib/regions";
import { useDeal } from "../lib/useDeal";
import { Failed } from "../parts/Failed";
import { PageButtons } from "../parts/PageButtons";

/** The listings that may be sent for a request, and the act of sending one. */
export function DealSendPage({ client, requestId, me }: { client: DawneerClient; requestId: string; me: SessionInfo }) {
  const { deal: read, acts, send } = useDeal(client, requestId, me);
  const [match, setMatch] = useState<"all" | "region">("all");
  const [handledBy, setHandledBy] = useState<DealCard["handled_by"]>();
  const [cursors, setCursors] = useState<string[]>([]);
  const filter = { match, handled_by: handledBy, after: cursors.at(-1) };
  const page = useQuery({
    queryKey: ["deal-candidates", requestId, filter],
    queryFn: () => client.dealCandidates(requestId, filter),
  });
  const regions = read.data?.conditions.regions ?? [];
  const nameOf = useRegionNames(client, regions);
  if (read.data === undefined)
    return read.isError ? (
      <Failed title="의뢰를 불러오지 못했습니다" why={dealUnread(read.error)} query={read} />
    ) : (
      <Result title="불러오는 중입니다" />
    );
  const deal = read.data;
  const held = onHold(deal);
  const { categories, price, land, building } = wanted(deal.conditions);
  const next = page.data?.next_page_token;

  return (
    <Stack as="section" gap="16">
      <Text typography="body-small">
        <TextButton href={`/deals/${requestId}`} back color="neutral">
          {`매수 의뢰 ${deal.number}`}
        </TextButton>
      </Text>
      <Stack row between align="end" gap="16" wrap>
        <Stack gap="4">
          <Text as="h1" typography="title">
            매물 골라 보내기
          </Text>
          <Text as="p" typography="body-small" color="tertiary">
            {[
              regions.map((code) => nameOf(code) ?? "지역 이름을 불러오는 중").join(", ") || "어디든",
              categories,
              price,
              land && `토지 ${land}`,
              building && `건물 ${building}`,
            ]
              .filter(Boolean)
              .join(" · ")}
          </Text>
        </Stack>
        <SegmentedControl
          label="어디까지 봅니까"
          size="m"
          value={match}
          onChange={(value) => {
            setMatch(value);
            setCursors([]);
          }}
          items={[
            { value: "all", label: "조건에 맞는 것" },
            { value: "region", label: "이 지역 모두" },
          ]}
        />
      </Stack>
      {held.map((why) => (
        <Alert key={why} color="yellow" icon="warning">
          {why}
        </Alert>
      ))}
      <Card gap="16">
        <Stack row>
          <Select
            label="구분"
            none="모두"
            value={handledBy}
            options={(Object.keys(HANDLED_BY) as DealCard["handled_by"][]).map((value) => ({
              value,
              label: HANDLED_BY[value][0],
            }))}
            onChange={(value) => {
              setHandledBy(value);
              setCursors([]);
            }}
          />
        </Stack>
        {page.isError ? (
          <Failed title="매물을 불러오지 못했습니다" why={dealUnread(page.error)} query={page} />
        ) : page.data?.items.length === 0 ? (
          <Result
            title={match === "all" ? "조건에 맞는 매물이 없습니다" : "이 지역에 보낼 수 있는 매물이 없습니다"}
            {...(match === "all" ? { description: "「이 지역 모두」로 넓혀 보거나, 의뢰에서 지역 중개사에게 알려 보세요." } : {})}
          />
        ) : (
          <Candidates rows={page.data?.items} deal={deal} me={me} send={acts && held.length === 0 ? send : undefined} />
        )}
        <PageButtons
          previous={cursors.length > 0 && (() => setCursors(cursors.slice(0, -1)))}
          next={Boolean(next) && (() => next && setCursors([...cursors, next]))}
        />
        <Text typography="caption" color="tertiary">
          매물 이름을 누르면 공짱에서 상세와 사진을 봅니다. 전체 공개가 아닌 매물은 공짱에 중개법인의 대표나 소속 중개사로
          로그인해 있어야 열립니다. 공동중개에 동의하지 않은 중개사의 매물은 나오지 않습니다.
        </Text>
      </Card>
    </Stack>
  );
}

function Candidates({
  rows,
  deal,
  me,
  send,
}: {
  rows: DealCandidate[] | undefined;
  deal: Deal;
  me: SessionInfo;
  send: ((listingId: string) => Promise<void>) | undefined;
}) {
  const sentAt = new Map(deal.listings.filter(({ sent }) => sent).map((each) => [each.listing_id, each.sent_at]));
  const area = (m2: number | null) => (m2 === null ? null : formatAreaM2(m2));
  return (
    <Table
      label="보낼 수 있는 매물"
      rows={rows}
      rowKey={({ listing_id }) => listing_id}
      columns={[
        {
          title: "매물",
          rowHeader: true,
          wide: true,
          cell: ({ listing_id, card }) => (
            <TextButton href={`${me.gongzzang}/listings/${listing_id}`} newWindow>
              {cardTitle(card)}
            </TextButton>
          ),
        },
        {
          title: "구분",
          cell: ({ card }) => (
            <Stack row gap="4" wrap>
              <Badge color={HANDLED_BY[card.handled_by][1]}>{HANDLED_BY[card.handled_by][0]}</Badge>
              {card.not_public && <Badge color="yellow">전체 공개 아님</Badge>}
            </Stack>
          ),
        },
        { title: "매매가", align: "end", nowrap: true, cell: ({ card }) => cardPrice(card) },
        { title: "토지", align: "end", nowrap: true, cell: ({ card }) => area(card.land_area_m2) },
        { title: "건물", align: "end", nowrap: true, cell: ({ card }) => area(card.building_area_m2) },
        { title: "호이스트", cell: ({ card }) => cardHoists(card) },
        {
          title: "알아 둘 것",
          cell: ({ others_on_parcel: others }) => others > 0 && `이 필지에 매물이 ${others}개 더 있음`,
        },
        {
          title: "할 일",
          untitled: true,
          align: "end",
          nowrap: true,
          drops: true,
          cell: (row) => {
            const at = sentAt.get(row.listing_id);
            if (row.sent || at)
              return (
                <Text typography="caption" color="tertiary">
                  {[at ? `${formatDay(at)} 보냄` : "보냄", row.answer && ANSWER[row.answer]].filter(Boolean).join(" · ")}
                </Text>
              );
            return send && <SendAction row={row} deal={deal} send={send} />;
          },
        },
      ]}
    />
  );
}

export function SendAction({
  row: { listing_id, card },
  deal,
  send,
}: {
  row: Pick<DealCandidate, "listing_id" | "card">;
  deal: Deal;
  send: (listingId: string) => Promise<void>;
}) {
  return (
    <ConfirmAction
      size="s"
      label="보내기"
      title="이 매물을 매수자에게 보낼까요?"
      now={[
        ["매물", cardTitle(card)],
        ["매매가", cardPrice(card)],
        ["구분", HANDLED_BY[card.handled_by][0]],
        ["보내는 의뢰", `매수 ${deal.number}`],
      ]}
      effects={[
        "매수자의 「내 의뢰」에 매물이 보이고 알림이 갑니다.",
        ...(card.not_public ? ["전체 공개가 아닌 매물이고, 이 매수자에게만 열립니다."] : []),
        card.handled_by === "direct"
          ? "직거래 매물입니다. 매수자가 올린 사람에게 직접 연락합니다."
          : "거래되면 매수자가 중개보수를 냅니다.",
      ]}
      onConfirm={() => send(listing_id)}
      refusal={dealRefusal}
    >
      {card.not_public && (
        <Alert color="yellow" icon="warning" title="전체 공개가 아닌 매물입니다">
          보내기 전에 매도자에게 보여 줘도 되는지 물어보세요.
        </Alert>
      )}
    </ConfirmAction>
  );
}
