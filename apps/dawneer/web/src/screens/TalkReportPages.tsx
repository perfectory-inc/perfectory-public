/** @jsxImportSource @perfectory/ui */
import { formatNumber, formatTime } from "@perfectory/korean";
import { Badge, Card, ChatBubbles, Grid, InfoList, Result, Skeleton, Stack, Table, Text, TextButton } from "@perfectory/ui";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import type { ConversationReport, ConversationReportCase, ConversationReportVerdict, DawneerClient } from "../api/client";
import { ConfirmAction } from "../components/ConfirmAction";
import { shortId } from "../lib/documents";
import { type StaffNameOf, useStaffNames } from "../lib/staffNames";
import { REPORT_REASON, reportedBubbles, reportedText, talkReportRefusal, VERDICT } from "../lib/talkReport";
import { Failed } from "../parts/Failed";
import { PageButtons } from "../parts/PageButtons";
import { Section } from "./Section";

const Member = ({ id }: { id: string }) => (
  <TextButton href={`/members/${id}`} title={id}>
    회원 {shortId(id)}
  </TextButton>
);

/** Who wrote the reported message: a member, or one of the brokerage's own staff. */
function Writer({ of: { writer_member_id, writer_staff_id }, name }: { of: ConversationReport; name: StaffNameOf }) {
  if (writer_member_id) return <Member id={writer_member_id} />;
  return writer_staff_id ? `담당자 ${name(writer_staff_id)}` : "지워진 회원";
}

