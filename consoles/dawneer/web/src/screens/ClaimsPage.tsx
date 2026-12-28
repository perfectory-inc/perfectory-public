/** @jsxImportSource @perfectory/ui */
import { formatTime } from "@perfectory/korean";
import {
  Badge,
  Button,
  Card,
  Grid,
  InfoList,
  Result,
  SegmentedControl,
  Select,
  Skeleton,
  Stack,
  Table,
  Text,
  TextButton,
} from "@perfectory/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import { ApiError, type DawneerClient, type StaffClaim, type StaffClaimRow, type StaffDecision } from "../api/client";
import { ConfirmAction } from "../components/ConfirmAction";
import {
  CLAIM_STATE,
  END_REASON_LABEL,
  type EndReason,
  ending,
  KIND_LABEL,
  NEXT_STEP_LABEL,
  REFUSAL_LABEL,
  REPRESENTS,
  registrationNumber,
  staffRefusal,
  WAITS_FOR,
  WORKPLACE_STANDING,
} from "../lib/claims";
import { FIELD_LABEL, KIND_LABEL as PAPER_LABEL, STATE, TONE_COLOR } from "../lib/documents";
import { useStaffNames } from "../lib/staffNames";
import { Failed } from "../parts/Failed";
import { PageButtons } from "../parts/PageButtons";
import { MemberLink } from "./DocumentCard";
import { DocumentView } from "./DocumentPages";
import { MemberTabs } from "./MemberTabs";

type State = StaffClaimRow["state"];

function CardTitle({ children }: { children: string }) {
  return (
    <Text as="h2" typography="body" strong>
      {children}
    </Text>
  );
}

/** Members' claims to an office or a business, the ones waiting for staff first, or the one opened. */
export function ClaimsPage({ client, claimId }: { client: DawneerClient; claimId: string | null }) {
  // Kept while a claim is open, so its way back leads to the same page of the list.
  const [state, setState] = useState<State>("waiting");
  const [token, setToken] = useState<string | undefined>();
  if (claimId) return <ClaimView key={claimId} client={client} claimId={claimId} />;
  return (
    <Stack as="section" gap="16">
      <MemberTabs current="claims" />
      <Card gap="16">
        <Stack row>
          <SegmentedControl
            label="볼 인증"
            value={state}
            items={(Object.keys(CLAIM_STATE) as State[]).map((value) => ({ value, label: CLAIM_STATE[value][1] }))}
            onChange={(value) => {
              setState(value);
              setToken(undefined);
            }}
          />
        </Stack>
        <ClaimList client={client} state={state} token={token} onPage={setToken} />
        <Text as="p" typography="caption" color="tertiary">
          인증을 열 때마다 누가 보았는지 기록이 남습니다.
        </Text>
      </Card>
    </Stack>
  );
}

function ClaimList({
  client,
  state,
  token,
  onPage,
}: {
  client: DawneerClient;
  state: State;
  token: string | undefined;
  onPage: (token: string | undefined) => void;
}) {
  const page = useQuery({
    queryKey: ["staff-claims", state, token],
    queryFn: () => client.staffClaims(state, token),
  });
  const next = page.data?.next_page_token;
  if (page.isError) return <Failed title="인증을 불러오지 못했습니다" why={staffRefusal(page.error)} query={page} />;
  if (page.data?.items.length === 0)
    return <Result title={state === "waiting" ? "직원 확인을 기다리는 인증이 없습니다" : "그런 인증이 없습니다"} />;
  return (
    <>
      <Table
        label="인증"
        rows={page.data?.items}
        rowKey={(row) => row.claim_id}
        columns={[
          {
            title: "이름",
            rowHeader: true,
            wide: true,
            cell: (row) => (
              <Stack row wrap gap="4">
                <TextButton href={`/claims/${row.claim_id}`}>{row.name ?? "이름 모름"}</TextButton>
                {row.test_member && <Badge>시험 회원</Badge>}
              </Stack>
            ),
          },
          ...(state === "waiting" || state === "refused"
            ? [
                {
                  title: state === "waiting" ? "기다리는 이유" : "거절한 이유",
                  nowrap: true,
                  cell: (row: StaffClaimRow) =>
                    row.waits_for ? WAITS_FOR[row.waits_for][0] : row.refusal_reason && REFUSAL_LABEL[row.refusal_reason],
                },
              ]
            : []),
          {
            title: "서류의 번호",
            nowrap: true,
            cell: (row) => (row.masking_waits ? <Badge color="yellow">먼저 가려야 함</Badge> : null),
          },
          { title: "낸 때", nowrap: true, cell: (row) => formatTime(row.claimed_at) },
        ]}
      />
      <PageButtons
        first={token !== undefined && (() => onPage(undefined))}
        next={Boolean(next) && (() => onPage(next ?? undefined))}
      />
    </>
  );
}

