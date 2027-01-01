/** @jsxImportSource @perfectory/ui */
import { formatClock, formatNumber, formatTime } from "@perfectory/korean";
import { Badge, Button, Card, Grid, InfoList, Select, Stack, Table, Text, TextField } from "@perfectory/ui";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { type ReactNode, useState } from "react";

import {
  claimItem,
  decideItem,
  type LineageDecisionOutcome,
  type LineageDecisionRequest,
  type LineageReasonCode,
  type LineageReviewItem,
  type LineageStewardDecision,
  releaseItem,
  ruleOnDecision,
} from "@perfectory/platform/lineage-review";
import { getItemOptions } from "@perfectory/platform/lineage-review/query";
import { useRead } from "@perfectory/ui/read";
import { ConfirmAction } from "../components/ConfirmAction";
import { once, readAgain, readNow } from "../lib/asks";
import {
  codeTableDay,
  evidenceLabel,
  formatCode,
  gradeLabel,
  KIND_LABEL,
  LEGAL_DONG_OUTCOME_LABEL,
  legalDongRuleLabel,
  levelLabel,
  lineageRefusal,
  lineageUnread,
  lotsSeen,
  OUTCOME_LABEL,
  officialHistoryLabel,
  placeReferenceReasonLabel,
  placeSourceLabel,
  REASON_LABEL,
  relationLabel,
  STATUS_LABEL,
  subjectName,
  waitsFor,
} from "../lib/labels";
import { type NameOf, useRegionNames } from "../lib/regions";
import { useStaffNames } from "../lib/staffNames";
import { Screen } from "../parts/Screen";
import { Shown } from "../parts/Shown";

const REASONS = (Object.keys(REASON_LABEL) as LineageReasonCode[]).map((value) => ({ value, label: REASON_LABEL[value] }));
const outcomeLabels = (item: LineageReviewItem) => (item.kind === "legal_dong" ? LEGAL_DONG_OUTCOME_LABEL : OUTCOME_LABEL);

/** Whether staff may write the lineage: a split, one awaiting data and an unplaced row are settled by the data. */
const staffMayPair = (item: LineageReviewItem) => item.kind === "parcel" || (item.kind === "legal_dong" && item.status === "steward");

/** The decision as sent. A 법정동 pair stands on the run's recorded evidence, so it never carries a reason. */
export function decisionRequest(item: LineageReviewItem, outcome: LineageDecisionOutcome, chosen: string, reason: LineageReasonCode | undefined, note: string): LineageDecisionRequest {
  const writesLineage = outcome === "link" || outcome === "not_a_link";
  const reasonCode = writesLineage && item.kind !== "legal_dong" ? reason : undefined;
  return {
    outcome,
    note,
    evidence_etag: item.evidence_etag,
    ...(outcome === "link" ? { candidate_code: chosen } : {}),
    ...(reasonCode ? { reason_code: reasonCode } : {}),
  };
}

/** What a decision does, in the words of the item's kind. */
function effectsOf(item: LineageReviewItem, outcome: LineageDecisionOutcome): string[] {
  const again = "다시 결정하면 나중 것을 따릅니다. 앞의 결정도 기록에 남습니다.";
  if (outcome === "unsure") return ["모르겠다고 적습니다. 이어진 번호는 바뀌지 않습니다.", again];
  if (outcome === "escalate") return ["조정자가 정하도록 넘깁니다. 이어진 번호는 바뀌지 않습니다.", again];
  if (item.kind === "legal_dong")
    return [
      outcome === "link"
        ? "위의 새 코드를 이 옛 코드의 짝으로 정합니다. 그 동의 필지 번호가 함께 이어집니다."
        : "후보 가운데 새 코드가 없다고 적습니다.",
      again,
    ];
  return [
    outcome === "link"
      ? "위의 옛 번호를 이 땅의 것으로 적습니다. 옛 번호의 자료가 이 땅의 이력으로 이어집니다."
      : "이 땅에는 옛 번호가 없다고 적습니다.",
    again,
  ];
}

