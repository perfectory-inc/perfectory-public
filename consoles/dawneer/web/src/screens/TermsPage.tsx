/** @jsxImportSource @perfectory/ui */
import { formatDay, formatNumber, formatTime, koreaToday } from "@perfectory/korean";
import {
  Badge,
  Button,
  Card,
  Checkbox,
  DatePicker,
  Form,
  Grid,
  MultilineTextField,
  Result,
  Select,
  Stack,
  Table,
  Text,
  TextButton,
  TextField,
} from "@perfectory/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import { ApiError, type ConsentTerms, type DawneerClient, type TermsDraft } from "../api/client";
import { ConfirmAction } from "../components/ConfirmAction";
import { useStaffNames } from "../lib/staffNames";
import { asSent, changedLines, TERMS_KIND_LABEL, TERMS_STATUS_LABEL, type TermsStatus, termsStatuses } from "../lib/terms";
import { Failed } from "../parts/Failed";

type Kind = ConsentTerms["kind"];
type Recipient = ConsentTerms["recipients"][number];

const KINDS = (Object.keys(TERMS_KIND_LABEL) as Kind[]).map((value) => ({ value, label: TERMS_KIND_LABEL[value] }));
const STATUS_COLOR: Record<TermsStatus, "blue" | "green" | "grey"> = { announced: "blue", current: "green", past: "grey" };

const EMPTY: ConsentTerms = {
  terms_id: "",
  kind: "terms_of_service",
  title: "",
  effective_from: "",
  major: true,
  body: "",
  recipients: [],
  refusal_right: "",
  refusal_consequence: "",
};
const NOBODY: Recipient = { recipient_id: "", name: "", purpose: "", items: [], retention: "" };

function refusal(error: Error): string {
  if (!(error instanceof ApiError)) return "서버에 닿지 못했습니다. 잠시 뒤 다시 하세요.";
  if (error.status === 403) return "약관을 다룰 권한이 없습니다.";
  if (error.status === 404) return "없는 초안입니다.";
  if (error.status === 409) return "그 사이에 초안이 바뀌었거나 이미 끝났습니다. 닫고 다시 확인하세요.";
  if (error.status === 422) return "빠지거나 잘못 적은 것이 있습니다. 「확인 필요」로 남긴 곳이 있는지도 보세요.";
  return "서버가 답하지 않았습니다. 잠시 뒤 다시 하세요.";
}

function CardTitle({ children }: { children: string }) {
  return (
    <Text as="h2" typography="body" strong>
      {children}
    </Text>
  );
}

/**
 * The member service's terms. Staff write a draft here and approve its latest revision (one staff member may do both),
 * and the approved version is published on its effective date; published versions never change (the database refuses).
 * The member service checks the staff role and that nothing is left to confirm.
 */
