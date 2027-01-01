/** @jsxImportSource @perfectory/ui */
import { formatNumber } from "@perfectory/korean";
import { Badge, Card, Checkbox, SearchField, Select, Stack, TextButton } from "@perfectory/ui";
import { useState } from "react";

import type { LineageReviewKind, LineageReviewStatus } from "@perfectory/platform/lineage-review";
import { formatCode, KIND_LABEL, lineageUnread, STATUS_LABEL, subjectName } from "../lib/labels";
import { useRegionNames } from "../lib/regions";
import { listItemsInfiniteOptions } from "@perfectory/platform/lineage-review/query";
import { usePages } from "@perfectory/ui/read";
import { paged, rowsOf, said } from "../lib/asks";
import { Screen } from "../parts/Screen";
import { Listed } from "../parts/Shown";

const options = <Code extends string>(labels: Record<Code, string>) =>
  (Object.keys(labels) as Code[]).map((value) => ({ value, label: labels[value] }));

type Shown = {
  kind?: LineageReviewKind | undefined;
  status?: LineageReviewStatus | undefined;
  prefix: string;
  undecidedOnly: boolean;
  // Splits and changes awaiting data need no person: hidden unless asked for.
  dataDecided: boolean;
};

/** What waits for a person: parcel lineage, 법정동 pairs and unplaced rows, in subject-code order, page by page. */
export function ReviewListPage() {
  const [shown, setShown] = useState<Shown>({ prefix: "", undecidedOnly: true, dataDecided: false });
  const show = (change: Partial<Shown>) => setShown({ ...shown, ...change });

  const { kind, status, prefix, undecidedOnly, dataDecided } = shown;
  const query = {
    ...said({ kind, status, prefix }),
    ...(undecidedOnly && { undecided_only: true }),
    // A status picked by name is shown whatever it is.
    ...(!status && !dataDecided && { actionable_only: true }),
    limit: 50,
  };
  const read = usePages(paged(listItemsInfiniteOptions({ query }), ({ next_after }) => next_after));
  const rows = rowsOf(read);
  const parcels = rows?.filter((item) => item.kind === "parcel") ?? [];
  const nameOf = useRegionNames(
    parcels.map((item) => item.subject_code),
    () => undefined,
  );

  return (
    <Screen
      title="필지 계보 검토"
      note="번호가 바뀐 땅의 옛 번호와 새 번호를 잇습니다. 자료만으로 정하지 못한 것이 여기 옵니다."
    >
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
        <Listed
          read={read}
          rows={rows}
          lost={{ title: "검토할 것을 불러오지 못했습니다", why: lineageUnread }}
          none="검토할 것이 없습니다"
          label="검토할 것"
          rowKey={(item) => item.item_id}
          columns={[
            {
              title: "대상",
              rowHeader: true,
              wide: true,
              cell: (item) => (
                <Stack row wrap gap="8">
                  <TextButton href={`/lineage/${item.item_id}`}>{formatCode(item.kind, item.subject_code)}</TextButton>
                  {subjectName(item, item.legal_dong?.name, nameOf)}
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
      </Card>
    </Screen>
  );
}
