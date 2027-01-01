/** @jsxImportSource @perfectory/ui */
"use client";

import { formatDay } from "@perfectory/korean";
import type {
  DealAnswer,
  DealNotice,
  DealRequest,
  DealRequestDetail,
  DealSide,
} from "@perfectory/platform/member";
import {
  Alert,
  Button,
  InfoList,
  List,
  ListRow,
  Panel,
  type PanelProps,
  PanelSection,
  PressCard,
  Stack,
  Stepper,
  Text,
  TextButton,
} from "@perfectory/ui";
import { useRead } from "@perfectory/ui/read";
import type { Route } from "next";
import dynamic from "next/dynamic";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { useAside } from "@/lib/aside";
import {
  dealNoticeQuery,
  dealQuery,
  useAnswerDeal,
  useDealAct,
  useSeeDeal,
} from "@/lib/data/deals";
import type { MyListing } from "@/lib/listings/mutations";
import { useDealPrice } from "@/lib/listings/price";
import { ROUTES } from "@/lib/routes";
import { ReadPanel } from "../frame/read-panel";
import { useWayOut } from "../me/way-out";
import { useDay } from "../notifications/when";
import { Lines, Photo } from "../talks/about";
import { useShortName } from "../talks/who";
import { mapOf } from "./conditions";
import { Got } from "./got";
import { HowToContact } from "./how";
import { Refused } from "./refused";
import { useDealNames, useDealRows, useSold } from "./said";
import { Firm, thenFree, Who } from "./terms";

/** 드물게 묻는 것이라 물을 때 받아요. */
const Again = dynamic(() => import("./agree-again").then((loaded) => loaded.Again), {
  loading: () => null,
});

/** `/me/contact/deal/<번호>`: 의뢰 하나. 어디까지 왔는지, 받은 매물, 의뢰한 내용. */
export function Deal({ id }: { readonly id: string }): React.ReactElement {
  const t = useTranslations("deals.deal");
  const way = useWayOut(undefined, ROUTES.me.deals);
  return (
    <ReadPanel
      title={t("label")}
      way={way}
      read={useRead(dealQuery(id))}
      none={{ title: t("gone"), what: t("goneWhat") }}
    >
      {(deal) => <Open key={id} of={deal} way={way} />}
    </ReadPanel>
  );
}

const STEPS = ["received", "working", "settling", "ended"] as const;
const isOpen = ({ status }: DealRequest) => status === "received" || status === "working";

/** 묻고 있는 것: 그만둘지, 또는 직거래 매물에 어떻게 연락할지. */
type Asking = { readonly stop: true } | { readonly contact: string; readonly entrusted: boolean };

function Open({
  of: { request, note, listings, seen_by },
  way,
}: {
  readonly of: DealRequestDetail;
  readonly way: ReturnType<typeof useWayOut>;
}) {
  const t = useTranslations("deals.deal");
  const router = useRouter();
  const go = (path: string) => router.push(path as Route);
  const { request_id: id, side, status, listing_id } = request;
  const buy = side === "buy";
  const live = status !== "ended";
  const open = isOpen(request);
  const notice = useAside(useRead(dealNoticeQuery()), "firm");
  const act = useDealAct(id);
  const reply = useAnswerDeal(id);
  const sold = useSold(request);
  const [asking, setAsking] = useState<Asking | null>(null);
  useSeeDeal(id, request.new_listings);
  const busy = act.busy || reply.busy;
  const error = reply.error ?? act.error;
  const stop = () => setAsking({ stop: true });
  const askOf = useAsk(request, notice, () => setAsking(null), act, reply.send);
  const steps = live && <Steps of={request} />;
  const form = buy ? ROUTES.me.help : ROUTES.me.agent;

  return (
    <Panel
      label={t("label")}
      title={t(`title.${side}`)}
      {...way}
      ask={asking ? askOf(asking) : undefined}
      note={error ? <Refused of={error} /> : undefined}
      footer={<Foot of={request} form={form} />}
    >
      <PanelSection>
        <Stack gap="16">
          <Head of={request} />
          {listings.length === 0 && steps}
          {live && (
            <Waits
              of={request}
              notice={notice}
              busy={busy}
              onStill={() => act.send("still")}
              onStop={stop}
            />
          )}
        </Stack>
      </PanelSection>
      {buy && live && (
        <Received
          listings={listings}
          open={open}
          busy={busy}
          onAnswer={(listing_id, answer) => reply.send({ listing_id, answer })}
          onHow={(contact, entrusted) => setAsking({ contact, entrusted })}
        />
      )}
      {listings.length > 0 && live && <PanelSection title={t("way")}>{steps}</PanelSection>}
      {!buy && (sold || request.contract) && (
        <Mine
          of={sold}
          contract={request.contract}
          live={live}
          onOpen={() => listing_id && go(ROUTES.me.listing(listing_id))}
        />
      )}
      <Content of={request} note={note} form={form} />
      {live && <Sees by={seen_by} />}
      {notice && (
        <PanelSection>
          <Firm of={notice.brokerage} />
        </PanelSection>
      )}
      {live && <Ways side={side} onStop={stop} />}
    </Panel>
  );
}

