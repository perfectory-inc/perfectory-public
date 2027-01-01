/** @jsxImportSource @perfectory/ui */
import { formatTime, koreaToday } from "@perfectory/korean";
import { Badge, Button, Card, Checkbox, DatePicker, Form, RadioCards, SegmentedControl, Select, Stack, Table, Text, TextField } from "@perfectory/ui";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useRouter } from "next/navigation";
import { useState } from "react";

import {
  type NewSuspension,
  type StaffMembership,
  type StaffMemberships,
  type StaffPlacement,
  staffBrokerOffices,
  staffEndMembership,
  staffEndSuspension,
  staffMemberDocuments,
  staffMemberLookup,
  staffPlace,
  staffSuspendMember,
} from "@perfectory/platform/member";
import { staffMembershipsOptions } from "@perfectory/platform/member/query";
import { useRead } from "@perfectory/ui/read";
import type { SessionInfo } from "../api/session";
import { ConfirmAction } from "../components/ConfirmAction";
import { readNow, whole } from "../lib/asks";
import {
  ENDED_LABEL,
  KIND_LABEL,
  ROLE_LABEL,
  RULE_LABEL,
  organizationNumbers,
  STANDING,
  staffRefusal,
  VERIFIED_LABEL,
} from "../lib/claims";
import { shortId, TONE_COLOR } from "../lib/documents";
import { type NameOf, useRegionNames } from "../lib/regions";
import { Screen } from "../parts/Screen";
import { Shown } from "../parts/Shown";
import { DocumentCard, MemberLink } from "./DocumentCard";
import { MemberTabs } from "./MemberTabs";

const MEMO = { memo: "확인한 서류와 이유", memoHelp: "직원만 봅니다. 개인정보는 적지 마세요." };

/** A member found by e-mail or phone: their places in offices and businesses, which staff end, put back and add on the
 * documents they checked, and their suspension. Who does the one need not do the other. */
export function MemberPage({
  opened,
  me,
}: {
  /** The member a link names. */
  opened: string | null;
  me: SessionInfo;
}) {
  const verifies = me.can.includes("staffPlace");
  const suspends = me.can.includes("staffSuspendMember");
  const [contact, setContact] = useState("");
  const router = useRouter();
  const lookup = useMutation({
    mutationFn: async () => (await staffMemberLookup({ body: { contact: contact.trim() } })).data,
    onSuccess: (found) => {
      const [only, ...others] = found;
      if (only && others.length === 0) router.push(`/members/${only.member_id}`);
    },
  });
  return (
    <Screen title={!verifies && "회원"}>
      {verifies && <MemberTabs current="members" />}
      <Card>
        <Form onSubmit={lookup.mutate}>
          <Stack row>
            <TextField
              label="회원의 이메일이나 휴대폰 번호"
              required
              maxLength={320}
              value={contact}
              onChange={setContact}
              action={
                <Button type="submit" loading={lookup.isPending}>
                  회원 찾기
                </Button>
              }
            />
          </Stack>
        </Form>
        {lookup.isError && (
          <Text as="p" typography="body-small" color="danger" role="alert">
            {staffRefusal(lookup.error)}
          </Text>
        )}
        {lookup.data?.length === 0 && (
          <Text as="p" typography="body-small" color="tertiary" role="status">
            그 이메일이나 번호를 쓰는 회원이 없습니다.
          </Text>
        )}
        {lookup.data && lookup.data.length > 1 && (
          <Text typography="body-small">
            <Stack as="ul" row wrap gap="12">
              {lookup.data.map((found) => (
                <li key={found.member_id}>
                  <MemberLink of={found} />
                </li>
              ))}
            </Stack>
          </Text>
        )}
      </Card>
      {opened && <OneMember key={opened} memberId={opened} verifies={verifies} suspends={suspends} />}
    </Screen>
  );
}

