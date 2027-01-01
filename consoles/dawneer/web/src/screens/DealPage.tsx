/** @jsxImportSource @perfectory/ui */
import { formatDay, formatTime, koreaToday } from "@perfectory/korean";
import { Alert, Badge, Button, DatePicker, Grid, InfoList, List, ListRow, MultilineTextField, Stack, Table, Text, TextButton, toast } from "@perfectory/ui";
import { useMutation } from "@tanstack/react-query";
import { useRouter } from "next/navigation";
import { useState } from "react";

import { PlatformError } from "@perfectory/platform";
import {
  type DealWork,
  type StaffDealRequest,
  staffDealContact,
  staffSellerContact,
  staffStartSellerConversation,
} from "@perfectory/platform/member";
import type { SessionInfo } from "../api/session";
import { ConfirmAction } from "../components/ConfirmAction";
import { once, readNow } from "../lib/asks";
import {
  ANSWER,
  asked,
  cardTitle,
  DIRECT_ONLY,
  dealRefusal,
  dealUnread,
  dealStatus,
  END_REASON,
  HANDLED_BY,
  listingIn,
  NOT_SHOWN,
  offers,
  onHold,
  PURPOSE,
  regionsText,
  runs,
  SIDE,
  stepText,
} from "../lib/deals";
import { useRegionNames } from "../lib/regions";
import { type StaffNameOf, useStaffNames } from "../lib/staffNames";
import { type RecordWork, useDeal } from "../lib/useDeal";
import { Screen } from "../parts/Screen";
import { Shown } from "../parts/Shown";
import { DealContract, Listed } from "./DealContract";
import { Offices, Proposals } from "./DealOffices";
import { ListingName } from "./ListingName";
import { Section } from "./Section";
import { Talk } from "./Talk";

/** What each part of the screen is given: the request, whether this person acts on it, and how. */
type Part = { deal: StaffDealRequest; acts: boolean; record: RecordWork; me: SessionInfo };

/** One request: what is known on the left, what to do on the right. */
export function DealPage({ requestId, me }: { requestId: string; me: SessionInfo }) {
  const { deal: read, acts, record, entrust, send } = useDeal(requestId, me);
  const found = readNow(read);
  const staffName = useStaffNames([
    found?.assigned_to,
    ...(found?.steps ?? []).flatMap((step) => [step.actor, (step.detail as { to?: string }).to]),
  ]);
  return (
    <Screen back={{ href: "/deals", label: "의뢰" }} {...(found && headOf(found))}>
      <Shown read={read} waiting="의뢰를 불러오는 중" lost={{ title: "의뢰를 불러오지 못했습니다", why: dealUnread }}>
        {(deal) => {
          const part = { deal, acts, record, me };
          return (
            <>
              {deal.status !== "ended" && !me.can.includes("recordDealStep") && (
                <Alert color="blue">맡기, 매물 보내기, 중개사에게 알리기, 계약 적기는 의뢰 담당만 할 수 있습니다. 관리자는 의뢰와 연락처를 볼 수 있습니다.</Alert>
              )}
              {onHold(deal).map((why) => (
                <Alert key={why} color="yellow" icon="warning">
                  {why}
                </Alert>
              ))}
              <Grid min="480">
                <Stack gap="16">
                  {deal.side === "buy" ? (
                    <>
                      <Conditions deal={deal} />
                      <Sent {...part} />
                      <Proposals deal={deal} me={me} send={acts && deal.status !== "settling" && onHold(deal).length === 0 ? send : undefined} />
                    </>
                  ) : (
                    <Offer {...part} />
                  )}
                  <Steps deal={deal} staffName={staffName} />
                </Stack>
                <Stack gap="16">
                  <Contact staffName={staffName} {...part} />
                  <Talk id={deal.conversation_id} title="회원과의 대화" who="의뢰한 회원" acts={acts} />
                  {deal.side === "buy" && (deal.status === "received" || deal.status === "working") && (
                    <Offices deal={deal} acts={acts} record={record} />
                  )}
                  {acts && <DealContract deal={deal} record={record} entrust={entrust} />}
                </Stack>
              </Grid>
            </>
          );
        }}
      </Shown>
    </Screen>
  );
}