export function TermsPage({ client, me }: { client: DawneerClient; me: string }) {
  const queries = useQueryClient();
  // What the form writes: a new draft, or a revision of an open one.
  const [editing, setEditing] = useState<{ draftId: string | null; version: ConsentTerms } | null>(null);
  const [opened, setOpened] = useState<string | null>(null);
  const [outcome, setOutcome] = useState<string | null>(null);
  const versions = useQuery({ queryKey: ["terms-versions"], queryFn: () => client.termsVersions() });
  const drafts = useQuery({ queryKey: ["terms-drafts"], queryFn: () => client.termsDrafts() });
  const settled = (said: string) => {
    setOutcome(said);
    void queries.invalidateQueries({ queryKey: ["terms-drafts"] });
    void queries.invalidateQueries({ queryKey: ["terms-versions"] });
  };
  const statuses = termsStatuses(versions.data ?? [], koreaToday());
  const inEffect = (kind: Kind) =>
    versions.data?.find((version) => version.kind === kind && statuses.get(version.terms_id) === "current");
  const staffName = useStaffNames(client, drafts.data?.flatMap((draft) => [draft.written_by, draft.decided_by]) ?? []);
  const who = (staff: string) => (staff === me ? "나" : staff === "import" ? "처음 옮긴 글" : staffName(staff));
  const title = (key: string, version: ConsentTerms) => (
    <TextButton expanded={opened === key} onPress={() => setOpened(opened === key ? null : key)}>
      {version.title}
    </TextButton>
  );
  const text = (key: string, version: ConsentTerms) => opened === key && <TermsText of={version} />;

  const decide = async (draft: TermsDraft, decision: "approved" | "withdrawn") => {
    await client.decideTermsDraft(draft.draft_id, { revision: draft.revision, decision });
    settled(`「${draft.version.title}」 초안을 ${decision === "approved" ? "승인했습니다." : "철회했습니다."}`);
  };
  const decisions = (draft: TermsDraft) => {
    const { version } = draft;
    const current = inEffect(version.kind);
    const now: [string, string][] = [
      ["초안", `${version.title} (${draft.revision}번째 고침)`],
      ["지금 쓰는 판", current ? `${current.title} (${formatDay(current.effective_from)}부터)` : "없음"],
    ];
    const same = { size: "s", now, seen: `${draft.draft_id}/${draft.revision}`, refusal } as const;
    return (
      <Stack row gap="8">
        <Button
          size="s"
          color="neutral"
          variant="weak"
          onPress={() => {
            setOutcome(null);
            setEditing({ draftId: draft.draft_id, version });
          }}
        >
          고치기
        </Button>
        <ConfirmAction
          {...same}
          label="승인"
          title={`${TERMS_KIND_LABEL[version.kind]} 초안을 승인할까요?`}
          effects={[
            version.effective_from <= koreaToday()
              ? "바로 시행됩니다."
              : `${formatDay(version.effective_from)}에 시행됩니다. 그때까지는 지금 판을 씁니다.`,
            version.major
              ? `회원 ${draft.members === undefined ? "모두" : `${formatNumber(draft.members)}명`}에게 시행한 뒤 다음 로그인 때 다시 묻습니다.`
              : "이미 동의한 회원에게는 다시 묻지 않습니다.",
            ...(draft.deal_requests
              ? [`시행되면 진행 중인 의뢰 ${formatNumber(draft.deal_requests)}건이 멈춥니다. 회원이 다시 동의하면 이어집니다.`]
              : []),
            "승인한 판은 고치거나 거둘 수 없습니다. 바꾸려면 새 초안을 씁니다.",
            <Changes key="changes" before={current} after={version} />,
          ]}
          disabled={!versions.data}
          onConfirm={() => decide(draft, "approved")}
        />
        <ConfirmAction
          {...same}
          label="철회"
          title={`${TERMS_KIND_LABEL[version.kind]} 초안을 철회할까요?`}
          effects={["이 초안은 끝나고 되살릴 수 없습니다. 다시 하려면 새 초안을 씁니다.", "회원에게 보이는 판은 바뀌지 않습니다."]}
          danger
          onConfirm={() => decide(draft, "withdrawn")}
        />
      </Stack>
    );
  };

  return (
    <Stack as="section" gap="16">
      <Stack gap="4">
        <Text as="h1" typography="title">
          약관
        </Text>
        <Text as="p" typography="body-small" color="tertiary">
          초안을 쓰고 승인하면 시행일부터 회원에게 보입니다. 쓴 직원이 승인해도 됩니다.
        </Text>
      </Stack>
      {outcome && (
        <Text as="p" role="status" typography="body-small" color="positive">
          {outcome}
        </Text>
      )}
      {editing && (
        <DraftForm
          key={editing.draftId}
          first={editing.version}
          revising={editing.draftId !== null}
          onClose={() => setEditing(null)}
          onSave={async (version) => {
            await (editing.draftId ? client.reviseTermsDraft(editing.draftId, version) : client.newTermsDraft(version));
            setEditing(null);
            settled(`「${version.title}」 초안을 저장했습니다.`);
          }}
        />
      )}
      <Card gap="16">
        <Stack row between>
          <CardTitle>초안</CardTitle>
          {!editing && (
            <Button
              size="s"
              onPress={() => {
                setOutcome(null);
                setEditing({ draftId: null, version: EMPTY });
              }}
            >
              새 초안
            </Button>
          )}
        </Stack>
        {drafts.isError ? (
          <Failed title="초안을 불러오지 못했습니다" why={refusal(drafts.error)} query={drafts} />
        ) : drafts.data?.length === 0 ? (
          <Result title="초안이 없습니다" />
        ) : (
          <Table
            label="초안"
            rows={drafts.data}
            rowKey={(draft) => draft.draft_id}
            opened={(draft) => text(draft.draft_id, draft.version)}
            columns={[
              { title: "제목", rowHeader: true, wide: true, cell: (draft) => title(draft.draft_id, draft.version) },
              { title: "종류", nowrap: true, cell: (draft) => TERMS_KIND_LABEL[draft.version.kind] },
              { title: "시행일", nowrap: true, cell: (draft) => formatDay(draft.version.effective_from) },
              { title: "마지막으로 쓴 때", nowrap: true, cell: (draft) => `${formatTime(draft.written_at)} · ${who(draft.written_by)}` },
              {
                title: "상태",
                nowrap: true,
                cell: ({ decision, decided_by: by }) =>
                  decision ? (
                    <Badge color={decision === "approved" ? "green" : "grey"}>
                      {`${decision === "approved" ? "승인함" : "철회함"}${by ? ` · ${who(by)}` : ""}`}
                    </Badge>
                  ) : (
                    <Badge color="yellow">승인 기다림</Badge>
                  ),
              },
              { title: "할 일", untitled: true, drops: true, nowrap: true, cell: (draft) => draft.decision === null && decisions(draft) },
            ]}
          />
        )}
      </Card>
      <Card gap="16">
        <CardTitle>승인한 판</CardTitle>
        {versions.isError ? (
          <Failed title="승인한 판을 불러오지 못했습니다" why={refusal(versions.error)} query={versions} />
        ) : versions.data?.length === 0 ? (
          <Result title="아직 승인한 판이 없습니다" />
        ) : (
          <Table
            label="승인한 판"
            rows={versions.data}
            rowKey={(version) => version.terms_id}
            opened={(version) => text(version.terms_id, version)}
            columns={[
              { title: "제목", rowHeader: true, wide: true, cell: (version) => title(version.terms_id, version) },
              { title: "종류", nowrap: true, cell: (version) => TERMS_KIND_LABEL[version.kind] },
              { title: "시행일", nowrap: true, cell: (version) => formatDay(version.effective_from) },
              {
                title: "상태",
                nowrap: true,
                cell: (version) => {
                  const status = statuses.get(version.terms_id) ?? "past";
                  return <Badge color={STATUS_COLOR[status]}>{TERMS_STATUS_LABEL[status]}</Badge>;
                },
              },
              { title: "회원에게", nowrap: true, cell: (version) => (version.major ? "다시 물음" : "묻지 않음") },
              { title: "판 번호", nowrap: true, cell: (version) => version.terms_id },
            ]}
          />
        )}
      </Card>
    </Stack>
  );
}