/** 의뢰한 내용. 아직 고칠 수 있으면 고치는 글 단추와 함께예요. */
function Content({
  of: request,
  note,
  form,
}: {
  readonly of: DealRequest;
  readonly note: DealRequestDetail["note"];
  readonly form: string;
}) {
  const t = useTranslations("deals.deal");
  const router = useRouter();
  const edit = () => router.push(`${form}?edit=${request.request_id}` as Route);
  return (
    <PanelSection
      title={t("content")}
      side={
        isOpen(request) && (
          <TextButton size="caption" color="neutral" onPress={edit}>
            {t("edit")}
          </TextButton>
        )
      }
    >
      <InfoList look="lines" rows={useDealRows(request, note)} />
    </PanelSection>
  );
}

/** 의뢰를 하나 더 하거나 그만둬요. */
function Ways({ side, onStop }: { readonly side: DealSide; readonly onStop: () => void }) {
  const t = useTranslations("deals.deal");
  const router = useRouter();
  return (
    <PanelSection>
      <List>
        {side === "buy" && (
          <ListRow
            icon="plus"
            title={t("more")}
            note={t("moreNote")}
            onPress={() => router.push(`${ROUTES.me.help}?more` as Route)}
          />
        )}
        <ListRow danger icon="close" title={t(`stop.${side}`)} onPress={onStop} />
      </List>
    </PanelSection>
  );
}

/** 아래에 늘 있는 단추: 담당자와 이야기하기, 끝난 뒤에는 다시 의뢰하기. */
function Foot({ of: request, form }: { readonly of: DealRequest; readonly form: string }) {
  const t = useTranslations("deals.deal");
  const router = useRouter();
  const go = (path: string) => () => router.push(path as Route);
  const { request_id: id, side, status, conditions, conversation_id } = request;
  if (status === "ended") {
    return (
      <Button block size="l" onPress={go(`${form}?like=${id}`)}>
        {t(`retry.${side}`)}
      </Button>
    );
  }
  return (
    <>
      {side === "buy" && isOpen(request) && (
        <Button size="l" color="neutral" variant="weak" onPress={go(mapOf(conditions))}>
          {t("map")}
        </Button>
      )}
      <Button block size="l" onPress={go(ROUTES.me.talk(conversation_id))}>
        {t("talk")}
      </Button>
    </>
  );
}

/** 담당자가 보낸 매물들과, 스스로 맡긴 매물. */
function Received({
  listings,
  open,
  busy,
  onAnswer,
  onHow,
}: {
  readonly listings: DealRequestDetail["listings"];
  readonly open: boolean;
  readonly busy: boolean;
  readonly onAnswer: (listing: string, answer: DealAnswer) => void;
  /** 직거래 매물에 어떻게 연락할지 물어요. `entrusted` 는 이미 중개를 맡긴 매물이에요. */
  readonly onHow: (listing: string, entrusted: boolean) => void;
}) {
  const t = useTranslations("deals.deal.got");
  const router = useRouter();
  const shown = listings.filter(({ card }) => card).length;
  return (
    <PanelSection title={t("title", { count: shown })}>
      {listings.length > 0 ? (
        <Stack gap="24">
          {listings.map((each) => {
            const { listing_id: id, direct_only, answer } = each;
            return (
              <Got
                key={id}
                of={each}
                open={open}
                busy={busy}
                onAnswer={(to) => onAnswer(id, to)}
                onContact={() =>
                  direct_only
                    ? router.push(ROUTES.me.newTalk(id) as Route)
                    : onHow(id, answer === "broker")
                }
              />
            );
          })}
        </Stack>
      ) : (
        <Text as="p" typography="body-small" color="tertiary">
          {t("none")}
        </Text>
      )}
    </PanelSection>
  );
}

/** 의뢰의 이름, 지금 상태, 다음에 일어날 일. */
function Head({ of: request }: { readonly of: DealRequest }) {
  const t = useTranslations("deals");
  const name = useDealNames([request])(request);
  const { side, status, end_reason: why } = request;
  return (
    <Stack gap="4">
      <Text typography="body-small" color="secondary">
        {name}
      </Text>
      <Text as="h2" typography="title">
        {t(`status.${side}.${status}.title`)}
      </Text>
      <Text as="p" typography="body-small" color="tertiary">
        {[why && t(`ended.${why}`), t(`status.${side}.${status}.what`)].filter(Boolean).join(" ")}
      </Text>
    </Stack>
  );
}

