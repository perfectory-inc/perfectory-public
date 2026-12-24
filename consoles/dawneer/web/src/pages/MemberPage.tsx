/** @jsxImportSource @perfectory/ui */
import { formatTime } from "@perfectory/korean";
import {
  Badge,
  Button,
  Card,
  Form,
  SegmentedControl,
  Skeleton,
  Stack,
  Table,
  Text,
  TextField,
} from "@perfectory/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { type ReactNode, useState } from "react";

import type { DawneerClient, StaffMembership, StaffPlacement } from "../api/client";
import { ConfirmAction } from "../components/ConfirmAction";
import {
  ENDED_LABEL,
  KIND_LABEL,
  ROLE_LABEL,
  registrationNumber,
  STANDING,
  staffRefusal,
  VERIFIED_LABEL,
} from "../lib/claims";
import { shortId, TONE_COLOR } from "../lib/documents";
import { Failed } from "../parts/Failed";
import { DocumentCard, MemberLink } from "./DocumentCard";
import { MemberTabs } from "./MemberTabs";

const MEMO = { memo: "메모", memoHelp: "확인한 서류와 이유를 적습니다. 직원만 봅니다. 개인정보는 적지 마세요." };

/** A member found by e-mail or phone: their places in offices and businesses, which staff end, put back and add on the
 * documents they checked, and their suspension. */
export function MemberPage({
  client,
  opened,
}: {
  client: DawneerClient;
  /** The member a link names. */
  opened: string | null;
}) {
  const [phone, setPhone] = useState("");
  const lookup = useMutation({
    mutationFn: () => client.staffLookupMember(phone.trim()),
    onSuccess: (found) => {
      const [only, ...others] = found;
      if (only && others.length === 0) window.location.hash = `/members/${only.member_id}`;
    },
  });
  return (
    <Stack as="section" gap="16">
      <MemberTabs current="members" />
      <Card>
        <Form onSubmit={lookup.mutate}>
          <Stack row>
            <TextField
              label="회원의 휴대전화 번호"
              inputMode="tel"
              required
              value={phone}
              onChange={setPhone}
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
            그 번호의 회원이 없습니다.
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
      {opened && <OneMember key={opened} client={client} memberId={opened} />}
    </Stack>
  );
}

function OneMember({ client, memberId }: { client: DawneerClient; memberId: string }) {
  const queries = useQueryClient();
  const [done, setDone] = useState<string | null>(null);
  const key = ["staff-memberships", memberId];
  const places = useQuery({
    queryKey: key,
    queryFn: () => client.staffMemberships(memberId),
    // Every read is one audit event.
    refetchOnReconnect: false,
    gcTime: 0,
  });
  /** Does the act and reads the places again, whether it was taken or refused: a refusal says they moved. */
  const act = async (moved: Promise<unknown>, said: string) => {
    setDone(null);
    try {
      await moved;
      setDone(said);
    } finally {
      void queries.invalidateQueries({ queryKey: key });
    }
  };
  const place = (placement: StaffPlacement) => act(client.staffPlaceMember(memberId, placement), "소속으로 넣었습니다.");
  const end = (organizationId: string, note: string) =>
    act(client.staffEndMembership(memberId, organizationId, note), "소속을 끝냈습니다.");
  if (places.isError)
    return <Failed title="회원의 소속을 불러오지 못했습니다" why={staffRefusal(places.error)} query={places} />;
  return (
    <>
      <Card>
        <Stack row wrap between gap="8">
          <Text as="h2" typography="title-small" title={memberId}>
            {places.data ? (places.data.member_name ?? "이름 모름") : <Skeleton />}{" "}
            <Text typography="caption" color="tertiary">
              {shortId(memberId)}
            </Text>
          </Text>
          <NewPlace onPlace={place} />
        </Stack>
        {done && (
          <Text as="p" typography="body-small" color="positive" role="status">
            {done}
          </Text>
        )}
        {places.data?.memberships.length === 0 ? (
          <Text as="p" typography="body-small" color="tertiary">
            소속된 곳이 없습니다.
          </Text>
        ) : (
          <Table
            label="회원의 소속"
            rows={places.data?.memberships}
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
              { title: "이름", rowHeader: true, wide: true, cell: (one) => <Organization of={one.organization} /> },
              { title: "역할", nowrap: true, cell: (one) => ROLE_LABEL[one.role] },
              { title: "확인한 방법", nowrap: true, cell: (one) => VERIFIED_LABEL[one.verified_through] },
              { title: "들어온 때", nowrap: true, cell: (one) => formatTime(one.joined_at) },
              { title: "끝난 때", nowrap: true, cell: (one) => one.ended_at && formatTime(one.ended_at) },
              {
                title: "할 일",
                untitled: true,
                nowrap: true,
                cell: (one) => <EndOrReturn of={one} onEnd={end} onReturn={place} />,
              },
            ]}
          />
        )}
      </Card>
      <MemberDocuments client={client} memberId={memberId} />
    </>
  );
}