function OneMember({
  memberId,
  verifies,
  suspends,
}: {
  memberId: string;
  verifies: boolean;
  suspends: boolean;
}) {
  const queries = useQueryClient();
  const [done, setDone] = useState<string | null>(null);
  const path = { member_id: memberId };
  const asked = staffMembershipsOptions({ path });
  // Every read is one audit event.
  const read = useRead({ ...asked, refetchOnReconnect: false, gcTime: 0 });
  const found = readNow(read);
  const nameOf = useRegionNames(found?.memberships.flatMap(({ organization }) => organization.sigungu_code ?? []) ?? []);
  /** Does the act and reads the places again, whether it was taken or refused: a refusal says they moved. */
  const act = async (moved: Promise<unknown>, said: string) => {
    setDone(null);
    try {
      await moved;
      setDone(said);
    } finally {
      void queries.invalidateQueries({ queryKey: asked.queryKey });
    }
  };
  const place = (placement: StaffPlacement) => act(staffPlace({ path, body: placement }), "소속으로 넣었습니다.");
  const end = (organizationId: string, note: string) =>
    act(staffEndMembership({ path: { ...path, organization_id: organizationId }, body: { note } }), "소속을 끝냈습니다.");
  return (
    <Shown read={read} waiting="회원을 불러오는 중" lost={{ title: "회원을 불러오지 못했습니다", why: staffRefusal }}>
      {(member) => (
        <>
          <Card>
            <Stack row wrap between gap="8">
              <Text as="h2" typography="title-small" title={memberId}>
                {member.member_name ?? "이름 모름"}{" "}
                <Text typography="caption" color="tertiary">
                  {shortId(memberId)}
                </Text>
              </Text>
              {verifies && <NewPlace onPlace={place} />}
            </Stack>
            {done && (
              <Text as="p" typography="body-small" color="positive" role="status">
                {done}
              </Text>
            )}
            <Suspension
              of={member}
              acts={suspends}
              onSuspend={(suspension) => act(staffSuspendMember({ path, body: suspension }), "회원을 정지했습니다.")}
              onLift={(note) => act(staffEndSuspension({ path, body: { note } }), "정지를 풀었습니다.")}
            />
            {member.memberships.length === 0 ? (
              <Text as="p" typography="body-small" color="tertiary">
                소속된 곳이 없습니다.
              </Text>
            ) : (
              <Table
                label="회원의 소속"
                rows={member.memberships}
                rowKey={(one) => `${one.organization.organization_id}-${one.joined_at}`}
                columns={[
                  {
                    title: "소속",
                    cell: (one) =>
                      one.active ? (
                        <Badge color="green">지금 소속</Badge>
                      ) : (
                        <Stack gap="4" align="start">
                          <Badge>끝남</Badge>
                          {one.ended_reason && <Text color="tertiary">{ENDED_LABEL[one.ended_reason]}</Text>}
                        </Stack>
                      ),
                  },
                  { title: "이름", rowHeader: true, wide: true, cell: (one) => <Organization of={one.organization} nameOf={nameOf} /> },
                  { title: "역할", nowrap: true, cell: (one) => ROLE_LABEL[one.role] },
                  { title: "확인한 방법", nowrap: true, cell: (one) => VERIFIED_LABEL[one.verified_through] },
                  { title: "들어온 때", nowrap: true, cell: (one) => formatTime(one.joined_at) },
                  { title: "끝난 때", nowrap: true, cell: (one) => one.ended_at && formatTime(one.ended_at) },
                  {
                    title: "할 일",
                    untitled: true,
                    drops: true,
                    nowrap: true,
                    cell: (one) => verifies && <EndOrReturn of={one} onEnd={end} onReturn={place} />,
                  },
                ]}
              />
            )}
          </Card>
          {verifies && <MemberDocuments memberId={memberId} />}
        </>
      )}
    </Shown>
  );
}

/** Whether the member is suspended, with the acts that suspend them, change it and lift it. */
function Suspension({
  of: { member_name, suspension },
  acts,
  onSuspend,
  onLift,
}: {
  of: StaffMemberships;
  acts: boolean;
  onSuspend: (suspension: NewSuspension) => Promise<void>;
  onLift: (note: string) => Promise<void>;
}) {
  const [rule, setRule] = useState<NewSuspension["rule"]>();
  const [day, setDay] = useState<string>();
  const [endless, setEndless] = useState(false);
  const until = suspension && (suspension.until ? `${formatTime(suspension.until)}까지` : "끝나는 날 없음");
  const stands = suspension && [until, suspension.rule && RULE_LABEL[suspension.rule]].filter(Boolean).join(" · ");
  const how = (
    <>
      <Badge color={suspension ? "red" : "green"}>{suspension ? "정지됨" : "쓸 수 있음"}</Badge>
      {stands && <Text typography="body-small">{stands}</Text>}
    </>
  );
  if (!acts)
    return (
      <Stack row wrap gap="8">
        {how}
      </Stack>
    );
  const shared = {
    size: "s",
    memoHelp: "직원만 봅니다. 개인정보는 적지 마세요.",
    now: [
      ["회원", member_name ?? "이름 모름"],
      ["정지", stands ?? "정지되지 않음"],
    ] as [string, string][],
    seen: stands ?? "",
    refusal: (error: Error) => staffRefusal(error, "회원을 정지할"),
  } as const;
  return (
    <Stack row wrap gap="8">
      {how}
      <ConfirmAction
        {...shared}
        danger
        label={suspension ? "정지 바꾸기" : "정지"}
        title={suspension ? "회원의 정지를 바꿀까요?" : "회원을 정지할까요?"}
        effects={[
          "다음 요청부터 새로 하는 일이 모두 막힙니다. 로그인해 내 정보를 보고, 문의하고, 탈퇴하는 것은 됩니다.",
          "회원에게 어긴 약관과 끝나는 날이 보입니다.",
          "끝나는 날이 지나면 저절로 풀립니다.",
        ]}
        memo="정지하는 근거"
        onConfirm={async (note) =>
          rule &&
          // The whole of that day here.
          (await onSuspend({ rule, until: endless ? null : new Date(`${day}T23:59:59+09:00`).toISOString(), note }))
        }
      >
        <Select
          label="어긴 약관"
          none="고르세요"
          size="m"
          value={rule}
          options={choices(RULE_LABEL)}
          check={rule ? undefined : "어긴 약관을 골라 주세요."}
          onChange={setRule}
        />
        {!endless && (
          <DatePicker
            label="끝나는 날"
            size="m"
            value={day}
            check={!day ? "끝나는 날을 골라 주세요. 그날까지 정지됩니다." : day < koreaToday() ? "오늘이나 그 뒤로 골라 주세요." : undefined}
            onChange={setDay}
          />
        )}
        <Checkbox label="끝나는 날 없이 정지" checked={endless} onChange={setEndless} />
      </ConfirmAction>
      {suspension && (
        <ConfirmAction
          {...shared}
          label="정지 풀기"
          title="회원의 정지를 풀까요?"
          effects={["회원이 바로 전처럼 쓸 수 있습니다."]}
          memo="정지를 푸는 이유"
          onConfirm={onLift}
        />
      )}
    </Stack>
  );
}

