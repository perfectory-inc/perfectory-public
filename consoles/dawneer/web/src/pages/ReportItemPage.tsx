/** @jsxImportSource @perfectory/ui */
import { formatNumber, formatPnu, formatTime } from "@perfectory/korean";
import { Badge, Card, Grid, InfoList, SegmentedControl, Skeleton, Stack, Text, TextButton } from "@perfectory/ui";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import type { DawneerClient, ListingReport, ReportDecision, ReviewReport } from "../api/client";
import { ConfirmAction } from "../components/ConfirmAction";
import { shortId } from "../lib/documents";
import {
  DECISION_LABEL,
  decisionEffects,
  decisionOutcome,
  decisionRequest,
  REPORT_REASON_LABEL,
  RESTRICT_DAYS,
  type RestrictDays,
  reportRefusal,
} from "../lib/listingReport";
import { descriptionText, LISTING_STATUS, listingTitle } from "../lib/listingReview";
import { Failed } from "../parts/Failed";

type Decision = ReportDecision["decision"];
const DECISIONS = Object.keys(DECISION_LABEL) as Decision[];

function Title({ children }: { children: string }) {
  return (
    <Text as="h2" typography="body" strong>
      {children}
    </Text>
  );
}

function Member({ id }: { id: string }) {
  return (
    <TextButton href={`#/members/${id}`} title={id}>
      회원 {shortId(id)}
    </TextButton>
  );
}