/** What the request is called, how it stands and what else its member asked. */
function headOf(deal: StaffDealRequest) {
  const [status, color] = dealStatus(deal);
  return {
    title: `${SIDE[deal.side]} 의뢰 ${deal.number}`,
    state: (
      <>
        <Badge color={color}>{status}</Badge>
        {deal.suspended && <Badge color="red">정지된 회원</Badge>}
      </>
    ),
    note: [
      PURPOSE[deal.purpose],
      `${formatDay(deal.created_at)} 의뢰`,
      deal.ended_at && `${formatDay(deal.ended_at)} 끝남`,
      deal.end_reason && END_REASON[deal.end_reason],
    ]
      .filter(Boolean)
      .join(" · "),
    beside: deal.other_requests.length > 0 && (
      <Stack row gap="8" wrap>
        <Text typography="body-small" color="tertiary">
          같은 회원의 다른 의뢰
        </Text>
        {deal.other_requests.map(({ request_id, number }) => (
          <Text key={request_id} typography="body-small">
            <TextButton href={`/deals/${request_id}`}>{number}</TextButton>
          </Text>
        ))}
      </Stack>
    ),
  };
}

function Conditions({ deal }: { deal: StaffDealRequest }) {
  const {
    note,
    conditions: { regions = [] },
  } = deal;
  const nameOf = useRegionNames(regions);
  return (
    <Section title="조건">
      <InfoList
        rows={[
          ...asked(deal, regionsText(regions, nameOf)),
          note !== null && [
            "담당자에게 한 말",
            <Text key="note" lines>
              {note}
            </Text>,
          ],
        ]}
      />
    </Section>
  );
}

/** What a seller left to us, and how they would sell it. */
function Offer({ deal, acts, record, me }: Part) {
  const { listing, listing_id, conditions, contract, purpose, note } = deal;
  return (
    <Section title="조건">
      <InfoList
        rows={[
          ["파는 방법", PURPOSE[purpose]],
          conditions.site != null && ["맡긴 곳", conditions.site.address],
          listing_id !== null && ["매물", <ListingName key="listing" id={listing_id} card={listing} me={me} edits={acts && contract !== null} />],
          contract !== null && ["중개 계약", runs(contract)],
          ...offers(deal),
          note !== null && [
            "담당자에게 한 말",
            <Text key="note" lines>
              {note}
            </Text>,
          ],
        ]}
      />
      {acts && conditions.site && deal.status !== "settling" && <Listed deal={deal} record={record} me={me} />}
    </Section>
  );
}

function Sent({ deal, acts, record, me }: Part) {
  const router = useRouter();
  const sent = deal.listings.filter((listing) => listing.sent && !listing.by_member).length;
  return (
    <Section title={sent > 0 ? `보낸 매물 ${sent}개` : "보낸 매물"}>
      {deal.listings.length === 0 ? (
        <Text typography="body-small" color="tertiary">
          아직 보낸 매물이 없습니다.
        </Text>
      ) : (
        <Table
          label="보낸 매물"
          rows={deal.listings}
          rowKey={({ listing_id }) => listing_id}
          opened={({ answer, direct_only, listing_id }) =>
            answer === "broker" &&
            deal.status !== "ended" &&
            onHold(deal).length === 0 &&
            (direct_only ? (
              <Text typography="body-small" color="tertiary">
                {DIRECT_ONLY}
              </Text>
            ) : (
              <Seller requestId={deal.request_id} listingId={listing_id} acts={acts} />
            ))
          }
          columns={[
            {
              title: "매물",
              rowHeader: true,
              wide: true,
              cell: ({ card, listing_id }) => <ListingName id={listing_id} card={card} me={me} />,
            },
            {
              title: "구분",
              nowrap: true,
              cell: ({ card }) =>
                card && <Badge color={HANDLED_BY[card.handled_by][1]}>{HANDLED_BY[card.handled_by][0]}</Badge>,
            },
            { title: "보낸 날", nowrap: true, cell: ({ by_member, sent_at }) => `${formatDay(sent_at)}${by_member ? " 맡김" : ""}` },
            {
              title: "매수자의 대답",
              cell: ({ answer, seen, sent: still }) =>
                answer ? ANSWER[answer] : <Text color="tertiary">{still ? (seen ? "봤고, 아직 답이 없음" : "아직 안 봄") : "거둠"}</Text>,
            },
            {
              title: "할 일",
              untitled: true,
              align: "end",
              nowrap: true,
              drops: true,
              cell: ({ by_member, card, listing_id, sent: still, answer }) =>
                acts &&
                !by_member &&
                still &&
                !answer && (
                  <ConfirmAction
                    size="s"
                    label="거두기"
                    title="보낸 매물을 거둘까요?"
                    now={[["매물", card ? cardTitle(card) : NOT_SHOWN]]}
                    effects={["매수자는 이 매물을 더 볼 수 없습니다.", "다시 보낼 수 있습니다."]}
                    seen={deal.version}
                    onConfirm={() => record(deal, { kind: "unsent", listing_id }, "보낸 매물을 거뒀습니다")}
                    refusal={dealRefusal}
                  />
                ),
            },
          ]}
        />
      )}
      {acts && deal.status !== "settling" && onHold(deal).length === 0 && (
        <Stack align="start">
          <Button
            onPress={() => {
              router.push(`/deals/${deal.request_id}/send`);
            }}
          >
            매물 골라 보내기
          </Button>
        </Stack>
      )}
    </Section>
  );
}

