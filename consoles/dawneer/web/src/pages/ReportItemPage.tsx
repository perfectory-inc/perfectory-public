/** @jsxImportSource @perfectory/ui */
import { formatNumber, formatTime } from "@perfectory/korean";
import { Badge, Card, Grid, InfoList, SegmentedControl, Skeleton, Stack, Text, TextButton } from "@perfectory/ui";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import type { DawneerClient, ListingCase, ListingReport } from "../api/client";
import { ConfirmAction } from "../components/ConfirmAction";
import { shortId } from "../lib/documents";
import {
  DECISION_LABEL,
  decisionEffects,
  decisionOutcome,
  decisionRequest,
  decisionText,
  reasonText,
  type ReportDecision,
  RESTRICT_DAYS,
} from "../lib/listingReport";
import { descriptionText, listingRefusal, listingStatus, listingTitle, whereText } from "../lib/listingReview";
import { useStaffNames } from "../lib/staffNames";
import { Failed } from "../parts/Failed";

const DECISIONS = Object.keys(DECISION_LABEL) as ReportDecision[];
const KIND = { brokerage: "중개사무소", business: "사업자" } as const;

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
export function ReportItemPage({ client, listingId, reportId }: {
  client: DawneerClient;
  listingId: string;
  reportId: string;
}) {
  const queries = useQueryClient();
  const view = useQuery({ queryKey: ["listing-case", listingId], queryFn: () => client.staffListingCase(listingId) });
  const [days, setDays] = useState(RESTRICT_DAYS[0] ?? 7);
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
        <Failed title="신고를 불러오지 못했습니다" why={listingRefusal(view.error)} query={view} />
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

  const { listing: seen, facts, fingerprint, reports } = view.data;
  const report = reports.find((each) => each.report_id === reportId);
  if (!report)
    return (
      <Stack as="section" gap="16">
        {back}
        <Failed title="신고를 불러오지 못했습니다" why="이 매물에 그런 신고가 없습니다." query={view} />
      </Stack>
    );
  const others = reports.filter((each) => each !== report);
  const listing = seen?.listing;
  const state = seen?.state ?? undefined;
  const status = state ? listingStatus(state) : [];
  const restricted = facts.restricted_until ? `${formatTime(facts.restricted_until)}까지` : "";
  const decide = async (decision: ReportDecision, note: string) => {
    try {
      const next = await client.decideListingCase(
        listingId,
        decisionRequest(fingerprint, reportId, decision, note, days),
      );
      setOutcome(decisionOutcome(decision, state, next.listing?.state ?? undefined));
      queries.setQueryData<ListingCase>(["listing-case", listingId], next);
      void queries.invalidateQueries({ queryKey: ["review-reports"] });
    } catch (error) {
      // What was seen may be no longer how it stands: it is read again under the refusal.
      void view.refetch();
      throw error;
    }
  };

  return (
    <Stack as="section" gap="16">
      {back}
      <Stack row wrap gap="8">
        <Text as="h1" typography="title">
          {reasonText(report.reason)}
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
            {seen && listing ? (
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
                    <Stack key="status" row wrap gap="4">
                      {status.map(([color, word]) => (
                        <Badge key={word} color={color}>
                          {word}
                        </Badge>
                      ))}
                    </Stack>,
                  ],
                  [
                    "신고한 뒤",
                    listing.version === report.listing_version
                      ? "바뀌지 않았습니다."
                      : "매물이 바뀌었습니다. 여기 보이는 것은 바뀐 뒤의 내용입니다.",
                  ],
                  ["주소", whereText(seen)],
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
                report.organization_id && [
                  state?.organization_kind ? KIND[state.organization_kind] : "사무소나 사업자",
                  shortId(report.organization_id),
                ],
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
                      <TextButton href={`#/reports/${listingId}/${other.report_id}`}>
                        {reasonText(other.reason)}
                      </TextButton>{" "}
                      {formatTime(other.reported_at)} ·{" "}
                      {other.decision ? decisionText(other.decision.decision) : "결정 대기"}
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
            <Decided client={client} decision={report.decision} />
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
                      ["신고 이유", reasonText(report.reason)],
                      [
                        "매물",
                        listing ? `${listingTitle(listing)} (${status.map(([, word]) => word).join(", ")})` : "지워짐",
                      ],
                      ["올리기 제한", restricted],
                    ]}
                    seen={fingerprint}
                    effects={decisionEffects(decision, days, state)}
                    memo="그렇게 처리하는 이유"
                    memoHelp="직원만 봅니다. 신고한 회원과 매물을 올린 회원에게는 보이지 않습니다."
                    memoOptional={decision === "dismiss"}
                    danger={decision === "take_down" || decision === "restrict"}
                    onConfirm={(note) => decide(decision, note)}
                    refusal={listingRefusal}
                  >
                    {decision === "restrict" && (
                      <Stack row>
                        <SegmentedControl
                          label="올리기 제한 기간"
                          size="m"
                          value={String(days)}
                          items={RESTRICT_DAYS.map((d) => ({ value: String(d), label: `${d}일` }))}
                          onChange={(value) => setDays(Number(value))}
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
function Decided({ client, decision }: { client: DawneerClient; decision: NonNullable<ListingReport["decision"]> }) {
  const staffName = useStaffNames(client, [decision.decided_by]);
  return (
    <InfoList
      rows={[
        ["결정", decisionText(decision.decision)],
        decision.restrict_until && ["제한이 끝나는 때", formatTime(decision.restrict_until)],
        ["결정한 때", formatTime(decision.decided_at)],
        ["결정한 직원", <Text key="staff" title={decision.decided_by}>{staffName(decision.decided_by)}</Text>],
        ["처리한 이유", decision.note],
      ]}
    />
  );
}
