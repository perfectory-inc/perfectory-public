/** @jsxImportSource @perfectory/ui */
import { descriptionText, formatNumber, formatTime } from "@perfectory/korean";
import { Badge, Card, Checkbox, Grid, InfoList, MultilineTextField, SegmentedControl, Skeleton, Stack, Text, TextButton } from "@perfectory/ui";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import type { DawneerClient, ListingCase, ListingDecision, ListingReport } from "../api/client";
import { ConfirmAction } from "../components/ConfirmAction";
import { shortId } from "../lib/documents";
import {
  DECISION_LABEL,
  decisionEffects,
  decisionOutcome,
  decisionRequest,
  decidedText,
  OTHER,
  REPORT_REASONS,
  reasonText,
  type ReportDecision,
  type ReportReason,
  RESTRICT_DAYS,
  type RestrictDays,
  restrictsUntil,
  staffOnly,
  toldLister,
} from "../lib/listingReport";
import { listingRefusal, listingStatus, listingTitle, whereText } from "../lib/listingReview";
import { useStaffNames } from "../lib/staffNames";
import { Failed } from "../parts/Failed";
import { ListingReports } from "./ListingReports";
import { Removals } from "./Removals";
import { Removed } from "./Removed";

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
    <TextButton href={`/members/${id}`} title={id}>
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
  // What staff restrict for: what the report says until they change it.
  const [changed, setChanged] = useState<ReportReason[] | null>(null);
  const [told, setTold] = useState("");
  const [outcome, setOutcome] = useState<string | null>(null);

  const back = (
    <Text typography="body-small">
      <TextButton href="/reports" back color="neutral">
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
        <div role="progressbar" aria-busy="true" aria-label="신고를 불러오는 중">
          <Skeleton size="block" />
        </div>
      </Stack>
    );

  const { listing: seen, facts, fingerprint, reports, actions } = view.data;
  const report = reports.find((each) => each.report_id === reportId);
  if (!report)
    return (
      <Stack as="section" gap="16">
        {back}
        <Failed title="신고를 불러오지 못했습니다" why="이 매물에 그런 신고가 없습니다." query={view} />
      </Stack>
    );
  const reasons = changed ?? [report.reason];
  const listing = seen?.listing;
  const state = seen?.state ?? undefined;
  const status = state ? listingStatus(state) : [];
  const restricted = facts.restricted_until ? `${formatTime(facts.restricted_until)}까지` : "";
  const until = restrictsUntil(report.decision);
  const decide = async (decision: ListingDecision, said: (next: ListingCase) => string) => {
    try {
      const next = await client.decideListingCase(listingId, decision);
      setOutcome(said(next));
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
                    <TextButton key="listing" href={`/listings/${listing.listing_id}`}>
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
                  ["설명", descriptionText(listing.description, "\n")],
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
          <Removals client={client} removals={view.data.removals} />
          <ListingReports title="같은 매물의 다른 신고" reports={reports.filter((each) => each !== report)} />
        </Stack>
        <Card>
          <Title>결정</Title>
          {outcome && (
            <Text as="p" typography="body-small" color="positive" role="status">
              {outcome}
            </Text>
          )}
          {report.decision ? (
            <>
              <Decided client={client} decision={report.decision} />
              {/* The case says a report of the listing restricts now; which one, its own decision. */}
              {until &&
                actions.some(({ action }) => action === "lift_restriction") && (
                  <Stack row>
                    <ConfirmAction
                      label="올리기 제한 풀기"
                      confirm="풀기"
                      title="올리기 제한을 풀까요?"
                      now={[
                        ["제한이 끝나는 때", formatTime(until)],
                        ["제한한 이유", report.decision.note],
                      ]}
                      seen={fingerprint}
                      effects={[
                        "매물을 올린 회원과, 그 사무소나 사업자가 다시 매물을 올릴 수 있고, 막혔던 회원에게 알림이 갑니다.",
                        "다른 신고로 건 제한이 남아 있으면 그 제한은 그대로이고 알림도 가지 않습니다.",
                        "이 매물은 바뀌지 않습니다.",
                      ]}
                      memo={staffOnly("푸는 이유")}
                      memoMax={2000}
                      onConfirm={(reason) =>
                        decide(
                          { fingerprint, decision: { action: "lift_restriction", report_id: reportId, reason } },
                          () => "올리기 제한을 풀었습니다.",
                        )
                      }
                      refusal={listingRefusal}
                    />
                  </Stack>
                )}
            </>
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
                    memo={staffOnly("그렇게 처리하는 이유")}
                    memoOptional={decision === "dismiss"}
                    danger={decision === "take_down" || decision === "restrict"}
                    onConfirm={(note) =>
                      decide(decisionRequest(fingerprint, reportId, decision, note, days, reasons, told), (next) =>
                        decisionOutcome(decision, state, next.listing?.state ?? undefined),
                      )
                    }
                    refusal={listingRefusal}
                  >
                    {decision === "restrict" && (
                      <Stack gap="16">
                        <Stack row>
                          <SegmentedControl
                            label="올리기 제한 기간"
                            size="m"
                            value={String(days)}
                            items={RESTRICT_DAYS.map((d) => ({ value: String(d), label: `${d}일` }))}
                            onChange={(value) => setDays(Number(value) as RestrictDays)}
                          />
                        </Stack>
                        <Stack gap="4">
                          <Text as="h3" typography="body-small" strong>
                            {toldLister("제한하는 이유")}
                          </Text>
                          {REPORT_REASONS.map(({ code, label }, at) => (
                            <Checkbox
                              key={code}
                              label={label}
                              checked={reasons.includes(code)}
                              onChange={(on) =>
                                setChanged(on ? [...reasons, code] : reasons.filter((one) => one !== code))
                              }
                              check={at === 0 && reasons.length === 0 ? "이유를 하나는 골라 주세요." : undefined}
                            />
                          ))}
                        </Stack>
                        {reasons.includes(OTHER) && (
                          <MultilineTextField
                            label="회원에게 보일 이유"
                            help="적은 그대로 보입니다. 개인정보와 신고한 사람을 알 수 있는 말은 쓰지 마세요."
                            required
                            maxLength={2000}
                            value={told}
                            onChange={setTold}
                          />
                        )}
                      </Stack>
                    )}
                  </ConfirmAction>
                ))}
              </Stack>
            </>
          )}
          <Removed
            view={view.data}
            onRestore={(reason) =>
              decide({ fingerprint, decision: { action: "restore", reason } }, () => "내리기 전 모습으로 되돌렸습니다.")
            }
          />
        </Card>
      </Grid>
    </Stack>
  );
}

type Decision = NonNullable<ListingReport["decision"]>;

/** What was decided, when, by whom and why, and the same of its being taken back. */
function Decided({ client, decision }: { client: DawneerClient; decision: Decision }) {
  const { undone } = decision;
  const staffName = useStaffNames(client, undone ? [decision.decided_by, undone.undone_by] : [decision.decided_by]);
  return (
    <InfoList
      rows={[
        ["결정", decidedText(decision)],
        decision.restrict_until && ["제한이 끝나는 때", formatTime(decision.restrict_until)],
        decision.reasons && [
          "매도자가 읽는 이유",
          [...decision.reasons.map(reasonText), decision.told].filter(Boolean).join(", "),
        ],
        ["결정한 때", formatTime(decision.decided_at)],
        ["결정한 직원", <Text key="staff" title={decision.decided_by}>{staffName(decision.decided_by)}</Text>],
        ["처리한 이유", decision.note],
        undone && ["거둔 때", formatTime(undone.undone_at)],
        undone && ["거둔 직원", <Text key="undone" title={undone.undone_by}>{staffName(undone.undone_by)}</Text>],
        undone && ["거둔 이유", undone.reason],
      ]}
    />
  );
}