/** Members' reports of messages waiting for a decision, oldest first, page by page. */
export function TalkReportListPage({ client }: { client: DawneerClient }) {
  const [cursors, setCursors] = useState<string[]>([]);
  const cursor = cursors.at(-1);
  const page = useQuery({ queryKey: ["talk-reports", cursor ?? ""], queryFn: () => client.talkReports(cursor) });
  const next = page.data?.next_page_token;
  const name = useStaffNames(client, page.data?.items.map(({ writer_staff_id }) => writer_staff_id) ?? []);

  return (
    <Stack as="section" gap="16">
      <Stack gap="4">
        <Text as="h1" typography="title">
          대화 신고
        </Text>
        <Text as="p" typography="body-small" color="tertiary">
          회원이 대화에서 받은 글을 신고한 것입니다. 오래된 것부터 봅니다.
        </Text>
      </Stack>
      <Card gap="16">
        {page.isError ? (
          <Failed title="신고를 불러오지 못했습니다" why={talkReportRefusal(page.error)} query={page} />
        ) : page.data?.items.length === 0 ? (
          <Result title="결정을 기다리는 신고가 없습니다" />
        ) : (
          <Table
            label="대화 신고"
            rows={page.data?.items}
            rowKey={(report) => report.report_id}
            columns={[
              {
                title: "신고 이유",
                rowHeader: true,
                wide: true,
                cell: (report) => (
                  <TextButton href={`/talk-reports/${report.report_id}`}>{REPORT_REASON[report.reason]}</TextButton>
                ),
              },
              { title: "글을 쓴 사람", nowrap: true, cell: (report) => <Writer of={report} name={name} /> },
              {
                title: "이 사람이 받은 신고",
                nowrap: true,
                cell: (report) => `${formatNumber(report.reports_of_writer)}건`,
              },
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

/** One report: the message with those around it, and the one decision. */
export function TalkReportPage({ client, reportId }: { client: DawneerClient; reportId: string }) {
  const view = useQuery({
    queryKey: ["talk-report", reportId],
    queryFn: () => client.talkReport(reportId),
    // Every read is one audit event: only opening the report reads it, not a window coming back.
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
    // What members wrote to each other does not stay behind the closed screen.
    gcTime: 0,
  });
  return (
    <Stack as="section" gap="16">
      <Text typography="body-small">
        <TextButton href="/talk-reports" back color="neutral">
          대화 신고
        </TextButton>
      </Text>
      {view.data ? (
        <Opened client={client} view={view.data} reread={view.refetch} />
      ) : view.isError ? (
        <Failed title="신고를 불러오지 못했습니다" why={talkReportRefusal(view.error)} query={view} />
      ) : (
        <div role="progressbar" aria-busy="true" aria-label="신고를 불러오는 중">
          <Skeleton size="block" />
        </div>
      )}
    </Stack>
  );
}

function Opened({ client, view, reread }: { client: DawneerClient; view: ConversationReportCase; reread: () => unknown }) {
  const queries = useQueryClient();
  const { report, memo } = view;
  const { report_id, decision } = report;
  const name = useStaffNames(client, [report.writer_staff_id, decision?.decided_by]);
  const decide = async (verdict: ConversationReportVerdict) => {
    try {
      const decided = await client.decideTalkReport(report_id, verdict);
      queries.setQueryData<ConversationReportCase>(["talk-report", report_id], { ...view, report: decided });
      void queries.invalidateQueries({ queryKey: ["talk-reports"] });
    } catch (error) {
      // Someone else may have decided it: how it stands is read again under the refusal.
      void reread();
      throw error;
    }
  };
  const act = {
    now: [
      ["신고 이유", REPORT_REASON[report.reason]],
      ["신고된 글", reportedText(view)],
    ] as [string, string][],
    seen: decision?.decided_at,
    refusal: talkReportRefusal,
  };

  return (
    <>
      <Stack row wrap gap="8">
        <Text as="h1" typography="title">
          {REPORT_REASON[report.reason]}
        </Text>
        {decision ? <Badge color="grey">결정함</Badge> : <Badge color="yellow">결정 대기</Badge>}
        <Text typography="body-small" color="tertiary">
          {formatTime(report.reported_at)}에 신고
        </Text>
      </Stack>
      <Grid min="480">
        <Stack gap="16">
          <Section title="신고">
            <InfoList
              rows={[
                ["신고된 글", <Text key="text" lines>{reportedText(view)}</Text>],
                ["회원이 덧붙인 말", memo && <Text key="memo" lines>{memo}</Text>],
                ["신고한 회원", <Member key="reporter" id={report.reporter_member_id} />],
                ["글을 쓴 사람", <Writer key="writer" of={report} name={name} />],
                ["이 사람이 받은 신고", `${formatNumber(report.reports_of_writer)}건`],
              ]}
            />
          </Section>
          <Section title="결정">
            {decision ? (
              <InfoList
                rows={[
                  ["결정", VERDICT[decision.decision]],
                  ["결정한 때", formatTime(decision.decided_at)],
                  ["결정한 직원", <Text key="staff" title={decision.decided_by}>{name(decision.decided_by)}</Text>],
                ]}
              />
            ) : (
              <>
                <Text as="p" typography="body-small" color="tertiary">
                  {report.writer_member_id
                    ? "여기서는 결정을 적기만 합니다. 회원을 정지해야 하면 글을 쓴 회원을 눌러 정지한 다음, 돌아와서 「조치함」을 누르세요."
                    : "여기서는 결정을 적기만 합니다."}
                </Text>
                <Stack row wrap gap="8">
                  <ConfirmAction
                    {...act}
                    label="조치함"
                    title="조치했다고 적을까요?"
                    effects={[
                      "이 신고가 목록에서 빠집니다. 한 번 적으면 바꿀 수 없습니다.",
                      "회원을 정지하지는 않습니다. 정지는 회원 화면에서 따로 합니다.",
                      "신고한 회원에게도, 글을 쓴 사람에게도 알리지 않습니다.",
                    ]}
                    onConfirm={() => decide("acted")}
                  />
                  <ConfirmAction
                    {...act}
                    label="문제 없음"
                    title="문제가 없다고 적을까요?"
                    effects={[
                      "이 신고가 목록에서 빠집니다. 한 번 적으면 바꿀 수 없습니다.",
                      "신고한 회원에게도, 글을 쓴 사람에게도 알리지 않습니다.",
                    ]}
                    onConfirm={() => decide("no_problem")}
                  />
                </Stack>
              </>
            )}
          </Section>
        </Stack>
        <Section
          title="신고된 글과 앞뒤 글"
          note="앞뒤로 다섯 개까지만 보입니다. 신고를 열거나 사진을 크게 볼 때마다 누가 보았는지 기록이 남습니다."
        >
          <ChatBubbles
            who="상대"
            me="신고한 쪽"
            items={reportedBubbles(view, (id, size) => client.talkReportPhoto(report_id, id, size))}
            onResend={() => undefined}
            none="보관 기간이 끝나 보일 글이 없습니다."
          />
        </Section>
      </Grid>
    </>
  );
}
