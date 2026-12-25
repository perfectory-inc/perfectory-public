/** @jsxImportSource @perfectory/ui */
import { formatDay } from "@perfectory/korean";
import { Card, Result, Stack, Table, Text, TextButton, toast } from "@perfectory/ui";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import type { DawneerClient, HeldListing, SessionInfo } from "../api/client";
import { ConfirmAction } from "../components/ConfirmAction";
import { cardSize, cardTitle, daysLeft, dealRefusal, LISTING_REASON, NOT_SHOWN, runs, SIDE } from "../lib/deals";
import { useStaffNames } from "../lib/staffNames";
import { Failed } from "../parts/Failed";
import { PageButtons } from "../parts/PageButtons";
import { DealTabs } from "./TalkPages";

/** The listings the brokerage holds under a contract, and giving one back before its end. */
export function HeldPage({ client, me }: { client: DawneerClient; me: SessionInfo }) {
  const queries = useQueryClient();
  const [cursors, setCursors] = useState<string[]>([]);
  const after = cursors.at(-1);
  const page = useQuery({ queryKey: ["held", after], queryFn: () => client.heldListings(after) });
  const staffName = useStaffNames(client, page.data?.items.map((row) => row.assigned_to) ?? []);
  const next = page.data?.next_page_token;

  const release = async ({ listing_id, listing_version }: HeldListing) => {
    try {
      await client.releaseListing(listing_id, listing_version);
      toast("매물을 돌려줬습니다");
    } finally {
      await Promise.all(["held", "deal", "deals"].map((first) => queries.invalidateQueries({ queryKey: [first] })));
    }
  };

  return (
    <Stack as="section" gap="16">
      <Stack row between align="end" gap="16" wrap>
        <Stack gap="4">
          <Text as="h1" typography="title">
            맡은 매물
          </Text>
          <Text as="p" typography="body-small" color="tertiary">
            중개 계약을 적은 매물입니다. 끝나는 날이 가까운 것부터 보입니다.
          </Text>
        </Stack>
        <DealTabs current="held" />
      </Stack>
      <Card gap="16">
        {page.isError ? (
          <Failed title="맡은 매물을 불러오지 못했습니다" why={dealRefusal(page.error)} query={page} />
        ) : page.data?.items.length === 0 ? (
          <Result title={cursors.length > 0 ? "더 없습니다" : "지금 맡은 매물이 없습니다"} />
        ) : (
          <Table
            label="맡은 매물"
            rows={page.data?.items}
            rowKey={(row) => row.listing_id}
            columns={[
              {
                title: "매물",
                rowHeader: true,
                wide: true,
                cell: ({ card, listing_id }) =>
                  card ? (
                    <Stack gap="4" align="start">
                      <TextButton href={`${me.gongzzang}/listings/${listing_id}`} newWindow>
                        {cardTitle(card)}
                      </TextButton>
                      <Text typography="caption" color="tertiary">
                        {cardSize(card)}
                      </Text>
                    </Stack>
                  ) : (
                    <Text color="tertiary">{NOT_SHOWN}</Text>
                  ),
              },
              {
                title: "의뢰",
                nowrap: true,
                cell: ({ number, request_id }) =>
                  request_id && number !== null ? (
                    <TextButton href={`#/deals/${request_id}`}>{`${SIDE.sell} ${number}`}</TextButton>
                  ) : (
                    <Text color="tertiary">지워진 의뢰</Text>
                  ),
              },
              { title: "계약 기간", nowrap: true, cell: runs },
              { title: "남은 날", align: "end", nowrap: true, cell: (row) => daysLeft(row.ends_on) },
              {
                title: "맡은 사람",
                nowrap: true,
                cell: (row) => (row.assigned_to ? staffName(row.assigned_to) : <Text color="tertiary">없음</Text>),
              },
              {
                title: "할 일",
                untitled: true,
                align: "end",
                nowrap: true,
                drops: true,
                cell: (row) =>
                  me.roles.includes("DealAgent") && (
                    <ConfirmAction
                      size="s"
                      label="돌려주기"
                      title="매물을 매도자에게 돌려줍니까?"
                      now={[
                        ["매물", row.card ? cardTitle(row.card) : NOT_SHOWN],
                        ["계약 끝나는 날", formatDay(row.ends_on)],
                      ]}
                      effects={[
                        "매물이 직거래로 돌아가고, 매도자가 직접 고칠 수 있습니다.",
                        "맡은 동안 필지나 건물이 바뀌었으면 등기부 검토를 다시 받습니다.",
                        "플랫폼중개법인이 처음부터 올린 매물이면 돌려주는 대신 내립니다.",
                      ]}
                      seen={row.listing_version}
                      onConfirm={() => release(row)}
                      refusal={(error) => dealRefusal(error, LISTING_REASON)}
                    />
                  ),
              },
            ]}
          />
        )}
        <PageButtons
          previous={cursors.length > 0 && (() => setCursors(cursors.slice(0, -1)))}
          next={Boolean(next) && (() => next && setCursors([...cursors, next]))}
        />
      </Card>
    </Stack>
  );
}
