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
  Skeleton,
  Stack,
  Table,
  Text,
  TextButton,
  TextField,
} from "@perfectory/ui";
import { queryOptions, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import type { ConsentTerms, ConsentTermsRow, DawneerClient, TermsDraft, TermsDraftRow } from "../api/client";
import { ActDialog, ConfirmAction } from "../components/ConfirmAction";
import { useStaffNames } from "../lib/staffNames";
import { asSent, changedLines, TERMS_KIND_LABEL, TERMS_STATUS_LABEL, type TermsStatus, termsStatuses } from "../lib/terms";
import { Failed } from "../parts/Failed";
import { noRight, refusal } from "../lib/refusal";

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

const termsRefusal = (error: Error) =>
  refusal(error, {
    403: noRight("약관을 다룰"),
    404: "없는 초안입니다.",
    409: "그 사이에 초안이 바뀌었거나 이미 끝났습니다. 닫고 다시 확인하세요.",
    422: "빠지거나 잘못 적은 것이 있습니다. 「확인 필요」로 남긴 곳이 있는지도 보세요.",
  });

/** The wording of a published version, which never changes. */
const versionText = (client: DawneerClient, id: string) =>
  queryOptions({
    queryKey: ["terms-version", id],
    queryFn: () => client.termsVersion(id),
    staleTime: Number.POSITIVE_INFINITY,
  });

/** The wording of a draft, read again once the list names a newer revision. */
const draftText = (client: DawneerClient, { draft_id, revision }: Pick<TermsDraftRow, "draft_id" | "revision">) =>
  queryOptions({
    queryKey: ["terms-draft", draft_id, revision],
    queryFn: () => client.termsDraft(draft_id),
    staleTime: Number.POSITIVE_INFINITY,
  });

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
  // The draft whose approval is asked, with the wording it is asked over; kept while the dialog closes.
  const [approving, setApproving] = useState<{ row: TermsDraftRow; draft: TermsDraft; before: ConsentTerms | undefined }>();
  const [asking, setAsking] = useState(false);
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
  // Both need the wording, which the lists do not carry.
  const read = useMutation({
    mutationFn: async ({ row, to }: { row: TermsDraftRow; to: "revise" | "approve" }) => {
      const current = to === "approve" ? inEffect(row.version.kind) : undefined;
      const [draft, before] = await Promise.all([
        queries.fetchQuery(draftText(client, row)),
        current && queries.fetchQuery(versionText(client, current.terms_id)),
      ]);
      return { row, draft, before };
    },
    onMutate: () => setOutcome(null),
    onSuccess: (got, { to }) => {
      if (to === "revise") return setEditing({ draftId: got.draft.draft_id, version: got.draft.version });
      setApproving(got);
      setAsking(true);
    },
  });
  const title = (key: string, version: ConsentTermsRow) => (
    <TextButton expanded={opened === key} onPress={() => setOpened(opened === key ? null : key)}>
      {version.title}
    </TextButton>
  );

  const decide = async (draft: Pick<TermsDraft, "draft_id" | "revision"> & { version: ConsentTermsRow }, decision: "approved" | "withdrawn") => {
    await client.decideTermsDraft(draft.draft_id, { revision: draft.revision, decision });
    settled(`「${draft.version.title}」 초안을 ${decision === "approved" ? "승인했습니다." : "철회했습니다."}`);
  };
  /** What a decision on `draft` is asked over. */
  const over = ({ version, revision }: { version: ConsentTermsRow; revision: number }): [string, string][] => {
    const current = inEffect(version.kind);
    return [
      ["초안", `${version.title} (${revision}번째 고침)`],
      ["지금 쓰는 판", current ? `${current.title} (${formatDay(current.effective_from)}부터)` : "없음"],
    ];
  };
  const seen = ({ draft_id }: TermsDraftRow) =>
    `${draft_id}/${drafts.data?.find((draft) => draft.draft_id === draft_id)?.revision}`;
  const decisions = (draft: TermsDraftRow) => {
    const reads = (to: "revise" | "approve") => ({
      size: "s" as const,
      color: "neutral" as const,
      variant: "weak" as const,
      loading: read.isPending && read.variables.to === to && read.variables.row.draft_id === draft.draft_id,
      onPress: () => read.mutate({ row: draft, to }),
    });
    return (
      <Stack row gap="8">
        <Button {...reads("revise")}>고치기</Button>
        <Button {...reads("approve")} disabled={!versions.data}>
          승인
        </Button>
        <ConfirmAction
          size="s"
          label="철회"
          title={`${TERMS_KIND_LABEL[draft.version.kind]} 초안을 철회할까요?`}
          now={over(draft)}
          effects={["이 초안은 끝나고 되살릴 수 없습니다. 다시 하려면 새 초안을 씁니다.", "회원에게 보이는 판은 바뀌지 않습니다."]}
          danger
          seen={seen(draft)}
          refusal={termsRefusal}
          onConfirm={() => decide(draft, "withdrawn")}
        />
      </Stack>
    );
  };
  const approval = ({ row, draft, before }: NonNullable<typeof approving>) => {
    const { version } = draft;
    return (
      <ActDialog
        open={asking}
        onClose={() => setAsking(false)}
        title={`${TERMS_KIND_LABEL[version.kind]} 초안을 승인할까요?`}
        confirm="승인"
        now={over(draft)}
        effects={[
          version.effective_from <= koreaToday()
            ? "바로 시행됩니다."
            : `${formatDay(version.effective_from)}에 시행됩니다. 그때까지는 지금 판을 씁니다.`,
          version.major
            ? `회원 ${row.members === undefined ? "모두" : `${formatNumber(row.members)}명`}에게 시행한 뒤 다음 로그인 때 다시 묻습니다.`
            : "이미 동의한 회원에게는 다시 묻지 않습니다.",
          ...(row.deal_requests
            ? [`시행되면 진행 중인 의뢰 ${formatNumber(row.deal_requests)}건이 멈춥니다. 회원이 다시 동의하면 이어집니다.`]
            : []),
          "승인한 판은 고치거나 거둘 수 없습니다. 바꾸려면 새 초안을 씁니다.",
          <Changes key="changes" before={before} after={version} />,
        ]}
        seen={seen(row)}
        refusal={termsRefusal}
        // The revision whose wording is shown; the service refuses one that is no longer the latest.
        onConfirm={() => decide(draft, "approved")}
      />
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
      {read.error && (
        <Text as="p" role="alert" typography="body-small" color="danger">
          {termsRefusal(read.error)}
        </Text>
      )}
      {approving && approval(approving)}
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
          <Failed title="초안을 불러오지 못했습니다" why={termsRefusal(drafts.error)} query={drafts} />
        ) : drafts.data?.length === 0 ? (
          <Result title="초안이 없습니다" />
        ) : (
          <Table
            label="초안"
            rows={drafts.data}
            rowKey={(draft) => draft.draft_id}
            opened={(draft) => opened === draft.draft_id && <DraftText client={client} draft={draft} />}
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
          <Failed title="승인한 판을 불러오지 못했습니다" why={termsRefusal(versions.error)} query={versions} />
        ) : versions.data?.length === 0 ? (
          <Result title="아직 승인한 판이 없습니다" />
        ) : (
          <Table
            label="승인한 판"
            rows={versions.data}
            rowKey={(version) => version.terms_id}
            opened={(version) => opened === version.terms_id && <VersionText client={client} id={version.terms_id} />}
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

const DraftText = ({ client, draft }: { client: DawneerClient; draft: TermsDraftRow }) => {
  const read = useQuery(draftText(client, draft));
  return <TermsText of={read.data?.version} read={read} />;
};

const VersionText = ({ client, id }: { client: DawneerClient; id: string }) => {
  const read = useQuery(versionText(client, id));
  return <TermsText of={read.data} read={read} />;
};

/** A version as members read it. */
function TermsText({
  of: version,
  read,
}: {
  of: ConsentTerms | undefined;
  read: { error: Error | null; refetch: () => unknown; isFetching: boolean };
}) {
  if (read.error) return <Failed title="글을 불러오지 못했습니다" why={termsRefusal(read.error)} query={read} />;
  if (!version) return <Skeleton />;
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
            {termsRefusal(save.error)}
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
