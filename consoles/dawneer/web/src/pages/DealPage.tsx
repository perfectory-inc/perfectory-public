/** @jsxImportSource @perfectory/ui */
import { formatDay, formatTime, koreaToday } from "@perfectory/korean";
import {
  Alert,
  Badge,
  Button,
  DatePicker,
  Grid,
  InfoList,
  List,
  ListRow,
  MultilineTextField,
  Result,
  Stack,
  Table,
  Text,
  TextButton,
  toast,
} from "@perfectory/ui";
import { useMutation } from "@tanstack/react-query";
import { useState } from "react";

import { ApiError, type DawneerClient, type Deal, type DealCard, type DealWork, type SessionInfo } from "../api/client";
import { ConfirmAction } from "../components/ConfirmAction";
import {
  ANSWER,
  cardSize,
  cardTitle,
  DIRECT_ONLY,
  dealRefusal,
  dealStatus,
  END_REASON,
  HANDLED_BY,
  listingIn,
  NOT_SHOWN,
  offers,
  onHold,
  PURPOSE,
  runs,
  SIDE,
  stepText,
  wanted,
} from "../lib/deals";
import { useRegionNames } from "../lib/regions";
import { type StaffNameOf, useStaffNames } from "../lib/staffNames";
import { type RecordWork, useDeal } from "../lib/useDeal";
import { Failed } from "../parts/Failed";
import { DealContract, Listed } from "./DealContract";
import { Section } from "./Section";
import { Talk } from "./Talk";

/** What each part of the screen is given: the request, whether this person acts on it, and how. */
type Part = { deal: Deal; acts: boolean; record: RecordWork; me: SessionInfo };

/** One request: what is known on the left, what to do on the right. */
export function DealPage({ client, requestId, me }: { client: DawneerClient; requestId: string; me: SessionInfo }) {
  const { deal: read, acts, record, entrust } = useDeal(client, requestId, me);
  const staffName = useStaffNames(client, [
    read.data?.assigned_to,
    ...(read.data?.steps ?? []).flatMap((step) => [step.actor, (step.detail as { to?: string }).to]),
  ]);
  if (read.data === undefined)
    return read.isError ? (
      <Failed title="의뢰를 불러오지 못했습니다" why={dealRefusal(read.error)} query={read} />
    ) : (
      <Result title="불러오는 중입니다" />
    );
  const deal = read.data;
  const part = { deal, acts, record, me };
  const [status, color] = dealStatus(deal);
  return (
    <Stack as="section" gap="16">
      <Text typography="body-small">
        <TextButton href="#/deals" back color="neutral">
          의뢰
        </TextButton>
      </Text>
      <Stack row between align="end" gap="16" wrap>
        <Stack gap="4">
          <Stack row gap="8" align="center" wrap>
            <Text as="h1" typography="title">
              {`${SIDE[deal.side]} 의뢰 ${deal.number}`}
            </Text>
            <Badge color={color}>{status}</Badge>
            {deal.suspended && <Badge color="red">정지된 회원</Badge>}
          </Stack>
          <Text as="p" typography="body-small" color="tertiary">
            {[
              PURPOSE[deal.purpose],
              `${formatDay(deal.created_at)} 의뢰`,
              deal.ended_at && `${formatDay(deal.ended_at)} 끝남`,
              deal.end_reason && END_REASON[deal.end_reason],
            ]
              .filter(Boolean)
              .join(" · ")}
          </Text>
        </Stack>
        {deal.other_requests.length > 0 && (
          <Stack row gap="8" wrap>
            <Text typography="body-small" color="tertiary">
              같은 회원의 다른 의뢰
            </Text>
            {deal.other_requests.map(({ request_id, number }) => (
              <Text key={request_id} typography="body-small">
                <TextButton href={`#/deals/${request_id}`}>{number}</TextButton>
              </Text>
            ))}
          </Stack>
        )}
      </Stack>
      {deal.status !== "ended" && !acts && (
        <Alert color="blue">맡기, 매물 보내기, 끝내기는 의뢰 담당만 할 수 있습니다. 관리자는 의뢰와 연락처를 볼 수 있습니다.</Alert>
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
              <Conditions client={client} deal={deal} />
              <Sent client={client} {...part} />
            </>
          ) : (
            <Offer {...part} />
          )}
          <Steps deal={deal} staffName={staffName} />
        </Stack>
        <Stack gap="16">
          <Contact client={client} staffName={staffName} {...part} />
          <Talk client={client} id={deal.conversation_id} title="회원과의 대화" who="의뢰한 회원" acts={acts} />
          {acts && <DealContract deal={deal} record={record} entrust={entrust} />}
        </Stack>
      </Grid>
    </Stack>
  );
}

