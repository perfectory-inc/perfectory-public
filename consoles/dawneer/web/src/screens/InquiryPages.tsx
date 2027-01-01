/** @jsxImportSource @perfectory/ui */
import { formatNumber, formatTime } from "@perfectory/korean";
import { Badge, Card, Stack, Text, TextButton } from "@perfectory/ui";

import type { StaffInquiry, StaffInquiryPage } from "@perfectory/platform/member";
import { ListAndOne, One } from "../parts/ListAndOne";
import { noRight, refusal } from "../lib/refusal";
import { staffInquiriesInfiniteOptions, staffInquiryOptions } from "@perfectory/platform/member/query";
import { usePages, useRead } from "@perfectory/ui/read";
import { paged, pagesOf, readNow } from "../lib/asks";
import { Screen } from "../parts/Screen";
import { Listed, Shown } from "../parts/Shown";

type Head = StaffInquiryPage["inquiries"][number];

const BLOCKED: Record<NonNullable<StaffInquiry["blocked"]>, string> = {
  virus: "바이러스 검사를 통과하지 못해 내용을 열지 않습니다.",
  too_large: "10MB보다 커서 내용을 열지 않습니다.",
};

const inquiryRefusal = (error: Error) =>
  refusal(error, {
    403: noRight("문의함을 볼"),
    404: "없는 메일이거나 보관 기간(3년)이 지났습니다.",
    503: "문의함이 아직 준비되지 않았습니다.",
  });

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
export function InquiriesPage({ inquiryId }: { inquiryId: string | null }) {
  return (
    <ListAndOne
      list={<InquiryList openedId={inquiryId} />}
      one={inquiryId && <Inquiry key={inquiryId} inquiryId={inquiryId} />}
    />
  );
}

/** The mails newest first, page by page. */
function InquiryList({ openedId }: { openedId: string | null }) {
  const read = usePages(paged(staffInquiriesInfiniteOptions(), ({ next_before }) => next_before));

  return (
    <Screen title="문의함" note="손님이 문의 주소로 보낸 메일입니다. 답장은 회사 메일로 합니다.">
      <Card gap="16">
        <Listed
          read={read}
          rows={pagesOf(read)?.flatMap(({ inquiries }) => inquiries)}
          lost={{ title: "문의를 불러오지 못했습니다", why: inquiryRefusal }}
          none="받은 문의가 없습니다"
          label="문의"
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
        <Text as="p" typography="caption" color="tertiary">
          받은 날부터 3년 뒤 지워집니다. 메일을 열 때마다 누가 보았는지 기록이 남습니다.
        </Text>
      </Card>
    </Screen>
  );
}

/** One customer's mail, as text alone. */
function Inquiry({ inquiryId }: { inquiryId: string }) {
  const read = useRead(staffInquiryOptions({ path: { inquiry_id: inquiryId } }));
  const opened = readNow(read);
  return (
    <One title={opened && subject(opened)} href="/inquiries">
      <Shown read={read} waiting="문의를 불러오는 중" lost={{ title: "문의를 불러오지 못했습니다", why: inquiryRefusal }}>
        {(mail) => (
          <>
            <Stack row wrap gap="8">
              <Marks of={mail} />
              <Text typography="body-small" color="tertiary">
                {sender(mail)} · {formatTime(mail.received_at)}
              </Text>
            </Stack>
            <Card gap="16">
              {mail.blocked ? (
                <Text as="p" typography="body-small" color="danger">
                  {BLOCKED[mail.blocked]}
                </Text>
              ) : (
                <Text as="p" typography="body-small" lines>
                  {mail.text ?? "본문이 없습니다."}
                </Text>
              )}
            </Card>
            {mail.from_address && (
              <Text as="p" typography="body-small" color="tertiary">
                <TextButton size="body-small" href={replyTo(mail.from_address, mail.subject)}>
                  회사 메일로 답장
                </TextButton>{" "}
                회원의 이메일과 같다는 것만으로 본인이라고 보지 마세요.
              </Text>
            )}
            {mail.attachments.length > 0 && (
              <Card>
                <Text as="h2" typography="body" strong>
                  첨부
                </Text>
                <Stack as="ul" gap="4">
                  {mail.attachments.map((file, at) => (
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
      </Shown>
    </One>
  );
}