/** A version as members read it. */
function TermsText({ of: version }: { of: ConsentTerms }) {
  return (
    <Stack gap="16">
      <Text as="p" typography="body-small" lines>
        {version.body}
      </Text>
      {version.recipients.length > 0 && (
        <Table
          label="제공받는 자"
          rows={version.recipients}
          rowKey={(one) => one.recipient_id}
          columns={[
            { title: "제공받는 자", rowHeader: true, cell: (one) => one.name },
            { title: "이용 목적", cell: (one) => one.purpose },
            { title: "제공 항목", cell: (one) => one.items.join(", ") },
            { title: "보유·이용 기간", cell: (one) => one.retention },
          ]}
        />
      )}
      {[version.refusal_right, version.refusal_consequence].filter(Boolean).map((line) => (
        <Text key={line} as="p" typography="body-small" lines>
          {line}
        </Text>
      ))}
    </Stack>
  );
}

/** The lines a draft adds and takes out against the version in effect. */
function Changes({ before, after }: { before: ConsentTerms | undefined; after: ConsentTerms }) {
  const { gone, added } = changedLines(before, after);
  if (!before) return `처음 내는 판입니다(${formatNumber(added.length)}줄).`;
  const lines = (sign: string, list: string[], color: "danger" | "positive") =>
    list.length > 0 && (
      <Text as="p" typography="caption" color={color} lines>
        {list.map((line) => `${sign} ${line}`).join("\n")}
      </Text>
    );
  return (
    <Stack gap="4">
      {`지금 쓰는 판에서 ${formatNumber(gone.length)}줄이 빠지고 ${formatNumber(added.length)}줄이 새로 들어갑니다.`}
      {lines("−", gone, "danger")}
      {lines("+", added, "positive")}
    </Stack>
  );
}

/** What the member service takes as a version's number (`consent_terms_draft`). */
const TERMS_ID = /^[a-z0-9][a-z0-9-]{0,62}$/;

