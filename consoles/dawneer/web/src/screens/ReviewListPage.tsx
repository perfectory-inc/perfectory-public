/** @jsxImportSource @perfectory/ui */
import { formatNumber } from "@perfectory/korean";
import { Badge, Card, Checkbox, Result, SearchField, Select, Stack, Table, Text, TextButton } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";

import type { DawneerClient, ReviewItem, ReviewKind, ReviewStatus } from "../api/client";
import { formatCode, KIND_LABEL, lineageRefusal, STATUS_LABEL, subjectName } from "../lib/labels";
import { type NameOf, useRegionNames } from "../lib/regions";
import { Failed } from "../parts/Failed";
import { PageButtons } from "../parts/PageButtons";

const options = <Code extends string>(labels: Record<Code, string>) =>
  (Object.keys(labels) as Code[]).map((value) => ({ value, label: labels[value] }));

type Shown = {
  kind?: ReviewKind | undefined;
  status?: ReviewStatus | undefined;
  prefix: string;
  undecidedOnly: boolean;
  // Splits and changes awaiting data need no person: hidden unless asked for.
  dataDecided: boolean;
};

/** What waits for a person: parcel lineage, 법정동 pairs and unplaced rows, in subject-code order, page by page. */
export function ReviewListPage({ client }: { client: DawneerClient }) {
  const [shown, setShown] = useState<Shown>({ prefix: "", undecidedOnly: true, dataDecided: false });
  const [cursors, setCursors] = useState<string[]>([]);
  const after = cursors.at(-1);
  const show = (change: Partial<Shown>) => {
    setShown({ ...shown, ...change });
    setCursors([]);
  };

  const { kind, status, prefix, undecidedOnly, dataDecided } = shown;
  const filter = {
    ...(kind ? { kind } : {}),
    ...(status ? { status } : {}),
    ...(prefix ? { prefix } : {}),
    undecidedOnly,
    // A status picked by name is shown whatever it is.
    actionableOnly: !status && !dataDecided,
    ...(after ? { after } : {}),
  };
  const page = useQuery({ queryKey: ["items", filter], queryFn: () => client.listItems(filter) });
  const next = page.data?.next_after;
  const parcels = page.data?.items.filter((item) => item.kind === "parcel") ?? [];
  const nameOf = useRegionNames(
    client,
    parcels.map((item) => item.subject_code),
    () => undefined,
  );

  return (
    <Stack as="section" gap="16">
      <Stack gap="4">
        <Text as="h1" typography="title">
          필지 계보 검토
        </Text>
        <Text as="p" typography="body-small" color="tertiary">
          번호가 바뀐 땅의 옛 번호와 새 번호를 잇습니다. 자료만으로 정하지 못한 것이 여기 옵니다.
        </Text>
      </Stack>
      <Card gap="16">
        <Stack row wrap gap="8">
          <Select
            label="종류"
            none="모두"
            value={kind}
            options={options(KIND_LABEL)}
            onChange={(value) => show({ kind: value, status: undefined })}
          />
          <Select label="상태" none="모두" value={status} options={options(STATUS_LABEL)} onChange={(value) => show({ status: value })} />
          <SearchField
            label="지역 코드 앞자리"
            value={prefix}
            onSearch={(value) => show({ prefix: value.replace(/\D/g, "").slice(0, 19) })}
          />
          <Checkbox label="결정 안 된 것만" checked={undecidedOnly} onChange={(value) => show({ undecidedOnly: value })} />
          <Checkbox label="직원이 정하지 않는 것도" checked={dataDecided} onChange={(value) => show({ dataDecided: value })} />
        </Stack>
        {page.isError ? (
          <Failed title="검토할 것을 불러오지 못했습니다" why={lineageRefusal(page.error)} query={page} />
        ) : page.data?.items.length === 0 ? (
          <Result title="검토할 것이 없습니다" />
        ) : (
          <ReviewTable items={page.data?.items} nameOf={nameOf} />
        )}
        <PageButtons
          previous={cursors.length > 0 && (() => setCursors(cursors.slice(0, -1)))}
          next={Boolean(next) && (() => next && setCursors([...cursors, next]))}
        />
      </Card>
    </Stack>
  );
}

/** One row per item, whatever its kind; the subject reads as a PNU or a 법정동 code, and the name of the place. */
export function ReviewTable({ items, nameOf }: { items: ReviewItem[] | undefined; nameOf: NameOf }) {
  return (
    <Table
      label="검토할 것"
      rows={items}
      rowKey={(item) => item.item_id}
      columns={[
        {
          title: "대상",
          rowHeader: true,
          wide: true,
          cell: (item) => (
            <Stack row wrap gap="8">
              <TextButton href={`/lineage/${item.item_id}`}>{formatCode(item.kind, item.subject_code)}</TextButton>
              {subjectName(item, nameOf)}
            </Stack>
          ),
        },
        { title: "종류", nowrap: true, cell: (item) => KIND_LABEL[item.kind] },
        { title: "상태", nowrap: true, cell: (item) => STATUS_LABEL[item.status] },
        {
          title: "살펴볼 것",
          nowrap: true,
          cell: (item) =>
            item.place_reference
              ? `자료 ${formatNumber(item.place_reference.rows)}건`
              : `후보 ${formatNumber((item.legal_dong ?? item).candidates.length)}개`,
        },
        { title: "맡음", nowrap: true, cell: (item) => item.claim && <Badge color="blue">맡은 직원 있음</Badge> },
        {
          title: "결정",
          nowrap: true,
          cell: (item) => (item.decisions.length ? `${formatNumber(item.decisions.length)}건` : "아직 없음"),
        },
      ]}
    />
  );
}