/** How to reach who offers a listing the member left to us: their number when they agreed to it, or a message. */
function Seller({
  requestId,
  listingId,
  acts,
}: {
  requestId: string;
  listingId: string;
  acts: boolean;
}) {
  const router = useRouter();
  // Kept by this screen alone: gone when it closes.
  const path = { request_id: requestId };
  const contact = useMutation({
    mutationFn: async () => (await staffSellerContact({ path, body: { listing_id: listingId } })).data,
    gcTime: 0,
  });
  const refused = contact.error instanceof PlatformError ? contact.error.code : undefined;
  if (contact.data)
    return (
      <InfoList
        rows={[
          ["매도자", contact.data.name],
          ["휴대폰", contact.data.phone],
        ]}
      />
    );
  if (refused === "seller_not_consented" || refused === "too_many_sellers")
    return (
      <Stack gap="8" align="start">
        {refused === "seller_not_consented" ? (
          <Alert color="yellow" icon="lock" title="매도자가 번호를 알려 주는 데 동의하지 않았습니다">
            공짱의 채팅으로 연락하세요.
          </Alert>
        ) : (
          <Alert color="yellow">{contact.error && dealRefusal(contact.error)}</Alert>
        )}
        {acts && (
          <ConfirmAction
            size="s"
            label="매도자에게 채팅하기"
            confirm="보내기"
            title="매도자에게 글을 보낼까요?"
            effects={[
              "매도자에게 중개법인의 이름으로 글이 갑니다.",
              "이미 나누던 대화가 있으면 거기에 이어집니다.",
              "매수자는 이 대화를 볼 수 없습니다.",
            ]}
            memo="보낼 글"
            memoMax={5000}
            onConfirm={async (text) => {
              const ask = { path, body: { listing_id: listingId, text } };
              const { conversation_id } = await once(["seller", ask], (key) =>
                staffStartSellerConversation({ ...ask, headers: { "Idempotency-Key": key } }),
              );
              router.push(`/talks/${conversation_id}`);
            }}
            refusal={dealRefusal}
          />
        )}
      </Stack>
    );
  return (
    <Stack gap="8" align="start">
      <Stack row gap="12" align="center" wrap>
        <Button size="s" color="neutral" variant="weak" loading={contact.isPending} onPress={() => contact.mutate()}>
          매도자 연락처 보기
        </Button>
        <Text typography="caption" color="tertiary">
          매수자가 중개를 맡긴 매물입니다. 볼 때마다 누가 보았는지 기록이 남습니다.
        </Text>
      </Stack>
      {contact.error && (
        <Text role="alert" typography="body-small" color="danger">
          {dealRefusal(contact.error)}
        </Text>
      )}
    </Stack>
  );
}

function Steps({ deal, staffName }: { deal: StaffDealRequest; staffName: StaffNameOf }) {
  const listing = (id: string) => {
    const card = listingIn(deal, id);
    return card ? cardTitle(card) : NOT_SHOWN;
  };
  return (
    <Section title="한 일">
      <List>
        {deal.steps.map((step, at) => (
          <ListRow
            key={deal.steps.length - at}
            name={formatTime(step.recorded_at)}
            title={stepText(step, staffName, listing)}
            {...(step.words ? { note: step.words } : {})}
          />
        ))}
      </List>
    </Section>
  );
}

