/** @jsxImportSource @perfectory/ui */
import { formatTime } from "@perfectory/korean";
import { Card, Stack, Text, TextButton } from "@perfectory/ui";

import type { Report as ListingReport } from "@perfectory/platform/listing";
import { decidedText, reasonText } from "../lib/listingReport";

/** Reports of one listing, each with what was decided; nothing when there are none. */
export function ListingReports({ title, reports }: { title: string; reports: readonly ListingReport[] }) {
  if (reports.length === 0) return null;
  return (
    <Card>
      <Text as="h2" typography="body" strong>
        {title}
      </Text>
      <Stack as="ul" gap="8">
        {reports.map((report) => (
          <li key={report.report_id}>
            <Text typography="body-small">
              <TextButton href={`/reports/${report.listing_id}/${report.report_id}`}>{reasonText(report.reason)}</TextButton>{" "}
              {formatTime(report.reported_at)} · {report.decision ? decidedText(report.decision) : "결정 대기"}
            </Text>
          </li>
        ))}
      </Stack>
    </Card>
  );
}