function Organization({ of, nameOf }: { of: StaffMembership["organization"]; nameOf: NameOf }) {
  const [tone, standing] = STANDING[of.standing];
  return (
    <Stack gap="4">
      <Stack row wrap gap="4">
        {of.name ?? "이름 모름"}
        <Badge color={TONE_COLOR[tone]}>{standing}</Badge>
      </Stack>
      <Text color="tertiary">
        {[KIND_LABEL[of.kind], of.sigungu_code && nameOf(of.sigungu_code), organizationNumbers(of)].filter(Boolean).join(" · ")}
      </Text>
    </Stack>
  );
}

function EndOrReturn({
  of: { organization, role, active },
  onEnd,
  onReturn,
}: {
  of: StaffMembership;
  onEnd: (organizationId: string, note: string) => Promise<void>;
  onReturn: (placement: StaffPlacement) => Promise<void>;
}) {
  const { kind, sigungu_code } = organization;
  // A business is found by any of its workplaces.
  const registration_number = organization.registration_number ?? organization.workplaces[0]?.registration_number ?? "";
  const shared = {
    ...MEMO,
    size: "s",
    now: [
      ["소속", `${organization.name ?? KIND_LABEL[kind]} · ${organizationNumbers(organization)}`],
      ["역할", ROLE_LABEL[role]],
    ] as [string, string][],
    refusal: staffRefusal,
  } as const;
  return active ? (
    <ConfirmAction
      key="end"
      {...shared}
      danger
      label="끝내기"
      title="이 소속을 끝낼까요?"
      effects={[
        "이곳의 매물과 문의를 다루는 일을 바로 못 하게 됩니다.",
        "이 회원이 올린 매물은 내려가지 않고 이곳에 남습니다.",
        "되돌리려면 이 줄에서 되돌리기를 누릅니다.",
      ]}
      onConfirm={(note) => onEnd(organization.organization_id, note)}
    />
  ) : (
    <ConfirmAction
      key="return"
      {...shared}
      label="되돌리기"
      title="끝난 소속을 되돌릴까요?"
      effects={["회원이 같은 역할로 다시 소속됩니다.", "그 사이 들어온 다른 대표는 그대로입니다."]}
      onConfirm={(note) => onReturn({ kind, sigungu_code, registration_number, role, note })}
    />
  );
}

const DIGITS = /[^0-9]/g;
const choices = <Value extends string>(labels: Record<Value, string>) =>
  (Object.keys(labels) as Value[]).map((value) => ({ value, label: labels[value] }));

/** Puts the member in an office or a business that is not in the list yet. An office is picked from the roster by its
 * registration number, so that staff see its name and address before they press. */