type Decide = (outcome: LineageDecisionOutcome, chosen: string, label?: string) => ReactNode;

/** One item: what the data found, who holds it, the decisions staff may make and those already made. */
export function ReviewItemPage({ itemId, me }: { itemId: string; me: string }) {
  const read = useRead(getItemOptions({ path: { id: itemId } }));
  const found = readNow(read);
  const codes = found?.kind === "parcel" ? [found.subject_code, ...found.candidates.map((one) => one.predecessor_pnu)] : [];
  const nameOf = useRegionNames(codes, () => undefined);
  return (
    <Screen
      back={{ href: "/lineage", label: "필지 계보 검토" }}
      title={found && [formatCode(found.kind, found.subject_code), subjectName(found, found.legal_dong?.name, nameOf)].filter(Boolean).join(" ")}
      state={found && <Badge color="yellow">{STATUS_LABEL[found.status]}</Badge>}
      note={found && KIND_LABEL[found.kind]}
    >
      <Shown read={read} waiting="항목을 불러오는 중" lost={{ title: "항목을 불러오지 못했습니다", why: lineageUnread }}>
        {(item) => <Opened item={item} nameOf={nameOf} me={me} />}
      </Shown>
    </Screen>
  );
}

function Opened({ item, nameOf, me }: { item: LineageReviewItem; nameOf: NameOf; me: string }) {
  const queries = useQueryClient();
  const path = { id: item.item_id };
  const [outcome, setOutcome] = useState<string | null>(null);
  const refresh = () => void readAgain(queries, "getItem", "listItems");
  const hold = useMutation({
    mutationFn: async (take: boolean) => void (await (take ? claimItem({ path }) : releaseItem({ path }))),
    onSettled: refresh,
  });
  const heldByOther = Boolean(item.claim && item.claim.claimed_by !== me);
  const record = async (act: () => Promise<{ requires_approval: boolean }>) => {
    try {
      const { requires_approval } = await act();
      setOutcome(requires_approval ? "적었습니다. 다른 직원이 승인하면 반영됩니다." : "적었습니다.");
    } finally {
      refresh();
    }
  };
  const decide: Decide = (code, chosen, label) => (
    <DecideAction
      key={`${code}/${chosen}`}
      item={item}
      nameOf={nameOf}
      outcome={code}
      chosen={chosen}
      label={label ?? outcomeLabels(item)[code]}
      disabled={heldByOther}
      onDecide={(body) => record(() => once(["decide", path, body], (key) => decideItem({ path, body, headers: { "Idempotency-Key": key } })))}
    />
  );

  return (
    <>
      {outcome && (
        <Text as="p" role="status" typography="body-small" color="positive">
          {outcome}
        </Text>
      )}
      <Grid min="480">
        {item.place_reference ? (
          <PlaceReferencePanel item={item} />
        ) : item.legal_dong ? (
          <LegalDongPanel item={item} decide={decide} />
        ) : (
          <ParcelCandidates item={item} nameOf={nameOf} decide={decide} />
        )}
        <Stack gap="16">
          <Card>
            <CardTitle>맡기</CardTitle>
            <Text as="p" typography="body-small">
              {item.claim
                ? `${heldByOther ? "다른 직원이" : "내가"} ${formatClock(item.claim.expires_at)}까지 맡고 있습니다.`
                : "맡은 직원이 없습니다. 맡으면 30분 동안 다른 직원이 결정하지 못합니다."}
            </Text>
            {!heldByOther && (
              <Stack row gap="8">
                <Button size="s" color="neutral" variant="weak" loading={hold.isPending} onPress={() => hold.mutate(true)}>
                  {item.claim ? "30분 더 맡기" : "맡기"}
                </Button>
                {item.claim && (
                  <Button size="s" color="neutral" variant="weak" disabled={hold.isPending} onPress={() => hold.mutate(false)}>
                    그만 맡기
                  </Button>
                )}
              </Stack>
            )}
            {hold.error && (
              <Text as="p" role="alert" typography="body-small" color="danger">
                {lineageRefusal(hold.error)}
              </Text>
            )}
          </Card>
          <Card>
            <CardTitle>{staffMayPair(item) ? "고를 후보가 없을 때" : "결정"}</CardTitle>
            {!staffMayPair(item) && (
              <Text as="p" typography="body-small">
                {item.kind === "place_reference"
                  ? "이 자료의 자리는 규칙이나 자료의 값을 고쳐야 정해집니다."
                  : "이 항목은 자료가 정합니다."}{" "}
                직원은 모르겠다고 적거나 조정자에게 넘길 수 있습니다.
              </Text>
            )}
            <Stack row wrap gap="8">
              {staffMayPair(item) && decide("not_a_link", "")}
              {decide("unsure", "")}
              {decide("escalate", "")}
            </Stack>
          </Card>
          <Card>
            <CardTitle>지난 결정</CardTitle>
            <DecisionTrail
              item={item}
              me={me}
              onRule={(decision, verdict) =>
                record(async () => {
                  await ruleOnDecision({ path: { id: decision.decision_id }, body: { verdict } });
                  return { requires_approval: false };
                })
              }
            />
          </Card>
        </Stack>
      </Grid>
    </>
  );
}

