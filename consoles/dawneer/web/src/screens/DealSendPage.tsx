/** @jsxImportSource @perfectory/ui */
import { formatAreaM2, formatDay } from "@perfectory/korean";
import { Alert, Badge, Card, SegmentedControl, Select, Stack, Text, TextButton } from "@perfectory/ui";
import { staffDealCandidatesInfiniteOptions } from "@perfectory/platform/member/query";
import { type Pages, type Read, usePages } from "@perfectory/ui/read";
import { useState } from "react";

import type { DealCandidate, DealListingCard, PageDealCandidate, StaffDealRequest } from "@perfectory/platform/member";
import type { SessionInfo } from "../api/session";
import { ConfirmAction } from "../components/ConfirmAction";
import { paged, readNow, rowsOf, said } from "../lib/asks";
import { ANSWER, cardHoists, cardPrice, cardTitle, dealRefusal, dealUnread, HANDLED_BY, onHold, wanted } from "../lib/deals";
import { useRegionNames } from "../lib/regions";
import type { Act } from "../lib/send";
import { useDeal } from "../lib/useDeal";
import { Screen } from "../parts/Screen";
import { Listed, Shown } from "../parts/Shown";

/** The listings that may be sent for a request, and the act of sending one. */
export function DealSendPage({ requestId, me }: { requestId: string; me: SessionInfo }) {
  const { deal: read, acts, send } = useDeal(requestId, me);
  const [match, setMatch] = useState<"all" | "region">("all");
  const [handledBy, setHandledBy] = useState<DealListingCard["handled_by"]>();
  const candidates = usePages(
    paged(staffDealCandidatesInfiniteOptions({ path: { request_id: requestId }, query: { match, ...said({ handled_by: handledBy }) } })),
  );
  const found = readNow(read);
  const { regions = [] } = found?.conditions ?? {};
  const nameOf = useRegionNames(regions);
  const { categories, price, land, building } = wanted(found?.conditions ?? {});
  return (
    <Screen
      back={{ href: `/deals/${requestId}`, label: found ? `매수 의뢰 ${found.number}` : "의뢰" }}
      title="매물 골라 보내기"
      note={
        found &&
        [
          regions.map((code) => nameOf(code) ?? "지역 이름을 불러오는 중").join(", ") || "어디든",
          categories,
          price,
          land && `토지 ${land}`,
          building && `건물 ${building}`,
        ]
          .filter(Boolean)
          .join(" · ")
      }
      beside={
        <SegmentedControl
          label="어디까지 봅니까"
          size="m"
          value={match}
          onChange={setMatch}
          items={[
            { value: "all", label: "조건에 맞는 것" },
            { value: "region", label: "이 지역 모두" },
          ]}
        />
      }
    >
      <Shown read={read} waiting="의뢰를 불러오는 중" lost={{ title: "의뢰를 불러오지 못했습니다", why: dealUnread }}>
        {(deal) => (
          <>
            {onHold(deal).map((why) => (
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
                  options={(Object.keys(HANDLED_BY) as DealListingCard["handled_by"][]).map((value) => ({
                    value,
                    label: HANDLED_BY[value][0],
                  }))}
                  onChange={setHandledBy}
                />
              </Stack>
              <Candidates
                read={candidates}
                none={match === "all" ? "조건에 맞는 매물이 없습니다" : "이 지역에 보낼 수 있는 매물이 없습니다"}
                hint={match === "all" ? "「이 지역 모두」로 넓혀 보거나, 의뢰에서 지역 중개사에게 알려 보세요." : undefined}
                deal={deal}
                me={me}
                send={acts && onHold(deal).length === 0 ? send : undefined}
              />
              <Text typography="caption" color="tertiary">
                매물 이름을 누르면 공짱에서 상세와 사진을 봅니다. 전체 공개가 아닌 매물은 공짱에 중개법인의 대표나 소속 중개사로
                로그인해 있어야 열립니다. 공동중개에 동의하지 않은 중개사의 매물은 나오지 않습니다.
              </Text>
            </Card>
          </>
        )}
      </Shown>
    </Screen>
  );
}

function Candidates({
  read,
  deal,
  me,
  send,
  ...empty
}: {
  read: Read<Pages<PageDealCandidate>>;
  none: string;
  hint: string | undefined;
  deal: StaffDealRequest;
  me: SessionInfo;
  send: ((listingId: string) => Act) | undefined;
}) {
  const sentAt = new Map(deal.listings.filter(({ sent }) => sent).map((each) => [each.listing_id, each.sent_at]));
  const area = (m2: number | null) => (m2 === null ? null : formatAreaM2(m2));
  return (
    <Listed
      read={read}
      rows={rowsOf(read)}
      lost={{ title: "매물을 불러오지 못했습니다", why: dealUnread }}
      {...empty}
      label="보낼 수 있는 매물"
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
  deal: StaffDealRequest;
  send: (listingId: string) => Act;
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
