/** @jsxImportSource @perfectory/ui */
import { formatNumber, formatTime } from "@perfectory/korean";
import { Card, Result, Stack, Table, Text, TextButton } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";

import type { DawneerClient } from "../api/client";
import { reasonText } from "../lib/listingReport";
import { listingRefusal } from "../lib/listingReview";
import { Failed } from "../parts/Failed";
import { PageButtons } from "../parts/PageButtons";

/** Members' reports waiting for a decision, oldest first, page by page. */
export function ReportListPage({ client }: { client: DawneerClient }) {
  const [cursors, setCursors] = useState<string[]>([]);
  const cursor = cursors.at(-1);
  const page = useQuery({ queryKey: ["review-reports", cursor ?? ""], queryFn: () => client.staffReports(cursor) });
  const next = page.data?.next_page_token;

  return (
    <Stack as="section" gap="16">
      <Stack gap="4">
        <Text as="h1" typography="title">
          매물 신고
        </Text>
        <Text as="p" typography="body-small" color="tertiary">
          회원이 신고한 매물을 오래된 것부터 봅니다.
        </Text>
      </Stack>
      <Card gap="16">
        {page.isError ? (
          <Failed title="신고를 불러오지 못했습니다" why={listingRefusal(page.error)} query={page} />
        ) : page.data?.items.length === 0 ? (
          <Result title="결정을 기다리는 신고가 없습니다" />
        ) : (
          <Table
            label="매물 신고"
            rows={page.data?.items}
            rowKey={(report) => report.report_id}
            columns={[
              {
                title: "신고 이유",
                rowHeader: true,
                nowrap: true,
                cell: (report) => (
                  <TextButton href={`#/reports/${report.listing_id}/${report.report_id}`}>
                    {reasonText(report.reason)}
                  </TextButton>
                ),
              },
              { title: "회원이 적은 글", wide: true, cell: (report) => report.memo },
              { title: "신고 수", nowrap: true, cell: (report) => `${formatNumber(report.reports_of_listing)}건` },
              { title: "신고한 때", nowrap: true, cell: (report) => formatTime(report.reported_at) },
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