/** A version's fields. */
function DraftForm({
  first,
  revising,
  onClose,
  onSave,
}: {
  first: ConsentTerms;
  revising: boolean;
  onClose: () => void;
  onSave: (version: ConsentTerms) => Promise<void>;
}) {
  const [version, setVersion] = useState(first);
  const save = useMutation({ mutationFn: () => onSave(asSent(version)) });
  const set = (change: Partial<ConsentTerms>) => setVersion((now) => ({ ...now, ...change }));
  const thirdParty = version.kind === "third_party";
  return (
    <Card gap="16">
      <CardTitle>{revising ? "초안 고치기" : "새 초안"}</CardTitle>
      <Form onSubmit={save.mutate}>
        <Stack row wrap gap="8" align="start">
          <Select
            label="종류"
            none="이용약관"
            size="m"
            disabled={revising}
            value={version.kind === "terms_of_service" ? undefined : version.kind}
            options={KINDS.filter(({ value }) => value !== "terms_of_service")}
            onChange={(kind) => set({ kind: kind ?? "terms_of_service", recipients: kind === "third_party" ? [NOBODY] : [] })}
          />
          <DatePicker label="시행일" size="m" value={version.effective_from || undefined} check={version.effective_from ? undefined : "시행일을 골라 주세요."} onChange={(day) => set({ effective_from: day ?? "" })} />
        </Stack>
        <Grid min="480">
          <TextField label="제목" required value={version.title} onChange={(title) => set({ title })} />
          <TextField
            label="판 번호"
            help="영어 소문자와 숫자, 줄표로 적습니다. 다른 판과 같을 수 없습니다."
            required
            maxLength={63}
            value={version.terms_id}
              check={TERMS_ID.test(version.terms_id) ? undefined : "영어 소문자와 숫자, 줄표로 적어 주세요."}
            onChange={(terms_id) => set({ terms_id })}
          />
        </Grid>
        {thirdParty ? (
          <Text as="p" typography="body-small" color="tertiary">
            제3자 제공 동의는 판이 바뀔 때마다 회원에게 다시 묻습니다.
          </Text>
        ) : (
          <Checkbox label="중요한 내용이 바뀌어 회원에게 다시 묻기" checked={version.major} onChange={(major) => set({ major })} />
        )}
        <MultilineTextField label="전문" required tall maxLength={200_000} value={version.body} onChange={(body) => set({ body })} />
        <Grid min="480">
          <MultilineTextField label="동의를 거부할 권리" value={version.refusal_right} onChange={(refusal_right) => set({ refusal_right })} />
          <MultilineTextField
            label="거부할 때의 불이익"
            value={version.refusal_consequence}
            onChange={(refusal_consequence) => set({ refusal_consequence })}
          />
        </Grid>
        {thirdParty && <Recipients list={version.recipients} onChange={(recipients) => set({ recipients })} />}
        {save.error && (
          <Text as="p" role="alert" typography="body-small" color="danger">
            {refusal(save.error)}
          </Text>
        )}
        <Stack row gap="8">
          <Button type="submit" loading={save.isPending}>
            저장
          </Button>
          <Button color="neutral" variant="weak" disabled={save.isPending} onPress={onClose}>
            닫기
          </Button>
        </Stack>
      </Form>
    </Card>
  );
}

/** Who receives members' data under a third-party version, each with what the law has the consent name. */
function Recipients({ list, onChange }: { list: Recipient[]; onChange: (list: Recipient[]) => void }) {
  return (
    <Stack gap="16">
      {list.map((one, at) => {
        const set = (change: Partial<Recipient>) => onChange(list.with(at, { ...one, ...change }));
        return (
          <Stack key={at} gap="8">
            <Stack row between>
              <Text as="h3" typography="body-small" strong>
                제공받는 자 {at + 1}
              </Text>
              {list.length > 1 && (
                <TextButton size="body-small" color="neutral" onPress={() => onChange(list.toSpliced(at, 1))}>
                  제공받는 자 {at + 1} 빼기
                </TextButton>
              )}
            </Stack>
            <Grid min="480">
              <TextField label="회사 이름" required value={one.name} onChange={(name) => set({ name })} />
              <TextField
                label="회사 번호"
                help="그 회사가 손님 연락처를 받아 갈 때 쓰는 번호입니다."
                required
                value={one.recipient_id}
                onChange={(recipient_id) => set({ recipient_id })}
              />
              <TextField label="이용 목적" required value={one.purpose} onChange={(purpose) => set({ purpose })} />
              <TextField label="보유·이용 기간" required value={one.retention} onChange={(retention) => set({ retention })} />
              <MultilineTextField
                label="제공 항목"
                help="한 줄에 하나씩 적습니다."
                required
                value={one.items.join("\n")}
                check={one.items.length > 0 && !one.items.every((item) => item.trim()) ? "빈 줄을 지워 주세요." : undefined}
                onChange={(items) => set({ items: items === "" ? [] : items.split("\n") })}
              />
            </Grid>
          </Stack>
        );
      })}
      <Stack row>
        <Button size="s" color="neutral" variant="weak" onPress={() => onChange([...list, NOBODY])}>
          제공받는 자 더하기
        </Button>
      </Stack>
    </Stack>
  );
}