function CardTitle({ children }: { children: string }) {
  return (
    <Text as="h2" typography="body" strong>
      {children}
    </Text>
  );
}

/** One decision's button; its dialog says what is written and, asking the platform, whether another must approve. */
function DecideAction({
  item,
  nameOf,
  outcome,
  chosen,
  label,
  disabled,
  onDecide,
}: {
  item: LineageReviewItem;
  nameOf: NameOf;
  outcome: LineageDecisionOutcome;
  chosen: string;
  label: string;
  disabled: boolean;
  onDecide: (body: LineageDecisionRequest) => Promise<void>;
}) {
  const [reason, setReason] = useState<LineageReasonCode | undefined>();
  const asksReason = item.kind === "parcel" && (outcome === "link" || outcome === "not_a_link");
  return (
    <ConfirmAction
      label={label}
      title={`「${label}」, 이대로 적을까요?`}
      now={[
        ["대상", [formatCode(item.kind, item.subject_code), subjectName(item, item.legal_dong?.name, nameOf)].filter(Boolean).join(" ")],
        outcome === "link" && [
          item.kind === "legal_dong" ? "새 코드" : "옛 번호",
          [formatCode(item.kind, chosen), item.kind === "parcel" && nameOf(chosen)].filter(Boolean).join(" "),
        ],
      ]}
      effects={[
        ...effectsOf(item, outcome),
        <Approval key="approval" item={item} body={decisionRequest(item, outcome, chosen, undefined, "")} />,
      ]}
      memo={reason === "other" ? "그렇게 정한 근거" : "메모"}
      memoHelp="직원만 봅니다."
      memoOptional={reason !== "other"}
      size="s"
      disabled={disabled}
      seen={`${item.evidence_etag}/${item.decisions[0]?.decision_id}`}
      refusal={lineageRefusal}
      onConfirm={(note) => onDecide(decisionRequest(item, outcome, chosen, reason, note))}
    >
      {asksReason && (
        <Stack row>
          <Select label="보고 정한 것" none="고르지 않음" value={reason} options={REASONS} onChange={setReason} />
        </Stack>
      )}
    </ConfirmAction>
  );
}

/** The platform's own rules on the decision, asked when its dialog opens; nothing is stored. */
function Approval({ item, body }: { item: LineageReviewItem; body: LineageDecisionRequest }) {
  const asked = { path: { id: item.item_id }, body, query: { dry_run: true } };
  const check = useRead({
    queryKey: ["item-check", asked],
    queryFn: async ({ signal }) => (await decideItem({ ...asked, signal })).data,
    gcTime: 0,
    retry: false,
  });
  return check.match({
    waiting: () => "승인이 필요한지 확인하는 중입니다.",
    lost: ({ error }) => lineageRefusal(error as Error),
    read: ({ requires_approval }) => (requires_approval ? "다른 직원이 승인해야 반영됩니다." : "다른 직원의 승인 없이 반영됩니다."),
  });
}

