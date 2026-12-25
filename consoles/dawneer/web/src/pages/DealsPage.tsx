/** @jsxImportSource @perfectory/ui */
import { formatDay, formatPriceKrw, koreaToday } from "@perfectory/korean";
import { Badge, Card, Result, Select, Stack, Table, Text, TextButton } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";

import type { DawneerClient, DealRow, SessionInfo } from "../api/client";
import { cardTitle, DEAL_STATUS, dealRefusal, dealStatus, NOT_SHOWN, PURPOSE, SIDE, waited, wanted } from "../lib/deals";
import { CATEGORY_LABEL } from "../lib/listingReview";
import { type NameOf, useRegionNames } from "../lib/regions";
import { type StaffNameOf, useStaffNames } from "../lib/staffNames";
import { Failed } from "../parts/Failed";
import { PageButtons } from "../parts/PageButtons";
import { DealTabs } from "./TalkPages";

type Shown = {
  side?: DealRow["side"] | undefined;
  status?: DealRow["status"] | undefined;
  region?: string | undefined;
  assigned?: "me" | "nobody" | undefined;
};

/** The members' requests for help buying and selling, page by page. It says nothing of who asked. */
export function DealsPage({ client, me }: { client: DawneerClient; me: SessionInfo }) {
  const [shown, setShown] = useState<Shown>({});
  const [cursors, setCursors] = useState<string[]>([]);
  const show = (change: Partial<Shown>) => {
    setShown({ ...shown, ...change });
    setCursors([]);
  };
  const filter = { ...shown, after: cursors.at(-1) };
  const page = useQuery({ queryKey: ["deals", filter], queryFn: () => client.deals(filter) });
  // shortcut: the regions offered are those of the first page of open requests, until there are more than a page of them.
  const open = useQuery({ queryKey: ["deals", { after: undefined }], queryFn: () => client.deals({}) });
  const regionsOf = (rows: DealRow[] | undefined) => (rows ?? []).flatMap((row) => row.conditions.regions);
  const regions = [...new Set([...regionsOf(open.data?.items), ...(shown.region ? [shown.region] : [])])];
  const nameOf = useRegionNames(client, [...regions, ...regionsOf(page.data?.items)]);
  const staffName = useStaffNames(client, page.data?.items.map((row) => row.assigned_to) ?? []);
  const next = page.data?.next_page_token;

  return (
    <Stack as="section" gap="16">
      <Stack row between align="end" gap="16" wrap>
        <Stack gap="4">
          <Text as="h1" typography="title">
            의뢰
          </Text>
          <Text as="p" typography="body-small" color="tertiary">
            연락할 날이 된 것이 맨 위에 있고, 그다음은 오래 기다린 차례입니다.
          </Text>
        </Stack>
        <DealTabs current="deals" />
      </Stack>
      <Card gap="16">
        <Stack row wrap gap="8">
          <Select
            label="종류"
            none="모두"
            value={shown.side}
            options={(["buy", "sell"] as const).map((value) => ({ value, label: SIDE[value] }))}
            onChange={(side) => show({ side })}
          />
          <Select
            label="상태"
            none="끝나지 않은 것"
            value={shown.status}
            options={(Object.keys(DEAL_STATUS) as DealRow["status"][]).map((value) => ({ value, label: DEAL_STATUS[value][0] }))}
            onChange={(status) => show({ status })}
          />
          <Select
            label="지역"
            none="모두"
            value={shown.region}
            options={regions
              .map((value) => ({ value, label: nameOf(value) ?? "불러오는 중" }))
              .sort((a, b) => a.label.localeCompare(b.label, "ko"))}
            onChange={(region) => show({ region })}
          />
          <Select
            label="맡은 사람"
            none="모두"
            value={shown.assigned}
            options={[
              ...(me.roles.includes("DealAgent") ? [{ value: "me" as const, label: "나" }] : []),
              { value: "nobody" as const, label: "맡은 사람 없음" },
            ]}
            onChange={(assigned) => show({ assigned })}
          />
        </Stack>
        {page.isError ? (
          <Failed title="의뢰를 불러오지 못했습니다" why={dealRefusal(page.error)} query={page} />
        ) : page.data?.items.length === 0 ? (
          <Result
            title={
              shown.side || shown.status || shown.region || shown.assigned || cursors.length > 0
                ? "조건에 맞는 의뢰가 없습니다"
                : "기다리는 의뢰가 없습니다"
            }
          />
        ) : (
          <DealTable rows={page.data?.items} staffName={staffName} nameOf={nameOf} />
        )}
        <PageButtons
          previous={cursors.length > 0 && (() => setCursors(cursors.slice(0, -1)))}
          next={Boolean(next) && (() => next && setCursors([...cursors, next]))}
        />
        <Text typography="caption" color="tertiary">
          이름과 연락처는 의뢰를 열고 「연락처 보기」를 눌러야 보입니다.
        </Text>
      </Card>
    </Stack>
  );
}