function Contact({ deal, acts, record, me, staffName }: Part & { staffName: StaffNameOf }) {
  const open = deal.status !== "ended";
  // Kept by this screen alone: gone when it closes.
  const contact = useMutation({ mutationFn: async () => (await staffDealContact({ path: { request_id: deal.request_id } })).data, gcTime: 0 });
  const quick = useMutation({
    mutationFn: ({ what, said, words }: { what: DealWork; said: string; words?: string }) => record(deal, what, said, words),
  });
  const doing = (kind: DealWork["kind"], reached?: boolean) =>
    quick.isPending &&
    quick.variables.what.kind === kind &&
    (quick.variables.what.kind !== "called" || quick.variables.what.reached === reached);
  const [day, setDay] = useState<string | undefined>(deal.next_contact_on ?? undefined);
  const [memo, setMemo] = useState("");
  const planned = deal.next_contact_on ?? undefined;
  const mine = deal.assigned_to === me.sub;
  const who = deal.assigned_to ? staffName(deal.assigned_to) : "없음";

  const plan = () => {
    if (day && day <= koreaToday()) return toast("내일부터의 날을 골라 주세요", { done: false });
    quick.mutate({
      what: { kind: "next_contact", on: day ?? null },
      said: day ? "다음에 연락할 날을 정했습니다" : "다음에 연락할 날을 지웠습니다",
    });
  };
  const note = () => {
    const words = memo.trim();
    if (!words) return toast("메모를 적어 주세요", { done: false });
    quick.mutate({ what: { kind: "memo" }, said: "메모를 남겼습니다", words }, { onSuccess: () => setMemo("") });
  };

  return (
    <Section title="맡은 사람과 연락">
      <InfoList
        rows={[
          ["맡은 사람", who],
          open && contact.data && ["의뢰한 회원", contact.data.name],
          open && contact.data && ["휴대폰", contact.data.phone],
          open && !acts && ["다음에 연락할 날", planned ? formatDay(planned) : "정하지 않음"],
        ]}
      />
      {open && (
        <Stack row gap="8" wrap>
          {acts && !mine && (
            <ConfirmAction
              main={!deal.assigned_to}
              label={deal.assigned_to ? "넘겨받기" : "내가 맡기"}
              title={deal.assigned_to ? "이 의뢰를 넘겨받을까요?" : "이 의뢰를 맡을까요?"}
              now={[
                ["의뢰", `${SIDE[deal.side]} ${deal.number}`],
                ["지금 맡은 사람", who],
              ]}
              effects={["맡은 사람이 나로 바뀝니다.", "같은 회원의 열린 의뢰도 함께 옮겨집니다."]}
              seen={deal.version}
              onConfirm={() => record(deal, { kind: "assigned" }, "의뢰를 맡았습니다")}
              refusal={dealRefusal}
            />
          )}
          {!contact.data && !deal.must_agree_again && !deal.resting && (
            <Button color="neutral" variant="weak" loading={contact.isPending} onPress={() => contact.mutate()}>
              연락처 보기
            </Button>
          )}
          {acts && (
            <>
              <Button
                color="neutral"
                variant="weak"
                loading={doing("called", true)}
                onPress={() => quick.mutate({ what: { kind: "called", reached: true }, said: "통화한 것을 적었습니다" })}
              >
                통화함
              </Button>
              <Button
                color="neutral"
                variant="weak"
                loading={doing("called", false)}
                onPress={() => quick.mutate({ what: { kind: "called", reached: false }, said: "받지 않은 것을 적었습니다" })}
              >
                안 받음
              </Button>
            </>
          )}
        </Stack>
      )}
      {contact.error && (
        <Text role="alert" typography="body-small" color="danger">
          {dealRefusal(contact.error)}
        </Text>
      )}
      {open && !deal.must_agree_again && !deal.resting && (
        <Text typography="caption" color="tertiary">
          연락처는 볼 때마다 누가 보았는지 기록이 남습니다.
        </Text>
      )}
      {acts && (
        <>
          <Stack row gap="8" wrap align="center">
            <DatePicker label="다음에 연락할 날" value={day} onChange={setDay} />
            {day !== planned && (
              <Button size="s" color="neutral" variant="weak" loading={doing("next_contact")} onPress={plan}>
                {day ? "이 날로 정하기" : "날 지우기"}
              </Button>
            )}
          </Stack>
          <MultilineTextField label="메모" help="의뢰 담당과 관리자만 봅니다" value={memo} onChange={setMemo} />
          <Stack align="start">
            <Button color="neutral" variant="weak" loading={doing("memo")} onPress={note}>
              메모 남기기
            </Button>
          </Stack>
        </>
      )}
      {quick.error && (
        <Text role="alert" typography="body-small" color="danger">
          {dealRefusal(quick.error)}
        </Text>
      )}
    </Section>
  );
}