function Organization({ of }: { of: StaffMembership["organization"] }) {
  const [tone, standing] = STANDING[of.standing];
  return (
    <Stack gap="4">
      <Stack row wrap gap="4">
        {of.name ?? "이름 모름"}
        <Badge color={TONE_COLOR[tone]}>{standing}</Badge>
      </Stack>
      <Text color="tertiary">
        {KIND_LABEL[of.kind]}
        {of.sigungu_code && ` ${of.sigungu_code}`} · {registrationNumber(of.kind, of.registration_number)}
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
  const { kind, sigungu_code, registration_number } = organization;
  const shared = {
    ...MEMO,
    size: "s",
    now: [
      ["소속", `${organization.name ?? KIND_LABEL[kind]} · ${registrationNumber(kind, registration_number)}`],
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

/** Puts the member in an office or a business that is not in the list yet. */
function NewPlace({ onPlace }: { onPlace: (placement: StaffPlacement) => Promise<void> }) {
  const [kind, setKind] = useState<StaffPlacement["kind"]>("brokerage");
  const [sigungu, setSigungu] = useState("");
  const [number, setNumber] = useState("");
  const [role, setRole] = useState<StaffPlacement["role"]>("broker");
  const office = kind === "brokerage";
  const written = office ? number.trim() : number.replace(DIGITS, "");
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
      onConfirm={(note) =>
        onPlace({
          kind,
          sigungu_code: office ? sigungu.trim() : null,
          registration_number: written,
          role: office ? role : "representative",
          note,
        })
      }
    >
      <Stack row>
        <SegmentedControl label="넣을 곳" value={kind} items={choices(KIND_LABEL)} onChange={setKind} />
      </Stack>
      {office && (
        <>
          <Stack row>
            <SegmentedControl label="역할" value={role} items={choices(ROLE_LABEL)} onChange={setRole} />
          </Stack>
          <TextField
            label="시군구 코드"
            help="법정동 코드의 앞 다섯 자리"
            inputMode="numeric"
            required
            maxLength={5}
            value={sigungu}
            check={/^[0-9]{5}$/.test(sigungu.trim()) ? undefined : "숫자 다섯 자리로 적어 주세요."}
            onChange={setSigungu}
          />
        </>
      )}
      <TextField
        label={office ? "중개사무소 등록번호" : "사업자등록번호"}
        {...(office ? {} : { help: "숫자 열 자리" })}
        required
        maxLength={64}
        value={number}
        check={office || written.length === 10 ? undefined : "숫자 열 자리로 적어 주세요."}
        onChange={setNumber}
      />
    </ConfirmAction>
  );
}

/** The member's documents, asked for only when staff open them: each look is audited and its links last minutes. */
function MemberDocuments({ client, memberId }: { client: DawneerClient; memberId: string }) {
  const documents = useMutation({ mutationFn: () => client.staffMemberDocuments(memberId) });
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
          client={client}
          document={document}
          onAgain={() => documents.mutate()}
        />
      ))}
    </>
  );
}