function ParcelCandidates({ item, nameOf, decide }: { item: LineageReviewItem; nameOf: NameOf; decide: Decide }) {
  return (
    <Card>
      <CardTitle>옛 번호 후보</CardTitle>
      {item.candidates.length === 0 ? (
        <Text as="p" typography="body-small" color="tertiary">
          자료에서 찾은 후보가 없습니다.
        </Text>
      ) : (
        <Table
          label="옛 번호 후보"
          rows={item.candidates}
          rowKey={(one) => one.predecessor_pnu}
          columns={[
            {
              title: "옛 번호",
              rowHeader: true,
              cell: (one) => (
                <Stack gap="4" align="start">
                  {formatCode("parcel", one.predecessor_pnu)}
                  <Text typography="body-small" color="secondary">
                    {nameOf(one.predecessor_pnu)}
                  </Text>
                  {one.in_effect && <Badge color="green">지금 이어져 있음</Badge>}
                </Stack>
              ),
            },
            { title: "바뀐 이유", nowrap: true, cell: (one) => relationLabel(one.relation) },
            { title: "근거", cell: (one) => `${evidenceLabel(one.evidence_kind)} (${gradeLabel(one.grade)})` },
            {
              title: "결정",
              untitled: true,
              drops: true,
              nowrap: true,
              cell: (one) => decide("link", one.predecessor_pnu),
            },
          ]}
        />
      )}
    </Card>
  );
}

/** What the place-reference queue recorded: which source, why, which 법정동, how many rows, a few keys. */
export function PlaceReferencePanel({ item }: { item: LineageReviewItem }) {
  const evidence = item.place_reference;
  if (!evidence) return null;
  return (
    <Card>
      <CardTitle>자리를 못 찾은 자료</CardTitle>
      <InfoList
        rows={[
          ["자료", placeSourceLabel(evidence.source)],
          ["못 찾은 이유", placeReferenceReasonLabel(evidence.reason)],
          ["법정동 코드", evidence.legal_dong_code],
          ["건수", `${formatNumber(evidence.rows)}건`],
          ["보기 몇 건의 번호", evidence.sample_row_keys.join(", ")],
        ]}
      />
    </Card>
  );
}

/** What the pairing run recorded for an abolished 법정동 code, and the new codes it offers. */
export function LegalDongPanel({ item, decide }: { item: LineageReviewItem; decide: Decide }) {
  const [written, setWritten] = useState("");
  const evidence = item.legal_dong;
  if (!evidence) return null;
  const split = Object.entries(evidence.split_into);
  const mayPair = staffMayPair(item);
  return (
    <Card gap="16">
      <CardTitle>폐지된 법정동 코드</CardTitle>
      <InfoList
        rows={[
          ["옛 코드", `${item.subject_code} ${evidence.name}`],
          ["단위", levelLabel(evidence.level)],
          ["폐지일", codeTableDay(evidence.abolished_date)],
          ["이름으로 맞춘 결과", legalDongRuleLabel(evidence.rule)],
          ["지번으로 맞춘 결과", lotsSeen(evidence.jibun)],
          ["필지 번호 변동 공식 기록", officialHistoryLabel(evidence.official_history)],
          evidence.official_partial_moves > 0 && ["그 기록이 옮긴 필지", `${formatNumber(evidence.official_partial_moves)}필지`],
          evidence.waiting_for && ["기다리는 자료", waitsFor(evidence.waiting_for)],
          split.length > 0 && [
            "지번이 간 곳",
            <Stack key="split" as="ul" gap="4">
              {split.map(([code, count]) => (
                <li key={code}>
                  {code} · {formatNumber(count)}필지
                </li>
              ))}
            </Stack>,
          ],
        ]}
      />
      <CardTitle>새 코드 후보</CardTitle>
      {evidence.candidates.length > 0 ? (
        <Table
          label="새 코드 후보"
          rows={evidence.candidates}
          rowKey={(one) => one.code}
          columns={[
            { title: "새 코드", rowHeader: true, nowrap: true, cell: (one) => one.code },
            { title: "이름", cell: (one) => one.name },
            { title: "생성일", nowrap: true, cell: (one) => codeTableDay(one.created_date) },
            ...(mayPair
              ? [{ title: "결정", untitled: true, drops: true, nowrap: true, cell: (one: { code: string }) => decide("link", one.code) }]
              : []),
          ]}
        />
      ) : mayPair ? (
        <Stack gap="8" align="start">
          <TextField
            label="새 코드"
            help="찾은 후보가 없습니다. 아는 새 코드 10자리를 적으면 다음 짝 맞추기가 코드표와 다시 견줍니다."
            inputMode="numeric"
            maxLength={10}
            value={written}
            onChange={(value) => setWritten(value.replace(/\D/g, ""))}
          />
          {written.length === 10 && written !== item.subject_code && decide("link", written)}
        </Stack>
      ) : (
        <Text as="p" typography="body-small" color="tertiary">
          없습니다.
        </Text>
      )}
    </Card>
  );
}

