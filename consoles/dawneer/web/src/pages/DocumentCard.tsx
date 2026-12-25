/** @jsxImportSource @perfectory/ui */
import { formatClock, formatTime } from "@perfectory/korean";
import { Badge, Button, Card, Grid, Stack, Table, Text, TextButton } from "@perfectory/ui";
import { useMutation, useQueryClient } from "@tanstack/react-query";

import type { DawneerClient, FieldRead, StaffDocument, StaffDocumentRow } from "../api/client";
import {
  documentRefusal,
  FIELD_LABEL,
  KIND_LABEL,
  MASKING_WAIT_LABEL,
  REASON_LABEL,
  resultPill,
  shortId,
  STATE,
  TONE_COLOR,
  WHY_LABEL,
  WITH_LABEL,
} from "../lib/documents";
import { useStaffNames } from "../lib/staffNames";
import { FieldNumber } from "../parts/Paper";
import { PaperPages } from "./PaperPages";

/** A member by name, their number small beside it: the end of it alone tells two of one name apart. */
export function MemberLink({ of }: { of: Pick<StaffDocumentRow, "member_id" | "member_name"> }) {
  return (
    <TextButton href={`#/members/${of.member_id}`} title={of.member_id}>
      {of.member_name ?? "이름 모름"}{" "}
      <Text typography="caption-small" color="tertiary">
        {shortId(of.member_id)}
      </Text>
    </TextButton>
  );
}

/** The claims and listings a document serves; an upload nothing uses yet says so. */
export function UsedIn({ row }: { row: Pick<StaffDocumentRow, "claim_ids" | "listing_ids"> }) {
  if (row.claim_ids.length + row.listing_ids.length === 0) return <Text color="tertiary">아직 없음 (올리기만 함)</Text>;
  return (
    <Stack as="ul">
      {row.claim_ids.map((id) => (
        <li key={id}>
          <TextButton href={`#/claims/${id}`} title={id}>
            인증 {shortId(id)}
          </TextButton>
        </li>
      ))}
      {row.listing_ids.map((id) => (
        <li key={id}>
          <TextButton href={`#/listings/${id}`} title={id}>
            매물 {shortId(id)}
          </TextButton>
        </li>
      ))}
    </Stack>
  );
}

/** What was read of one field and how sure the machine is. */
function ReadValue({ field, needed }: { field: FieldRead; needed: boolean }) {
  return (
    <Stack row wrap gap="4">
      {field.read ? (
        (field.text ?? <Text color="tertiary">읽음 (값은 남기지 않음)</Text>)
      ) : needed ? (
        <Text color="warning">못 읽음. 그림을 보세요.</Text>
      ) : (
        <Text color="tertiary">찾지 못함 (없을 수 있는 칸)</Text>
      )}
      {field.confidence !== null && <Text color="tertiary">{Math.round(field.confidence)}%</Text>}
      {field.unsure && <Badge color="yellow">흐림</Badge>}
    </Stack>
  );
}

/** Each thing one field was compared with. */
function Compared({ field }: { field: FieldRead }) {
  if (field.compared.length === 0) return <Text color="tertiary">비교할 것 없음</Text>;
  return (
    <Stack as="ul" gap="8">
      {field.compared.map((compared) => {
        const [tone, label] = resultPill(compared);
        return (
          <Stack as="li" key={`${compared.with}-${compared.id}`} row wrap gap="4">
            <Badge color={TONE_COLOR[tone]}>{label}</Badge>
            {WITH_LABEL[compared.with]}
            {compared.id && (
              <Text color="tertiary" title={compared.id}>
                {shortId(compared.id)}
              </Text>
            )}
            {compared.why && <Text color="tertiary">{WHY_LABEL[compared.why]}</Text>}
          </Stack>
        );
      })}
    </Stack>
  );
}

function CardTitle({ children }: { children: string }) {
  return (
    <Text as="h3" typography="body" strong>
      {children}
    </Text>
  );
}

/** What was read and what it was compared with, or why there is nothing. */
function Fields({ document }: { document: StaffDocument }) {
  const compares = document.fields.some((field) => field.compared.length > 0);
  // The document has more pages than the one shown, so each field says which it is on.
  const paged = document.pages.length > 1;
  return (
    <Card>
      <CardTitle>{compares ? "읽은 값과 비교 결과" : "읽은 값"}</CardTitle>
      {document.state === "waiting" || document.state === "reading" ? (
        <Text as="p" typography="body-small" color="tertiary">
          읽기를 기다리는 중입니다. 잠시 뒤 다시 보기를 누르세요.
        </Text>
      ) : document.reason ? (
        <Text as="p" typography="body-small" color="warning">
          읽지 못함: {REASON_LABEL[document.reason]}. 그림을 보고 확인하세요.
        </Text>
      ) : document.fields.length === 0 ? (
        <Text as="p" typography="body-small" color="tertiary">
          값을 읽지 않는 서류입니다. 번호만 가립니다.
        </Text>
      ) : (
        <Table
          label="읽은 값"
          rows={document.fields}
          rowKey={(_, at) => at}
          columns={[
            {
              title: "칸",
              rowHeader: true,
              nowrap: true,
              cell: (field, at) => (
                <Stack row gap="4">
                  {field.region && <FieldNumber field={field} number={at + 1} />}
                  {FIELD_LABEL[field.field]}
                  {paged && field.region && <Text color="tertiary">{field.region.page}쪽</Text>}
                </Stack>
              ),
            },
            {
              title: "읽은 값 · 읽은 정확도(추정) %",
              cell: (field) => <ReadValue field={field} needed={document.unread_fields.includes(field.field)} />,
            },
            ...(compares ? [{ title: "비교한 것", cell: (field: FieldRead) => <Compared field={field} /> }] : []),
          ]}
        />
      )}
    </Card>
  );
}