function DealTable({
  rows,
  staffName,
  nameOf,
}: {
  rows: DealRow[] | undefined;
  staffName: StaffNameOf;
  nameOf: NameOf;
}) {
  return (
    <Table
      label="의뢰"
      rows={rows}
      rowKey={(row) => row.request_id}
      columns={[
        {
          title: "의뢰",
          rowHeader: true,
          nowrap: true,
          cell: (row) => <TextButton href={`#/deals/${row.request_id}`}>{`${SIDE[row.side]} ${row.number}`}</TextButton>,
        },
        { title: "목적", cell: (row) => PURPOSE[row.purpose] },
        { title: "지역과 종류", wide: true, cell: (row) => <What row={row} nameOf={nameOf} /> },
        { title: "금액", nowrap: true, cell: price },
        { title: "상태", nowrap: true, cell: (row) => <Status row={row} /> },
        {
          title: "기다린 날",
          align: "end",
          nowrap: true,
          cell: (row) => row.status !== "ended" && waited(row.waiting_since),
        },
        { title: "다음에 연락할 날", nowrap: true, cell: (row) => <NextContact row={row} /> },
        {
          title: "맡은 사람",
          nowrap: true,
          cell: (row) => (row.assigned_to ? staffName(row.assigned_to) : <Text color="tertiary">없음</Text>),
        },
      ]}
    />
  );
}

/** Where a buyer looks and for what, or the listing or place a seller leaves to us. */
function What({ row, nameOf }: { row: DealRow; nameOf: NameOf }) {
  const { site } = row.conditions;
  if (row.side === "buy") return `${where(row, nameOf)} · ${wanted(row.conditions).categories}`;
  if (row.listing) return cardTitle(row.listing);
  return site ? `${site.address} ${CATEGORY_LABEL[site.category]}` : NOT_SHOWN;
}

function price({ side, conditions, listing }: DealRow): string | null {
  if (side === "buy") return wanted(conditions).price ?? "정하지 않음";
  const asked = listing?.price_krw ?? conditions.site?.price_krw;
  return asked == null ? null : formatPriceKrw(asked);
}

/** "경기도 가람시 외 3곳". */
function where({ conditions }: DealRow, nameOf: NameOf): string {
  const [first, ...others] = conditions.regions;
  if (!first) return "어디든";
  const name = nameOf(first) ?? "지역 이름을 불러오는 중";
  return others.length > 0 ? `${name} 외 ${others.length}곳` : name;
}

function Status({ row }: { row: DealRow }) {
  const [label, color] = dealStatus(row);
  return (
    <Stack gap="4" align="start">
      <Stack row gap="4" wrap>
        <Badge color={color}>{label}</Badge>
        {row.must_agree_again && <Badge color="yellow">다시 동의 기다림</Badge>}
        {row.suspended && <Badge color="red">정지된 회원</Badge>}
      </Stack>
      {row.unread_messages > 0 && (
        <Text typography="caption" color="brand">
          {`안 읽은 글 ${row.unread_messages}개`}
        </Text>
      )}
      <Text typography="caption" color="tertiary">
        {row.side === "sell" ? null : row.sent_count > 0 ? `보낸 매물 ${row.sent_count}개, 대답 ${row.answered_count}개` : "보낸 매물 없음"}
      </Text>
      {row.side === "buy" && row.offices_told === 0 && (row.status === "received" || row.status === "working") && (
        <Text typography="caption" color="tertiary">
          중개사에게 알리지 않음
        </Text>
      )}
    </Stack>
  );
}

function NextContact({ row: { next_contact_on: on, due, settle_on: settles } }: { row: DealRow }) {
  if (!on) return settles && `잔금 ${formatDay(settles)}`;
  return (
    <Stack row gap="8" align="center">
      {formatDay(on)}
      {due && (on < koreaToday() ? <Badge color="yellow">지남</Badge> : <Badge color="blue">오늘</Badge>)}
    </Stack>
  );
}
