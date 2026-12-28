/** @jsxImportSource @perfectory/ui */
import { formatNumber, formatTime } from "@perfectory/korean";
import { Badge, Card, Result, Skeleton, Stack, Table, Text, TextButton } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";

import { ApiError, type DawneerClient, type StaffInquiry, type StaffInquiryPage } from "../api/client";
import { Failed } from "../parts/Failed";
import { ListAndOne, One } from "../parts/ListAndOne";
import { PageButtons } from "../parts/PageButtons";

type Head = StaffInquiryPage["inquiries"][number];

const BLOCKED: Record<NonNullable<StaffInquiry["blocked"]>, string> = {
  virus: "바이러스 검사를 통과하지 못해 내용을 열지 않습니다.",
  too_large: "10MB보다 커서 내용을 열지 않습니다.",
};

function refusal(error: Error): string {
  if (!(error instanceof ApiError)) return "서버에 닿지 못했습니다. 잠시 뒤 다시 하세요.";
  if (error.status === 403) return "문의함을 볼 권한이 없습니다.";
  if (error.status === 404) return "없는 메일이거나 보관 기간(3년)이 지났습니다.";
  if (error.status === 503) return "문의함이 아직 준비되지 않았습니다.";
  return "서버가 답하지 않았습니다. 잠시 뒤 다시 하세요.";
}

const sender = (mail: Head) => [mail.from_name, mail.from_address].filter(Boolean).join(" · ") || "보낸 사람 없음";
/** A reply in the staff member's own mail program. The address is a stranger's: nothing in it may add a header. */
const replyTo = (address: string, about: string | null) =>
  `mailto:${encodeURIComponent(address).replaceAll("%40", "@")}?subject=${encodeURIComponent(`Re: ${about ?? ""}`)}`;
const subject = (mail: Head) => mail.subject || "제목 없음";
const kilobytes = (bytes: number) => `${formatNumber(Math.ceil(bytes / 1024))}KB`;

function Marks({ of: mail }: { of: Head }) {
  return (
    <>
      {mail.spam && <Badge color="yellow">스팸</Badge>}
      {mail.blocked === "virus" && <Badge color="red">바이러스 의심</Badge>}
    </>
  );
}

/** Customers' mails to the inquiry address, with the one opened beside them. */
export function InquiriesPage({ client, inquiryId }: { client: DawneerClient; inquiryId: string | null }) {
  return (
    <ListAndOne
      list={<InquiryList client={client} openedId={inquiryId} />}
      one={inquiryId && <Inquiry key={inquiryId} client={client} inquiryId={inquiryId} />}
    />
  );
}

/** The mails newest first, page by page. */
function InquiryList({ client, openedId }: { client: DawneerClient; openedId: string | null }) {
  const [cursors, setCursors] = useState<string[]>([]);
  const cursor = cursors.at(-1);
  const page = useQuery({
    queryKey: ["staff-inquiries", cursor ?? ""],
    queryFn: () => client.staffInquiries(cursor),
  });
  const next = page.data?.next_before;

  return (
    <Stack as="section" gap="16">
      <Stack gap="4">
        <Text as="h1" typography="title">
          문의함
        </Text>
        <Text as="p" typography="body-small" color="tertiary">
          손님이 문의 주소로 보낸 메일입니다. 답장은 회사 메일로 합니다.
        </Text>
      </Stack>
      <Card gap="16">
        {page.isError ? (
          <Failed title="문의를 불러오지 못했습니다" why={refusal(page.error)} query={page} />
        ) : page.data?.inquiries.length === 0 ? (
          <Result title="받은 문의가 없습니다" />
        ) : (
          <Table
            label="문의"
            rows={page.data?.inquiries}
            rowKey={(mail) => mail.inquiry_id}
            current={(mail) => mail.inquiry_id === openedId}
            columns={[
              {
                title: "제목",
                rowHeader: true,
                wide: true,
                cell: (mail) => (
                  <Stack row wrap gap="4">
                    <TextButton href={`/inquiries/${mail.inquiry_id}`}>{subject(mail)}</TextButton>
                    <Marks of={mail} />
                  </Stack>
                ),
              },
              { title: "보낸 사람", cell: sender },
              { title: "받은 때", nowrap: true, cell: (mail) => formatTime(mail.received_at) },
            ]}
          />
        )}
        <PageButtons
          previous={cursors.length > 0 && (() => setCursors(cursors.slice(0, -1)))}
          next={Boolean(next) && (() => next && setCursors([...cursors, next]))}
        />
        <Text as="p" typography="caption" color="tertiary">
          받은 날부터 3년 뒤 지워집니다. 메일을 열 때마다 누가 보았는지 기록이 남습니다.
        </Text>
      </Card>
    </Stack>
  );
}

/** One customer's mail, as text alone. */
function Inquiry({ client, inquiryId }: { client: DawneerClient; inquiryId: string }) {
  const mail = useQuery({
    queryKey: ["staff-inquiry", inquiryId],
    queryFn: () => client.staffInquiry(inquiryId),
    // Every read is one audit event: only opening the mail reads it, not a window coming back.
    refetchOnWindowFocus: false,
  });

  return (
    <One title={mail.data && subject(mail.data)} href="/inquiries">
      {mail.isError ? (
        <Failed title="문의를 불러오지 못했습니다" why={refusal(mail.error)} query={mail} />
      ) : !mail.data ? (
        <div role="progressbar" aria-busy="true" aria-label="문의를 불러오는 중">
          <Skeleton size="block" />
        </div>
      ) : (
        <>
          <Stack row wrap gap="8">
            <Marks of={mail.data} />
            <Text typography="body-small" color="tertiary">
              {sender(mail.data)} · {formatTime(mail.data.received_at)}
            </Text>
          </Stack>
          <Card gap="16">
            {mail.data.blocked ? (
              <Text as="p" typography="body-small" color="danger">
                {BLOCKED[mail.data.blocked]}
              </Text>
            ) : (
              <Text as="p" typography="body-small" lines>
                {mail.data.text ?? "본문이 없습니다."}
              </Text>
            )}
          </Card>
          {mail.data.from_address && (
            <Text as="p" typography="body-small" color="tertiary">
              <TextButton size="body-small" href={replyTo(mail.data.from_address, mail.data.subject)}>
                회사 메일로 답장
              </TextButton>{" "}
              회원의 이메일과 같다는 것만으로 본인이라고 보지 마세요.
            </Text>
          )}
          {mail.data.attachments.length > 0 && (
            <Card>
              <Text as="h2" typography="body" strong>
                첨부
              </Text>
              <Stack as="ul" gap="4">
                {mail.data.attachments.map((file, at) => (
                  <li key={at}>
                    <Text typography="body-small">
                      {file.name ?? "이름 없음"} · {kilobytes(file.size_bytes)}
                    </Text>
                  </li>
                ))}
              </Stack>
              <Text as="p" typography="caption" color="tertiary">
                첨부는 이름과 크기만 볼 수 있습니다.
              </Text>
            </Card>
          )}
        </>
      )}
    </One>
  );
}