/** One claim, with everything its decision is made on. */
function ClaimView({ client, claimId }: { client: DawneerClient; claimId: string }) {
  const claim = useQuery({
    queryKey: ["staff-claim", claimId],
    queryFn: () => client.staffClaim(claimId),
    // Every read is one audit event, so only opening it, or an act on it, reads it.
    refetchOnReconnect: false,
    gcTime: 0,
  });
  const back = (
    <Text typography="body-small">
      <TextButton href="/claims" back color="neutral">
        인증 확인
      </TextButton>
    </Text>
  );
  if (claim.isError)
    return (
      <Stack as="section" gap="16">
        {back}
        <Failed title="인증을 불러오지 못했습니다" why={staffRefusal(claim.error)} query={claim} />
      </Stack>
    );
  if (claim.isPending)
    return (
      <Stack as="section" gap="16">
        {back}
        <div role="progressbar" aria-busy="true" aria-label="인증을 불러오는 중">
          <Skeleton size="block" />
        </div>
      </Stack>
    );
  const seen = claim.data;
  const [tone, label] = CLAIM_STATE[seen.state];
  return (
    <Stack as="section" gap="16">
      {back}
      <Stack row wrap gap="8">
        <Text as="h1" typography="title">
          {seen.name ?? "이름 모름"}
        </Text>
        <Badge color={TONE_COLOR[tone]}>{label}</Badge>
        {seen.test_member && <Badge>시험 회원</Badge>}
        <Text typography="body-small" color="tertiary">
          {formatTime(seen.claimed_at)}에 냄
        </Text>
      </Stack>
      <Grid min="480">
        <Stack gap="16">
          <Card>
            <CardTitle>인증</CardTitle>
            <InfoList
              rows={[
                seen.waits_for && ["기다리는 이유", WAITS_FOR[seen.waits_for][1]],
                seen.refusal_reason && ["거절한 이유", REFUSAL_LABEL[seen.refusal_reason]],
                ["인증할 곳", KIND_LABEL[seen.kind]],
                ["등록번호", seen.registration_number && registrationNumber(seen.kind, seen.registration_number)],
                ["낸 회원", <MemberLink key="member" of={seen} />],
                seen.roster_office && [
                  "명부의 사무소",
                  `${seen.roster_office.registration_number}: 같은 건물이고 대표 이름이 같습니다. ${
                    seen.roster_office.units_compared
                      ? "호수도 어긋나지 않습니다."
                      : "호수는 한쪽에 없어 비교하지 못했습니다."
                  }`,
                ],
              ]}
            />
          </Card>
          {seen.joins && <Company of={seen.joins} />}
          {seen.representatives.length > 0 && <Representatives claim={seen} />}
          {seen.confirmed && <Confirmed of={seen.confirmed} />}
        </Stack>
        <Stack gap="16">
          {seen.state === "waiting" && <Decide client={client} claim={seen} />}
          <Decisions client={client} claim={seen} />
        </Stack>
      </Grid>
      <Papers client={client} claimId={claimId} />
    </Stack>
  );
}

