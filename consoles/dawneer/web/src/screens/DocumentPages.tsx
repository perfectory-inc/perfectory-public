/** @jsxImportSource @perfectory/ui */
import { formatNumber, formatTime } from "@perfectory/korean";
import { Badge, Card, DatePicker, SegmentedControl, Select, Stack, Table, Text, TextButton } from "@perfectory/ui";
import { useQueryClient } from "@tanstack/react-query";
import { useRouter } from "next/navigation";

import {
  type DocumentFilter,
  documentFilter,
  documentQuery,
  documentRefusal,
  KIND_LABEL,
  MASKING_WAIT_LABEL,
  STATE,
  TONE_COLOR,
  whyUnread,
} from "../lib/documents";
import { DocumentCard, MemberLink, UsedIn } from "./DocumentCard";
import { staffDocumentOptions, staffDocumentsInfiniteOptions } from "@perfectory/platform/member/query";
import { usePages, useRead } from "@perfectory/ui/read";
import { paged, pagesOf, rowsOf, said } from "../lib/asks";
import { Screen } from "../parts/Screen";
import { Listed, Shown } from "../parts/Shown";

/** Every document members uploaded, newest first, used by a claim or listing or not; `attention` keeps the ones staff
 * have something to do with (not read, partly read, a resident number left to paint). The member who uploaded is named; what was read from the document
 * (an owner, a number, an address) is not here. Each page read is one audit event. */
export function DocumentListPage({ query }: { query: string }) {
  const filter = documentFilter(query);
  const router = useRouter();
  // The API's own default is `attention`; the screen opens on every document.
  const read = usePages({ ...paged(staffDocumentsInfiniteOptions({ query: { show: "all", ...said(filter) } })), gcTime: 0 });
  const [first] = pagesOf(read) ?? [];
  const go = (change: DocumentFilter) => {
    router.push(`/documents?${documentQuery({ ...filter, ...change })}`);
  };
  const narrowed = filter.claim_id ?? filter.listing_id;
  const show = filter.show === "attention" ? "attention" : "all";
  const waiting = first?.attention;

  return (
    <Screen title="서류">
      {first?.last_30_days && (
        <Card>
          <Text as="h2" typography="body" strong>
            최근 30일에 올린 서류
          </Text>
          {first.last_30_days.length === 0 ? (
            <Text typography="body-small" color="tertiary">
              없습니다.
            </Text>
          ) : (
            <Table
              label="최근 30일에 올린 서류"
              fit
              rows={first.last_30_days}
              rowKey={(count) => count.kind}
              columns={[
                { title: "서류 종류", rowHeader: true, cell: (count) => KIND_LABEL[count.kind] },
                { title: "다 읽음", align: "end", cell: (count) => formatNumber(count.read) },
                { title: "일부 못 읽음", align: "end", cell: (count) => formatNumber(count.partly_read) },
                { title: "읽지 못함", align: "end", cell: (count) => formatNumber(count.failed) },
              ]}
            />
          )}
        </Card>
      )}
      <Card gap="16">
        <Stack row wrap gap="8">
          <SegmentedControl
            label="볼 서류"
            value={show}
            onChange={(value) => go({ show: value })}
            items={[
              { value: "all", label: "전부" },
              {
                value: "attention",
                label: typeof waiting === "number" ? `확인할 것만 ${formatNumber(waiting)}` : "확인할 것만",
              },
            ]}
          />
          <Select
            label="서류 종류"
            none="모두"
            value={filter.kind}
            options={(Object.keys(KIND_LABEL) as (keyof typeof KIND_LABEL)[]).map((value) => ({ value, label: KIND_LABEL[value] }))}
            onChange={(kind) => go({ kind })}
          />
          <Select
            label="상태"
            none="모두"
            value={filter.state}
            options={(Object.keys(STATE) as (keyof typeof STATE)[]).map((value) => ({ value, label: STATE[value][1] }))}
            onChange={(state) => go({ state })}
          />
          <DatePicker label="이 날부터" value={filter.from} onChange={(from) => go({ from })} />
          <DatePicker label="이 날까지" value={filter.to} onChange={(to) => go({ to })} />
          {narrowed && (
            <Text typography="body-small">
              {filter.claim_id ? "인증" : "매물"} 하나의 서류만 보는 중 <TextButton href="/documents">풀기</TextButton>
            </Text>
          )}
        </Stack>
        <Listed
          read={read}
          rows={rowsOf(read)}
          lost={{ title: "서류를 불러오지 못했습니다", why: documentRefusal }}
          none={show === "all" ? "그런 서류가 없습니다" : "확인할 서류가 없습니다"}
          label="서류"
          rowKey={(row) => row.document_id}
          columns={[
            {
              title: "상태",
              cell: (row) => {
                const [tone, label] = STATE[row.state];
                return <Badge color={TONE_COLOR[tone]}>{label}</Badge>;
              },
            },
            { title: "올린 때", nowrap: true, cell: (row) => formatTime(row.recorded_at) },
            { title: "올린 회원", nowrap: true, cell: (row) => <MemberLink of={row} /> },
            { title: "서류 종류", nowrap: true, cell: (row) => KIND_LABEL[row.kind] },
            { title: "이유", wide: true, cell: whyUnread },
            {
              title: "주민등록번호",
              nowrap: true,
              cell: (row) =>
                row.masking === "done" ? (
                  "가림"
                ) : row.masking === "running" ? (
                  "가리는 중"
                ) : (
                  <Badge color="yellow" {...(row.masking_waits_for ? { title: MASKING_WAIT_LABEL[row.masking_waits_for] } : {})}>
                    직원이 가려야 함
                  </Badge>
                ),
            },
            { title: "쓰인 곳", nowrap: true, cell: (row) => <UsedIn row={row} /> },
            {
              title: "열기",
              untitled: true,
              drops: true,
              nowrap: true,
              cell: (row) => <TextButton href={`/documents/${row.document_id}`}>열기</TextButton>,
            },
          ]}
        />
        <Text as="p" typography="caption" color="tertiary">
          올린 회원의 이름만 보입니다. 서류에서 읽은 이름·번호·주소는 서류를 열 때만 나옵니다. 이 목록도 서류도 볼 때마다 누가
          보았는지 기록이 남습니다.
        </Text>
      </Card>
    </Screen>
  );
}

/** One document, opened by its id. */
export function DocumentPage({ documentId }: { documentId: string }) {
  return (
    <Screen back={{ href: "/documents", label: "서류" }}>
      <DocumentView documentId={documentId} />
    </Screen>
  );
}

/** A document read by its id, for any screen that knows only that. */
export function DocumentView({ documentId }: { documentId: string }) {
  const queries = useQueryClient();
  const asked = staffDocumentOptions({ path: { document_id: documentId } });
  const read = useRead({
    ...asked,
    // Every read is one audit event and its links last minutes: only opening it reads it, and nothing is kept.
    refetchOnReconnect: false,
    gcTime: 0,
  });
  return (
    <Shown read={read} waiting="서류를 불러오는 중" lost={{ title: "서류를 열지 못했습니다", why: documentRefusal }}>
      {(document) => <DocumentCard document={document} onAgain={() => void queries.refetchQueries({ queryKey: asked.queryKey })} />}
    </Shown>
  );
}