/** Each time the document was read, and having it read again. What was decided on it stays. */
function Readings({
  client,
  document,
  onAgain,
}: {
  client: DawneerClient;
  document: StaffDocument;
  onAgain: () => void;
}) {
  const again = useMutation({
    mutationFn: () => client.staffReadDocumentAgain(document.document_id),
    onSuccess: onAgain,
  });
  const staffName = useStaffNames(
    client,
    document.history.map((reading) => reading.made_by_staff_id),
  );
  const left = document.reads_left_today;
  const busy = document.state === "waiting" || document.state === "reading";
  return (
    <Card>
      <CardTitle>읽은 기록</CardTitle>
      {document.history.length > 0 && (
        <Table
          label="읽은 기록"
          rows={document.history}
          rowKey={(reading) => reading.reading_id}
          columns={[
            { title: "때", cell: (reading) => formatTime(reading.recorded_at) },
            {
              title: "결과",
              cell: (reading) => {
                if (reading.masked) return null;
                const [tone, label] = STATE[reading.state];
                return (
                  <Stack row wrap gap="4">
                    <Badge color={TONE_COLOR[tone]}>{label}</Badge>
                    {reading.reason && REASON_LABEL[reading.reason]}
                  </Stack>
                );
              },
            },
            {
              title: "한 일",
              cell: (reading) =>
                `${reading.masked ? "직원이 번호를 가림" : reading.made_by_staff_id ? "직원이 다시 읽음" : "올릴 때 읽음"}${
                  reading.made_by_staff_id ? ` (${staffName(reading.made_by_staff_id)})` : ""
                }`,
            },
          ]}
        />
      )}
      {document.kind !== "other" && (
        <Stack row wrap gap="8">
          <Button
            size="s"
            color="neutral"
            variant="weak"
            disabled={busy || left === 0}
            loading={again.isPending}
            onPress={() => again.mutate()}
          >
            다시 읽기
          </Button>
          <Text typography="caption" color="tertiary">
            {busy
              ? "읽기를 기다리는 중입니다."
              : left === 0
                ? "오늘은 더 다시 읽을 수 없습니다."
                : `오늘 ${left}번 더 할 수 있습니다. 이미 결정한 인증이나 매물은 바뀌지 않습니다.`}
          </Text>
        </Stack>
      )}
      {again.isError && (
        <Text as="p" typography="body-small" color="danger" role="alert">
          {documentRefusal(again.error)}
        </Text>
      )}
    </Card>
  );
}

/** One document as every screen shows it: its painted pages with a numbered box where each field was read, and beside
 * them what was read, what it was compared with and where it is used. `onAgain` looks at the
 * document again, which is another audit event: nothing here does it on its own but a press. */
export function DocumentCard({
  client,
  document,
  onAgain,
}: {
  client: DawneerClient;
  document: StaffDocument;
  onAgain: () => void;
}) {
  const queries = useQueryClient();
  // A list or a claim that shows this document is asked for again: it may be decided now, on what is seen now.
  const changed = () => {
    for (const key of ["staff-documents", "staff-claims", "staff-claim"]) void queries.invalidateQueries({ queryKey: [key] });
    onAgain();
  };
  const [tone, label] = STATE[document.state];
  return (
    <Stack as="article" gap="16">
      <Stack row wrap gap="8">
        <Text as="h2" typography="title-small">
          {KIND_LABEL[document.kind]}
        </Text>
        <Badge color={TONE_COLOR[tone]}>{label}</Badge>
        <Text typography="body-small" color="tertiary">
          {formatTime(document.recorded_at)}에 올림
        </Text>
      </Stack>
      <Grid min="480">
        <Card>
          {document.masking_waits_for && (
            <Text as="p" typography="body-small" color="warning" strong>
              직원이 가려야 함: {MASKING_WAIT_LABEL[document.masking_waits_for]}
            </Text>
          )}
          <PaperPages client={client} document={document} onPainted={changed} />
          <Text as="p" typography="caption" color="tertiary">
            그림은 {formatClock(document.url_expires_at)}까지 열립니다. <TextButton onPress={onAgain}>다시 보기</TextButton>
          </Text>
        </Card>
        <Stack gap="16" sticky>
          <Fields document={document} />
          <Card>
            <CardTitle>쓰인 곳</CardTitle>
            <Text typography="body-small">
              <UsedIn row={document} />
            </Text>
            <Text as="p" typography="body-small">
              올린 회원 <MemberLink of={document} />
            </Text>
            {document.kind === "title_deed" && (
              <Text as="p" typography="caption" color="tertiary">
                이 매물은 매물 검토 화면에서 등기부를 열어 확인한 뒤 공개하세요.
              </Text>
            )}
          </Card>
          <Readings client={client} document={document} onAgain={changed} />
        </Stack>
      </Grid>
    </Stack>
  );
}