/** The business the claim is of when it is here already, by its workplaces. */
function Company({ of }: { of: NonNullable<StaffClaim["joins"]> }) {
  return (
    <Card>
      <CardTitle>이미 있는 회사에 들어갑니다</CardTitle>
      <InfoList
        rows={[
          ["회사", of.name ?? "이름 모름"],
          of.corporate_registration_number && ["법인등록번호", of.corporate_registration_number],
        ]}
      />
      <Table
        label="이 회사의 사업장"
        rows={of.workplaces}
        rowKey={(one) => one.registration_number}
        columns={[
          {
            title: "사업자등록번호",
            rowHeader: true,
            nowrap: true,
            cell: (one) => registrationNumber("business", one.registration_number),
          },
          { title: "상호", cell: (one) => one.trade_name ?? "이름 모름" },
          {
            title: "상태",
            nowrap: true,
            cell: (one) => {
              const [tone, label] = WORKPLACE_STANDING[one.standing];
              return <Badge color={TONE_COLOR[tone]}>{label}</Badge>;
            },
          },
        ]}
      />
    </Card>
  );
}

/** Who represents the business now, and what the tax office said of each. */
function Representatives({ claim }: { claim: StaffClaim }) {
  return (
    <Card>
      <CardTitle>앞에 있는 대표</CardTitle>
      <Table
        label="앞에 있는 대표"
        rows={claim.representatives}
        rowKey={(one) => one.member_id}
        columns={[
          { title: "회원", rowHeader: true, nowrap: true, cell: (one) => <MemberLink of={one} /> },
          {
            title: "국세청에 다시 물은 답",
            cell: (one) => {
              const [tone, label] = REPRESENTS[one.still_represents];
              return (
                <Stack gap="4" align="start">
                  <Badge color={TONE_COLOR[tone]}>{label}</Badge>
                  {one.still_represents === "cannot_ask" && (
                    <Text color="tertiary">확인된 이름이 없습니다. 옛 공짱에서 온 회원입니다.</Text>
                  )}
                </Stack>
              );
            },
          },
          { title: "물은 때", nowrap: true, cell: (one) => (one.asked_at ? formatTime(one.asked_at) : "아직 안 물음") },
        ]}
      />
    </Card>
  );
}

/** The claimed values, confirmed by the tax office except where it says so; each paper is compared with these. */
function Confirmed({ of }: { of: NonNullable<StaffClaim["confirmed"]> }) {
  return (
    <Card>
      <CardTitle>낸 값</CardTitle>
      <InfoList
        rows={[
          ["상호", of.trade_name],
          ["개업일", of.opened_on],
          ["업태", of.sector ?? "확인한 값 없음"],
          ["종목", of.item ?? "확인한 값 없음"],
          ["법인등록번호", of.corporate_registration_number ?? "확인한 값 없음"],
        ]}
      />
      {of.unconfirmed.length > 0 && (
        <Text as="p" typography="body-small" color="warning">
          국세청이 확인하지 않은 칸: {of.unconfirmed.map((field) => FIELD_LABEL[field]).join(", ")}. 등록증 사진에서
          확인하세요.
        </Text>
      )}
    </Card>
  );
}

/** The papers of a claim, each opened in this place as the 서류 screen shows it. */
function Papers({ client, claimId }: { client: DawneerClient; claimId: string }) {
  const [opened, setOpened] = useState<string | null>(null);
  const papers = useQuery({
    queryKey: ["staff-documents", "claim", claimId],
    queryFn: () => client.staffDocuments({ claim_id: claimId }),
    refetchOnReconnect: false,
    gcTime: 0,
  });
  return (
    <>
      <Card>
        <CardTitle>낸 서류</CardTitle>
        {papers.isError ? (
          <Failed title="서류를 불러오지 못했습니다" why={staffRefusal(papers.error)} query={papers} />
        ) : papers.data?.items.length === 0 ? (
          <Text as="p" typography="body-small" color="tertiary">
            서류 없이 직접 적어 낸 인증이거나, 서류를 이미 지웠습니다.
          </Text>
        ) : (
          <Table
            label="낸 서류"
            fit
            rows={papers.data?.items}
            rowKey={(row) => row.document_id}
            columns={[
              {
                title: "상태",
                cell: (row) => {
                  const [tone, label] = STATE[row.state];
                  return <Badge color={TONE_COLOR[tone]}>{label}</Badge>;
                },
              },
              { title: "서류 종류", rowHeader: true, nowrap: true, cell: (row) => PAPER_LABEL[row.kind] },
              {
                title: "주민등록번호",
                nowrap: true,
                cell: (row) => (row.masking === "waiting" ? <Badge color="yellow">먼저 가려야 함</Badge> : null),
              },
              {
                title: "열기",
                untitled: true,
                drops: true,
                nowrap: true,
                cell: (row) => (
                  <TextButton onPress={() => setOpened(opened === row.document_id ? null : row.document_id)}>
                    {opened === row.document_id ? "닫기" : "열기"}
                  </TextButton>
                ),
              },
            ]}
          />
        )}
      </Card>
      {opened && <DocumentView key={opened} client={client} documentId={opened} />}
    </>
  );
}