function Steps({ of: { side, status, created_at } }: { readonly of: DealRequest }) {
  const t = useTranslations("deals.deal.step");
  const day = useDay();
  const working = side === "buy" ? "workingBuy" : "workingSell";
  return (
    <Stepper
      current={STEPS.indexOf(status)}
      steps={STEPS.map((step) => ({
        title: t(step === "working" ? working : step),
        ...(step === "received" && { note: t("day", { day: day(created_at, Date.now()) }) }),
      }))}
    />
  );
}

/** 회원의 답을 기다리는 것: 다시 동의하기, 또는 아직 찾고 있는지. */
function Waits({
  of: { request_id, side, must_agree_again: again, resting, asked_at },
  notice,
  busy,
  onStill,
  onStop,
}: {
  readonly of: DealRequest;
  readonly notice: DealNotice | null | undefined;
  readonly busy: boolean;
  readonly onStill: () => void;
  readonly onStop: () => void;
}) {
  const t = useTranslations("deals.deal");
  if (again)
    return notice ? <Again id={request_id} side={side} why={again} notice={notice} /> : null;
  if (!resting && !asked_at) return null;
  return (
    <Stack gap="8">
      <Alert color="yellow" icon="bell" title={t("still.title")}>
        {t(resting ? "still.resting" : "still.what")}
      </Alert>
      <Stack row gap="8">
        <Button loading={busy} onPress={onStill}>
          {t("still.yes")}
        </Button>
        <Button color="neutral" variant="weak" onPress={onStop}>
          {t("stop.buy")}
        </Button>
      </Stack>
    </Stack>
  );
}

/** 맡긴 내 매물과 중개 계약의 기간. 고치던 것이 남아 담당자가 아직 맡을 수 없으면 무엇을 하면 되는지 말해요. */
function Mine({
  of: held,
  contract,
  live,
  onOpen,
}: {
  readonly of: MyListing | undefined;
  readonly contract: DealRequest["contract"];
  readonly live: boolean;
  readonly onOpen: () => void;
}) {
  const t = useTranslations("deals.deal.mine");
  const shortName = useShortName();
  const priceOf = useDealPrice();
  const what =
    held && shortName({ address: held.address, category: held.listing.category ?? null });
  const left = live && !contract && held ? held.state.revision : "none";
  return (
    <PanelSection title={t("title")}>
      <Stack gap="24">
        {left !== "none" && (
          <Alert color="yellow" icon="bell">
            {t(`left.${left}`)}
          </Alert>
        )}
        {held && what !== undefined && (
          <PressCard flat label={what} onPress={onOpen}>
            <Lines
              small={what}
              big={priceOf(held.listing)}
              photo={<Photo of={{ photo: held.listing.photos?.[0] ?? null }} />}
            />
          </PressCard>
        )}
      </Stack>
      {contract && (
        <InfoList
          look="lines"
          rows={[
            [
              t("contract"),
              t("span", { from: formatDay(contract.starts_on), to: formatDay(contract.ends_on) }),
            ],
            [t("after"), t("afterWhat")],
          ]}
        />
      )}
    </PanelSection>
  );
}

function Sees({ by }: { readonly by: DealRequestDetail["seen_by"] }) {
  const t = useTranslations("deals.who");
  return (
    <PanelSection title={t("title")}>
      <Who of={by} />
    </PanelSection>
  );
}

/** 판이 아래에서 묻는 두 가지. */
function useAsk(
  { side, contract }: DealRequest,
  notice: DealNotice | null | undefined,
  onClose: () => void,
  act: ReturnType<typeof useDealAct>,
  reply: ReturnType<typeof useAnswerDeal>["send"],
): (asking: Asking) => PanelProps["ask"] {
  const t = useTranslations("deals.deal");
  const how = useTranslations("deals.how");
  const router = useRouter();
  const what = side === "buy" ? "whatBuy" : contract ? "whatContract" : "whatSell";
  return (asking) => {
    if ("stop" in asking) {
      return {
        title: t(side === "buy" ? "stop.askBuy" : "stop.askSell"),
        description: t(`stop.${what}`),
        onClose,
        children: (
          <Stack gap="8">
            <Button
              block
              size="l"
              loading={act.busy}
              onPress={() => act.send("end", { done: onClose, refused: onClose })}
            >
              {t(`stop.${side}`)}
            </Button>
            <Button block size="l" color="neutral" variant="weak" onPress={onClose}>
              {t("stop.keep")}
            </Button>
          </Stack>
        ),
      };
    }
    const { contact: listing_id, entrusted } = asking;
    return {
      title: how("title"),
      ...(entrusted && { description: thenFree(t("got.stopFirst"), notice?.words) }),
      onClose,
      children: (
        <HowToContact
          fees={notice?.words ?? null}
          directOnly={false}
          onTalk={() => router.push(ROUTES.me.newTalk(listing_id) as Route)}
          onEntrust={() => {
            if (notice) {
              reply({ listing_id, answer: "broker", notice_version: notice.version });
            }
            onClose();
          }}
        />
      ),
    };
  };
}