/** Every decision on the item, newest first: what, which code, why, who and when; one that waits is ruled on here. */
export function DecisionTrail({
  item,
  me,
  onRule,
}: {
  item: LineageReviewItem;
  me: string;
  onRule: (decision: LineageStewardDecision, verdict: "approved" | "rejected") => Promise<void>;
}) {
  const staffName = useStaffNames(item.decisions.map((one) => one.decided_by));
  if (item.decisions.length === 0)
    return (
      <Text as="p" typography="body-small" color="tertiary">
        아직 결정이 없습니다.
      </Text>
    );
  const said = (one: LineageStewardDecision) =>
    [outcomeLabels(item)[one.outcome], one.candidate_code && formatCode(item.kind, one.candidate_code)].filter(Boolean).join(": ");
  const who = (staff: string) => (staff === me ? "나" : staffName(staff));
  return (
    <Stack as="ul" gap="16">
      {item.decisions.map((one) => {
        const waits = one.requires_approval && !one.approval;
        const now: [string, ReactNode][] = [
          ["결정", said(one)],
          ["결정한 직원", who(one.decided_by)],
        ];
        return (
          <li key={one.decision_id}>
            <Stack gap="4">
              <Stack row wrap gap="8">
                <Text typography="body-small" strong>
                  {said(one)}
                </Text>
                {one.requires_approval && (
                  <Badge color={waits ? "yellow" : one.approval === "approved" ? "green" : "red"}>
                    {waits ? "승인 기다림" : one.approval === "approved" ? "승인됨" : "거절됨"}
                  </Badge>
                )}
              </Stack>
              <Text typography="caption" color="tertiary">
                {[who(one.decided_by), formatTime(one.decided_at), one.reason_code && REASON_LABEL[one.reason_code]].filter(Boolean).join(" · ")}
              </Text>
              {one.note && (
                <Text as="p" typography="body-small" lines>
                  {one.note}
                </Text>
              )}
              {waits &&
                (one.decided_by === me ? (
                  <Text typography="caption" color="tertiary">
                    다른 직원이 승인해야 합니다.
                  </Text>
                ) : (
                  <Stack row gap="8">
                    <ConfirmAction
                      label="승인"
                      title="이 결정을 승인할까요?"
                      now={now}
                      effects={["이 결정대로 번호를 잇거나 끊습니다."]}
                      size="s"
                      refusal={lineageRefusal}
                      onConfirm={() => onRule(one, "approved")}
                    />
                    <ConfirmAction
                      label="거절"
                      title="이 결정을 거절할까요?"
                      now={now}
                      effects={["이 결정은 반영되지 않습니다. 이어진 번호는 그대로입니다."]}
                      size="s"
                      danger
                      refusal={lineageRefusal}
                      onConfirm={() => onRule(one, "rejected")}
                    />
                  </Stack>
                ))}
            </Stack>
          </li>
        );
      })}
    </Stack>
  );
}