function NewPlace({
  onPlace,
}: {
  onPlace: (placement: StaffPlacement) => Promise<void>;
}) {
  const [kind, setKind] = useState<StaffPlacement["kind"]>("brokerage");
  const [number, setNumber] = useState("");
  const [role, setRole] = useState<StaffPlacement["role"]>("broker");
  const [picked, setPicked] = useState<string>();
  const find = useMutation({
    mutationFn: async () => (await staffBrokerOffices({ query: { registration_number: number.trim() } })).data,
    onSuccess: ([only, ...others]) => setPicked(only && others.length === 0 ? only.sigungu_code : undefined),
  });
  const office = kind === "brokerage";
  const digits = number.replace(DIGITS, "");
  const chosen = find.data?.find((one) => one.sigungu_code === picked);
  const write = (text: string) => {
    setNumber(text);
    // What was found is another number's.
    find.reset();
    setPicked(undefined);
  };
  return (
    <ConfirmAction
      {...MEMO}
      size="s"
      label="소속에 넣기"
      title="회원을 소속에 넣기"
      effects={[
        "인증으로 확인되지 않는 회원을, 서류를 직접 확인하고 넣는 일입니다.",
        "회원이 바로 이곳의 매물과 문의를 다룰 수 있습니다.",
      ]}
      refusal={staffRefusal}
      onConfirm={async (note) => {
        if (!office)
          await onPlace({ kind, sigungu_code: null, registration_number: digits, role: "representative", note });
        else if (chosen)
          await onPlace({
            kind,
            sigungu_code: chosen.sigungu_code,
            registration_number: chosen.registration_number,
            role,
            note,
          });
      }}
    >
      <Stack row>
        <SegmentedControl label="넣을 곳" value={kind} items={choices(KIND_LABEL)} onChange={setKind} />
      </Stack>
      {office ? (
        <>
          <Stack row>
            <SegmentedControl label="역할" value={role} items={choices(ROLE_LABEL)} onChange={setRole} />
          </Stack>
          <TextField
            label="중개사무소 등록번호"
            required
            maxLength={64}
            value={number}
            check={officeCheck(number, find)}
            onChange={write}
            action={
              <Button color="neutral" variant="weak" disabled={!number.trim()} loading={find.isPending} onPress={() => find.mutate()}>
                찾기
              </Button>
            }
          />
          {find.isError && (
            <Text as="p" typography="body-small" color="danger" role="alert">
              {staffRefusal(find.error)}
            </Text>
          )}
          {find.data?.length === 0 && (
            <Text as="p" typography="body-small" color="tertiary" role="status">
              명부에 없는 번호입니다. 새로 연 사무소는 명부에 오른 뒤에 넣을 수 있습니다. 그 사무소의 대표가 공짱에서 중개사 인증을 신청하면
              먼저 접수되고, 명부에 오르는 대로 저절로 이어집니다.
            </Text>
          )}
          {find.data && find.data.length > 0 && (
            <RadioCards
              label="찾은 사무소"
              value={picked}
              items={find.data.map((one) => ({
                value: one.sigungu_code,
                label: one.name ?? "이름 모름",
                note: [one.address, one.registration_number, one.status_name].filter(Boolean).join(" · "),
              }))}
              check={chosen ? undefined : "넣을 사무소를 골라 주세요."}
              onChange={setPicked}
            />
          )}
        </>
      ) : (
        <TextField
          label="사업자등록번호"
          help="숫자 열 자리"
          required
          maxLength={64}
          value={number}
          check={digits.length === 10 ? undefined : "숫자 열 자리로 적어 주세요."}
          onChange={write}
        />
      )}
    </ConfirmAction>
  );
}

/** What the office's number still lacks. */
function officeCheck(number: string, { data }: { data: unknown[] | undefined }) {
  if (!number.trim()) return "등록번호를 적어 주세요.";
  if (!data) return "찾기를 눌러 사무소를 확인해 주세요.";
  return data.length > 0 ? undefined : "명부에 있는 등록번호를 적어 주세요.";
}

/** The member's documents, asked for only when staff open them: each look is audited and its links last minutes. */
function MemberDocuments({ memberId }: { memberId: string }) {
  const documents = useMutation({ mutationFn: () => whole((page_token) => staffMemberDocuments({ path: { member_id: memberId }, query: { ...(page_token && { page_token }) } })) });
  return (
    <>
      <Card>
        <Text as="h2" typography="body" strong>
          올린 서류
        </Text>
        <Stack row wrap gap="8">
          <Button size="s" color="neutral" variant="weak" loading={documents.isPending} onPress={() => documents.mutate()}>
            {documents.data ? "다시 보기" : "서류 보기"}
          </Button>
          <Text typography="caption" color="tertiary">
            {documents.data?.length === 0 ? "올린 서류가 없습니다." : "열 때마다 누가 보았는지 기록이 남습니다."}
          </Text>
        </Stack>
        {documents.isError && (
          <Text as="p" typography="body-small" color="danger" role="alert">
            {staffRefusal(documents.error)}
          </Text>
        )}
      </Card>
      {documents.data?.map((document) => (
        <DocumentCard
          key={document.document_id}
          document={document}
          onAgain={() => documents.mutate()}
        />
      ))}
    </>
  );
}
