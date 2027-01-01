/** @jsxImportSource @perfectory/ui */
import { formatNumber, formatTime } from "@perfectory/korean";
import { Card, TextButton } from "@perfectory/ui";

import { reasonText } from "../lib/listingReport";
import { listingRefusal } from "../lib/listingReview";
import { staffReportsInfiniteOptions } from "@perfectory/platform/listing/query";
import { usePages } from "@perfectory/ui/read";
import { paged, rowsOf } from "../lib/asks";
import { Screen } from "../parts/Screen";
import { Listed } from "../parts/Shown";

/** Members' reports waiting for a decision, oldest first, page by page. */
export function ReportListPage() {
  const read = usePages(paged(staffReportsInfiniteOptions()));

  return (
    <Screen title="매물 신고" note="회원이 신고한 매물을 오래된 것부터 봅니다.">
      <Card gap="16">
        <Listed
          read={read}
          rows={rowsOf(read)}
          lost={{ title: "신고를 불러오지 못했습니다", why: listingRefusal }}
          none="결정을 기다리는 신고가 없습니다"
          label="매물 신고"
          rowKey={(report) => report.report_id}
          columns={[
            {
              title: "신고 이유",
              rowHeader: true,
              nowrap: true,
                cell: (report) => (
                  <TextButton href={`/reports/${report.listing_id}/${report.report_id}`}>
                    {reasonText(report.reason)}
                  </TextButton>
                ),
            },
            { title: "회원이 적은 글", wide: true, cell: (report) => report.memo },
            { title: "신고 수", nowrap: true, cell: (report) => `${formatNumber(report.reports_of_listing)}건` },
            { title: "신고한 때", nowrap: true, cell: (report) => formatTime(report.reported_at) },
          ]}
        />
      </Card>
    </Screen>
  );
}