const MEMO = { memo: "확인한 서류와 방법", memoHelp: "직원만 봅니다. 개인정보는 적지 마세요." };

/** What staff may do with a claim that waits. Ending the earlier representatives stands beside keeping them only when
 * the tax office denied every one; otherwise asking it again comes first, and ending them needs a reason. */
function Decide({ client, claim }: { client: DawneerClient; claim: StaffClaim }) {
  const queries = useQueryClient();
  const [endReason, setEndReason] = useState<EndReason>();
  const [refusal, setRefusal] = useState<StaffClaim["refusal_choices"][number]>();
  const key = ["staff-claim", claim.claim_id];
  /** Does the act and shows the claim as it now stands; a claim that moved meanwhile is read again under the refusal. */
  const act = async (moved: Promise<StaffClaim>) => {
    try {
      queries.setQueryData(key, await moved);
    } catch (error) {
      if (error instanceof ApiError && error.status === 409) void queries.invalidateQueries({ queryKey: key });
      throw error;
    }
  };
  const ask = useMutation({ mutationFn: () => act(client.staffAskRepresentatives(claim.claim_id)) });
  const decide = async (decision: StaffDecision) => {
    await act(client.staffDecideClaim(claim.claim_id, decision));
    void queries.invalidateQueries({ queryKey: ["staff-claims"] });
  };
  const blocked = ask.isPending || claim.masking_waits;
  const earlier = claim.representatives.length;
  const may = ending(claim.representatives);
  const { fingerprint } = claim;
  const name = claim.name ?? "이 조직";
  const shared = {
    ...MEMO,
    now: [
      ["인증", name],
      ["앞에 있는 대표", earlier > 0 && `${earlier}명`],
    ] as [string, string | false][],
    seen: fingerprint,
    disabled: blocked,
    refusal: staffRefusal,
  };
  // Looked at again once the head office's 대표 came: its member is in the business meanwhile.
  const inside = claim.decisions.some((move) => move.state === "joined");
  const joins = inside
    ? `인증을 낸 회원이 ${name}의 대표로 그대로 남고 알림을 받습니다.`
    : `인증을 낸 회원이 ${name}의 대표가 되고 알림을 받습니다.`;
  const approve = (note: string, end: boolean) =>
    decide({
      decision: "approve",
      end_earlier_representatives: end,
      end_reason: (end && endReason) || null,
      note,
      fingerprint,
    });
  const endEarlier = (
    <ConfirmAction
      {...shared}
      danger
      label="앞 대표를 끝내고 인증"
      title={`${name}: 앞 대표를 끝내고 인증할까요?`}
      effects={[
        joins,
        `앞에 있는 대표 ${earlier}명의 소속이 바로 끝나고, 끝났다는 알림을 받습니다.`,
        "끝난 대표의 소속은 그 회원의 화면에서 되돌릴 수 있습니다.",
      ]}
      onConfirm={(note) => approve(note, true)}
    >
      {may === "needs_reason" && (
        <Select
          label="앞 대표를 끝내는 이유"
          none="고르세요"
          size="m"
          value={endReason}
          check={endReason ? undefined : "이유를 골라 주세요."}
          options={(Object.keys(END_REASON_LABEL) as EndReason[]).map((value) => ({ value, label: END_REASON_LABEL[value] }))}
          onChange={setEndReason}
        />
      )}
    </ConfirmAction>
  );
  return (
    <Card>
      <CardTitle>결정</CardTitle>
      {claim.masking_waits && (
        <Text as="p" typography="body-small" color="warning">
          주민등록번호를 아직 다 가리지 않은 서류가 있습니다. 아래 낸 서류에서 열어 먼저 가려 주세요.
        </Text>
      )}
      <Stack row wrap gap="8">
        {may === "needs_reason" && (
          <Button loading={ask.isPending} onPress={() => ask.mutate()}>
            국세청에 다시 묻기
          </Button>
        )}
        <ConfirmAction
          {...shared}
          main={may !== "needs_reason"}
          label={earlier === 0 ? "인증하기" : `${earlier === 1 ? "둘 다" : "모두"} 대표로 인증`}
          title={`${name} 인증을 해 줄까요?`}
          effects={earlier > 0 ? [joins, `앞에 있는 대표 ${earlier}명도 그대로 대표입니다.`] : [joins]}
          onConfirm={(note) => approve(note, false)}
        />
        {may === "denied" && endEarlier}
        <ConfirmAction
          {...shared}
          danger
          label="거절"
          title={`${name} 인증을 거절할까요?`}
          effects={[
            "이 인증이 거절로 끝나고, 회원이 알림을 받습니다. 회원은 다시 인증할 수 있습니다.",
            "고른 이유와 메모는 회원에게 나가지 않습니다. 다음에 할 일만 나갑니다.",
            inside
              ? "회원은 이 회사에 이미 들어와 있습니다. 그 소속이 바로 끝나 매물과 문의를 다룰 수 없습니다."
              : "앞에 있는 대표는 그대로입니다.",
          ]}
          onConfirm={async (note) =>
            refusal && (await decide({ decision: "refuse", reason: refusal.reason, note, fingerprint }))
          }
        >
          <Select
            label="이유"
            none="고르세요"
            size="m"
            value={refusal?.reason}
            check={refusal ? undefined : "이유를 골라 주세요."}
            options={claim.refusal_choices.map(({ reason }) => ({ value: reason, label: REFUSAL_LABEL[reason] }))}
            onChange={(reason) => setRefusal(claim.refusal_choices.find((choice) => choice.reason === reason))}
          />
          {refusal && (
            <Text as="p" typography="body-small" color="tertiary">
              회원에게는 {NEXT_STEP_LABEL[refusal.next_step]}
            </Text>
          )}
        </ConfirmAction>
      </Stack>
      {may === "needs_reason" && (
        <>
          <Text as="p" typography="body-small" color="tertiary">
            국세청이 앞 대표를 아니라고 하지 않았습니다. 서류로 확인했을 때만 이유를 적고 끝내세요.
          </Text>
          <Stack row>{endEarlier}</Stack>
        </>
      )}
      {ask.isError && (
        <Text as="p" typography="body-small" color="danger" role="alert">
          {staffRefusal(ask.error)}
        </Text>
      )}
    </Card>
  );
}