function Conditions({ client, deal: { conditions, purpose, note } }: { client: DawneerClient; deal: Deal }) {
  const { regions } = conditions;
  const nameOf = useRegionNames(client, regions);
  const { categories, price, land, building } = wanted(conditions);
  const names = regions.map(nameOf);
  return (
    <Section title="조건">
      <InfoList
        rows={[
          ["쓸 일", PURPOSE[purpose]],
          [
            "지역",
            regions.length === 0 ? "어디든" : names.includes(undefined) ? "이름을 불러오는 중입니다" : names.join(", "),
          ],
          ["종류", categories],
          ["매매가", price ?? "정하지 않음"],
          land !== undefined && ["토지 면적", land],
          building !== undefined && ["건물 면적", building],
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
          listing_id !== null && ["매물", <Shown key="listing" id={listing_id} card={listing} me={me} edits={acts && contract !== null} />],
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

/** A listing as staff may know it: its page on the member site, its price and size, and where the brokerage edits one it holds. */
function Shown({ id, card, me, edits }: { id: string; card: DealCard | null; me: SessionInfo; edits?: boolean }) {
  if (!card) return <Text color="tertiary">{NOT_SHOWN}</Text>;
  return (
    <Stack gap="4" align="start">
      <TextButton href={`${me.gongzzang}/listings/${id}`} newWindow>
        {cardTitle(card)}
      </TextButton>
      <Text typography="caption" color="tertiary">
        {cardSize(card)}
      </Text>
      {edits && (
        <Text typography="caption">
          <TextButton href={`${me.gongzzang}/listings/${id}/edit`} newWindow>
            공짱에서 고치기
          </TextButton>
        </Text>
      )}
    </Stack>
  );
}

function Sent({ client, deal, acts, record, me }: Part & { client: DawneerClient }) {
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
              <Seller client={client} requestId={deal.request_id} listingId={listing_id} acts={acts} />
            ))
          }
          columns={[
            {
              title: "매물",
              rowHeader: true,
              wide: true,
              cell: ({ card, listing_id }) => <Shown id={listing_id} card={card} me={me} />,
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
                    title="보낸 매물을 거둡니까?"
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
              window.location.hash = `/deals/${deal.request_id}/send`;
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
  client,
  requestId,
  listingId,
  acts,
}: {
  client: DawneerClient;
  requestId: string;
  listingId: string;
  acts: boolean;
}) {
  // Kept by this screen alone: gone when it closes.
  const contact = useMutation({ mutationFn: () => client.sellerContact(requestId, listingId), gcTime: 0 });
  const refused = contact.error instanceof ApiError ? contact.error.reason : undefined;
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
            title="매도자에게 글을 보냅니까?"
            effects={[
              "매도자에게 중개법인의 이름으로 글이 갑니다.",
              "이미 나누던 대화가 있으면 거기에 이어집니다.",
              "매수자는 이 대화를 볼 수 없습니다.",
            ]}
            memo="보낼 글"
            memoMax={5000}
            onConfirm={async (text) => {
              const { conversation_id } = await client.writeToSeller(requestId, listingId, text);
              window.location.hash = `/talks/${conversation_id}`;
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

function Steps({ deal, staffName }: { deal: Deal; staffName: StaffNameOf }) {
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

function Contact({ client, deal, acts, record, me, staffName }: Part & { client: DawneerClient; staffName: StaffNameOf }) {
  const open = deal.status !== "ended";
  // Kept by this screen alone: gone when it closes.
  const contact = useMutation({ mutationFn: () => client.dealContact(deal.request_id), gcTime: 0 });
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
              title={deal.assigned_to ? "이 의뢰를 넘겨받습니까?" : "이 의뢰를 맡습니까?"}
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
          {!contact.data && !deal.must_agree_again && (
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
      {open && !deal.must_agree_again && (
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