/** One report: what the member said, the listing as it stands, its other reports, and the one decision. */
export function ReportItemPage({ client, reportId }: { client: DawneerClient; reportId: string }) {
  const queries = useQueryClient();
  const view = useQuery({
    queryKey: ["review-report", reportId],
    queryFn: () => client.reviewReport(reportId),
  });
  const [days, setDays] = useState<RestrictDays>(RESTRICT_DAYS[0] ?? 7);
  const [outcome, setOutcome] = useState<string | null>(null);

  const back = (
    <Text typography="body-small">
      <TextButton href="#/reports" back color="neutral">
        매물 신고
      </TextButton>
    </Text>
  );
  if (view.isError)
    return (
      <Stack as="section" gap="16">
        {back}
        <Failed title="신고를 불러오지 못했습니다" why={reportRefusal(view.error)} query={view} />
      </Stack>
    );
  if (view.isPending)
    return (
      <Stack as="section" gap="16">
        {back}
        <div aria-busy="true" aria-label="신고를 불러오는 중">
          <Skeleton size="block" />
        </div>
      </Stack>
    );

  const { report, listing, other_reports: others, owner_restrictions: restrictions } = view.data;
  const now = Date.now();
  const restricted = restrictions
    .filter((r) => Date.parse(r.until) > now)
    .map((r) => `${formatTime(r.until)}까지`)
    .join(", ");
  const status = listing && LISTING_STATUS[listing.status];
  const decide = async (decision: Decision, note: string) => {
    const next: ReviewReport = await client.decideReport(reportId, decisionRequest(decision, note, days));
    setOutcome(decisionOutcome(decision, listing?.status, next.listing?.status));
    queries.setQueryData(["review-report", reportId], next);
    void queries.invalidateQueries({ queryKey: ["review-reports"] });
  };

  return (
    <Stack as="section" gap="16">
      {back}
      <Stack row wrap gap="8">
        <Text as="h1" typography="title">
          {REPORT_REASON_LABEL[report.reason]}
        </Text>
        {report.decision ? <Badge color="grey">결정함</Badge> : <Badge color="yellow">결정 대기</Badge>}
        <Text typography="body-small" color="tertiary">
          {formatTime(report.reported_at)}에 신고
        </Text>
      </Stack>
      <Grid min="480">
        <Stack gap="16">
          <Card>
            <Title>신고</Title>
            <InfoList
              rows={[
                ["회원이 적은 글", report.memo],
                ["신고한 회원", <Member key="reporter" id={report.reporter_member_id} />],
                ["이 매물의 신고", `${formatNumber(report.reports_of_listing)}건`],
              ]}
            />
          </Card>
          <Card>
            <Title>매물</Title>
            {listing && status ? (
              <InfoList
                rows={[
                  [
                    "매물",
                    <TextButton key="listing" href={`#/listings/${listing.listing_id}`}>
                      {listingTitle(listing)}
                    </TextButton>,
                  ],
                  [
                    "지금 상태",
                    <Badge key="status" color={status[0]}>
                      {status[1]}
                    </Badge>,
                  ],
                  [
                    "신고한 뒤",
                    listing.version === report.listing_version
                      ? "바뀌지 않았습니다."
                      : "매물이 바뀌었습니다. 여기 보이는 것은 바뀐 뒤의 내용입니다.",
                  ],
                  ["필지", listing.primary_pnu && formatPnu(listing.primary_pnu)],
                  ["설명", descriptionText(listing.description)],
                ]}
              />
            ) : (
              <Text as="p" typography="body-small" color="tertiary">
                보관 기간이 끝나 지워진 매물입니다.
              </Text>
            )}
          </Card>
          <Card>
            <Title>매물을 올린 회원</Title>
            <InfoList
              rows={[
                ["회원", report.owner_member_id && <Member key="owner" id={report.owner_member_id} />],
                report.brokerage_id && ["중개사무소", shortId(report.brokerage_id)],
                report.business_id && ["사업자", shortId(report.business_id)],
                ["올리기 제한", restricted],
              ]}
            />
          </Card>
          {others.length > 0 && (
            <Card>
              <Title>같은 매물의 다른 신고</Title>
              <Stack as="ul" gap="8">
                {others.map((other) => (
                  <li key={other.report_id}>
                    <Text typography="body-small">
                      <TextButton href={`#/reports/${other.report_id}`}>{REPORT_REASON_LABEL[other.reason]}</TextButton>{" "}
                      {formatTime(other.reported_at)} · {other.decision ? DECISION_LABEL[other.decision.decision] : "결정 대기"}
                    </Text>
                  </li>
                ))}
              </Stack>
            </Card>
          )}
        </Stack>
        <Card>
          <Title>결정</Title>
          {outcome && (
            <Text as="p" typography="body-small" color="positive" role="status">
              {outcome}
            </Text>
          )}
          {report.decision ? (
            <Decided decision={report.decision} />
          ) : (
            <>
              <Text as="p" typography="body-small" color="tertiary">
                하나를 고르면 무엇이 바뀌는지 먼저 보여 드립니다.
              </Text>
              <Stack row wrap gap="8">
                {DECISIONS.map((decision) => (
                  <ConfirmAction
                    key={decision}
                    label={DECISION_LABEL[decision]}
                    title={`신고 처리: ${DECISION_LABEL[decision]}`}
                    now={[
                      ["신고 이유", REPORT_REASON_LABEL[report.reason]],
                      ["매물", listing && status ? `${listingTitle(listing)} (${status[1]})` : "지워짐"],
                      ["올리기 제한", restricted],
                    ]}
                    seen={listing?.version}
                    effects={decisionEffects(decision, days, listing?.status)}
                    memo="그렇게 처리하는 이유"
                    memoHelp="직원만 봅니다. 신고한 회원과 매물을 올린 회원에게는 보이지 않습니다."
                    memoOptional={decision === "dismiss"}
                    danger={decision === "take_down" || decision === "restrict"}
                    onConfirm={(note) => decide(decision, note)}
                    refusal={reportRefusal}
                  >
                    {decision === "restrict" && (
                      <Stack row>
                        <SegmentedControl
                          label="올리기 제한 기간"
                          size="m"
                          value={String(days)}
                          items={RESTRICT_DAYS.map((d) => ({ value: String(d), label: `${d}일` }))}
                          onChange={(value) => setDays(Number(value) as RestrictDays)}
                        />
                      </Stack>
                    )}
                  </ConfirmAction>
                ))}
              </Stack>
            </>
          )}
        </Card>
      </Grid>
    </Stack>
  );
}

/** What was decided, when, by whom and why. */
function Decided({ decision }: { decision: NonNullable<ListingReport["decision"]> }) {
  return (
    <InfoList
      rows={[
        ["결정", DECISION_LABEL[decision.decision]],
        decision.restrict_until && ["제한이 끝나는 때", formatTime(decision.restrict_until)],
        ["결정한 때", formatTime(decision.decided_at)],
        ["결정한 직원", <Text key="staff" title={decision.decided_by}>{shortId(decision.decided_by)}</Text>],
        ["처리한 이유", decision.note],
      ]}
    />
  );
}