/** Every move of a claim, the oldest first. */
function Decisions({ client, claim }: { client: DawneerClient; claim: StaffClaim }) {
  const staffName = useStaffNames(
    client,
    claim.decisions.map((move) => move.decided_by_staff_id),
  );
  return (
    <Card>
      <CardTitle>지나온 결정</CardTitle>
      {claim.decisions.length === 0 ? (
        <Text as="p" typography="body-small" color="tertiary">
          아직 없습니다.
        </Text>
      ) : (
        <Table
          label="지나온 결정"
          rows={claim.decisions}
          rowKey={(_, at) => at}
          columns={[
            {
              title: "결정",
              cell: (move) => {
                const [tone, label] = CLAIM_STATE[move.state];
                return <Badge color={TONE_COLOR[tone]}>{label}</Badge>;
              },
            },
            { title: "때", nowrap: true, cell: (move) => formatTime(move.decided_at) },
            {
              title: "누가",
              nowrap: true,
              cell: (move) =>
                move.decided_by_staff_id ? (
                  <Text title={move.decided_by_staff_id}>{staffName(move.decided_by_staff_id)}</Text>
                ) : (
                  "저절로"
                ),
            },
            {
              title: "이유와 메모",
              wide: true,
              cell: (move) => (
                <Stack gap="4">
                  {move.waits_for && <Text>{WAITS_FOR[move.waits_for][0]}</Text>}
                  {move.refusal_reason && <Text>{REFUSAL_LABEL[move.refusal_reason]}</Text>}
                  {move.note && <Text color="tertiary">{move.note}</Text>}
                </Stack>
              ),
            },
          ]}
        />
      )}
    </Card>
  );
}
