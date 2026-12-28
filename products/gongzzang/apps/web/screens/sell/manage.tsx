/** @jsxImportSource @perfectory/ui */
"use client";

import type { Removal } from "@perfectory/platform/listing";
import {
  Alert,
  Button,
  List,
  ListRow,
  type ListRowProps,
  Panel,
  type PanelProps,
  PanelSection,
  Stack,
  Text,
} from "@perfectory/ui";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { formatDay } from "@/lib/data/business";
import { firstLacking, type Step } from "@/lib/listings/answers";
import type { MemberAction, MyListing } from "@/lib/listings/mutations";
import { kindOf } from "@/lib/listings/platform";
import { useListingPrice } from "@/lib/listings/price";
import { reportedAs } from "@/lib/listings/report";
import { type Answers, answersOf } from "@/lib/listings/schema";
import { ROUTES } from "@/lib/routes";
import { Split } from "@/parts/card";
import { OwnThumb } from "@/parts/photos";
import { townOf } from "../find/listing-card";
import { Inquiry } from "../inquiry";
import { useBusiness } from "../me/use-business";
import { useWayOut } from "../me/way-out";
import { Answered } from "./answered";
import { CoBrokerage, Entrust, StillOffered, useDealOf } from "./brokered";
import { usePeople } from "./in-charge";
import {
  canChange,
  landWaitOf,
  mainOf,
  mendsOf,
  needsLand,
  nextOf,
  othersOf,
  STANDING_COLORS,
  standingOf,
  type Taking,
} from "./standing";
import { photosOf, useAct } from "./use-act";

/** 매물 하나. 맡긴 동안이나 중개보조원에게는 읽기만 하는 판이에요. */
export const Manage = ({ held }: { readonly held: MyListing }): React.ReactElement =>
  held.state.can_edit ? <Change held={held} /> : <Look held={held} />;

/** 고칠 수 없는 매물: 지금 모습과, 맡긴 매물이면 그 의뢰로 가는 길. */
function Look({ held }: { readonly held: MyListing }) {
  const t = useTranslations("sell");
  const router = useRouter();
  const way = useWayOut(undefined, ROUTES.me.listings);
  const { listing, state } = held;
  const { listing_id: id } = listing;
  const deal = useDealOf(id, state.contract !== null);
  const go = (to: string) => () => router.push(to as Route);
  const shown = state.publication === "published" && !state.hidden;
  return (
    <Panel
      title={t(state.contract ? "manage.held.title" : "manage.look")}
      {...way}
      footer={
        (shown || deal) && (
          <>
            {shown && (
              <Button
                block={!deal}
                size="l"
                color="neutral"
                variant="weak"
                onPress={go(ROUTES.listings.detail(id))}
              >
                {t("act.see")}
              </Button>
            )}
            {deal && (
              <Button block size="l" onPress={go(ROUTES.me.deal(deal.request_id))}>
                {t("manage.held.deal")}
              </Button>
            )}
          </>
        )
      }
    >
      <PanelSection>
        <Stack gap="16">
          <Head held={held} />
          {state.removed && <Removed held={held} of={state.removed} />}
        </Stack>
      </PanelSection>
      <By held={held} />
      <PanelSection>
        <Answered answers={answersOf(listing, photosOf(held))} />
      </PanelSection>
    </Panel>
  );
}

/** 매물 하나를 고치고, 올리고, 내려요. 줄을 누르면 그 물음을 고쳐요. */
function Change({ held }: { readonly held: MyListing }) {
  const t = useTranslations("sell");
  const router = useRouter();
  const way = useWayOut(undefined, ROUTES.me.listings);
  const act = useAct(held);
  const askOf = useAsk(nextOf(held) === "submit");
  const [asking, setAsking] = useState<Taking>();
  const { listing_id: id } = held.listing;
  const { revision } = held.state;
  const answers = answersOf(held.listing, photosOf(held));
  const go = (to: string) => router.push(to as Route);

  /** 직원에게 보내거나 바로 올려요. 빠진 답이 있으면 그 물음부터예요. */
  const send = (again: boolean) => {
    const lacking = firstLacking(answers);
    if (lacking) return go(ROUTES.me.listingEdit(id, lacking));
    act.mutate({ to: { step: nextOf(held) }, again });
  };
  const see = () => go(ROUTES.listings.detail(id));
  const press = {
    submit: () => go(ROUTES.me.listingPapers(id)),
    submitAgain: () => send(revision === "rejected"),
    publish: () => send(revision === "rejected"),
    again: () => send(true),
    see,
  };
  const main = mainOf(held);
  const { side, rows } = othersOf(held);
  // 고치라고 짚은 서류의 줄은 고칠 곳에 있어요.
  const papers = main === "submitAgain" && !mendsOf(held).papers;
  return (
    <Panel
      title={t(titleOf(held))}
      {...way}
      ask={
        asking &&
        askOf(asking, (to) => {
          setAsking(undefined);
          if (to) act.mutate({ to });
        })
      }
      footer={
        (side || main) && (
          <>
            {side && (
              <Button
                block={!main}
                size="l"
                color="neutral"
                variant="weak"
                loading={act.isPending && !main}
                onPress={() => setAsking(side)}
              >
                {t(`act.${side}`)}
              </Button>
            )}
            {main && (
              <Button
                block
                size="l"
                variant={main === "see" ? "weak" : "fill"}
                loading={act.isPending}
                onPress={press[main]}
              >
                {t(`act.${main}`)}
              </Button>
            )}
          </>
        )
      }
    >
      <PanelSection>
        <Stack gap="16">
          <Head held={held} />
          <Notes held={held} />
        </Stack>
      </PanelSection>
      <StillOffered held={held} onNo={() => setAsking("close")} />
      <By held={held} />
      <CoBrokerage held={held} />
      <Rows held={held} answers={answers} />
      <Entrust held={held} />
      {(rows.length > 0 || papers) && (
        <PanelSection>
          <List>
            {papers && <PapersRow id={id} />}
            {rows.map((row) => (
              <ListRow
                key={row}
                title={t(`act.${row}`)}
                onPress={row === "see" ? see : () => setAsking(row)}
              />
            ))}
          </List>
        </PanelSection>
      )}
    </Panel>
  );
}

/** 답마다 한 줄. 직원이 짚은 곳이 있으면 그것부터, 나머지는 고치지 않아도 된다고 말해요. */
function Rows({ held, answers }: { readonly held: MyListing; readonly answers: Answers }) {
  const t = useTranslations("sell.manage");
  const router = useRouter();
  const { count, steps, papers } = mendsOf(held);
  const { listing_id: id } = held.listing;
  const here = { label: t("mendHere"), color: "red" } as const;
  const onGo = canChange(held) && {
    onGo: (step: Step) => router.push(ROUTES.me.listingEdit(id, step) as Route),
  };
  const rest = (
    <Answered
      answers={answers}
      marks={marksOf(held, t("recheck"), t("scopeUnsaid"))}
      only={(step) => !steps.includes(step)}
      {...onGo}
    />
  );
  if (count === 0) return <PanelSection>{rest}</PanelSection>;
  return (
    <>
      <PanelSection title={t("mend", { count })}>
        {steps.length > 0 && (
          <Answered
            answers={answers}
            marks={Object.fromEntries(steps.map((step) => [step, here]))}
            only={(step) => steps.includes(step)}
            {...onGo}
          />
        )}
        {papers && (
          <List>
            <PapersRow id={id} mark={here} />
          </List>
        )}
      </PanelSection>
      <PanelSection
        title={t("rest")}
        side={
          <Text typography="caption" color="tertiary">
            {t("restWhat")}
          </Text>
        }
      >
        {rest}
      </PanelSection>
    </>
  );
}

/** 소유 확인 서류를 다시 내러 가요. */
function PapersRow({ id, mark }: { readonly id: string; readonly mark?: ListRowProps["mark"] }) {
  const t = useTranslations("sell.manage");
  const router = useRouter();
  return (
    <ListRow
      icon="document"
      title={t("papers")}
      note={t("papersWhat")}
      onPress={() => router.push(ROUTES.me.listingPapers(id) as Route)}
      {...(mark && { mark })}
    />
  );
}

/** 이 매물을 맡은 사람. 대표가 누르면 다른 사람에게 맡겨요. */
function By({ held }: { readonly held: MyListing }) {
  const t = useTranslations("sell.manage");
  const router = useRouter();
  const { organization_id, owner_member_id } = held.state;
  const { memberships } = useBusiness();
  const mine = memberships.find(({ organization: of }) => of.organization_id === organization_id);
  const person = usePeople(mine ? [mine.organization] : []).get(owner_member_id ?? "");
  if (!person) return null;
  return (
    <PanelSection>
      <List>
        <ListRow
          name={t("by")}
          title={person.called}
          note={person.does}
          {...(mine?.role === "representative" && {
            onPress: () => router.push(ROUTES.me.listingHandOver(held.listing.listing_id) as Route),
          })}
        />
      </List>
    </PanelSection>
  );
}

const titleOf = (held: MyListing) =>
  standingOf(held.state) === "fix"
    ? "manage.fix"
    : canChange(held)
      ? "manage.title"
      : "manage.look";

/** 보이는 직거래 매물은 자리를 바꾸면 직원이 다시 확인해요. */
const isRechecked = (held: MyListing) =>
  held.state.publication === "published" && nextOf(held) === "submit";

/** 고치기 전에 알 것: 보이는 직거래 매물의 자리를 바꾸면 다시 확인받고, 옛 매물은 무엇을 내놓는지 아직 없어요. */
function marksOf(
  held: MyListing,
  recheck: string,
  unsaid: string,
): Partial<Record<Step, ListRowProps["mark"]>> {
  if (!canChange(held)) return {};
  const again = { label: recheck, color: "yellow" } as const;
  return {
    ...(isRechecked(held) && { address: again, scope: again, part: again }),
    ...(held.listing.category !== "land" &&
      !held.listing.scope && { scope: { label: unsaid, color: "red" } }),
  };
}

/** 되돌리거나 내리기 전에 한 번 더 묻는 말. 그대로 두면 아무것도 하지 않아요. */
function useAsk(direct: boolean) {
  const t = useTranslations("sell");
  return (taking: Taking, answer: (to?: MemberAction) => void): PanelProps["ask"] => {
    const yes = (name: string, to: MemberAction, weak = false) => (
      <Button block size="l" variant={weak ? "weak" : "fill"} onPress={() => answer(to)}>
        {name}
      </Button>
    );
    return {
      title: t(`ask.${taking}.title`),
      description: t(taking === "close" && !direct ? "ask.close.whatOffice" : `ask.${taking}.what`),
      onClose: () => answer(),
      children: (
        <Stack gap="8">
          {taking === "close" ? (
            <>
              {yes(t("ask.close.sold"), { step: "close", reason: "sold" })}
              {yes(t("ask.close.withdrawn"), { step: "close", reason: "withdrawn" }, true)}
            </>
          ) : (
            yes(t(`ask.${taking}.yes`), { step: taking === "withdraw" ? "withdraw" : "discard" })
          )}
          <Button block size="l" color="neutral" variant="weak" onPress={() => answer()}>
            {t("ask.stay")}
          </Button>
        </Stack>
      ),
    };
  };
}

/** 직원이 돌려보낸 이유와, 안 보이거나 내려간 이유. */
function Notes({ held }: { readonly held: MyListing }) {
  const t = useTranslations("sell.manage");
  const {
    publication,
    revision,
    hidden,
    closed_reason: closed,
    rejection_reason: why,
    removed,
  } = held.state;
  const at = standingOf(held.state);
  const notes = [
    hidden && t(`hidden.${hidden}`),
    closed && !removed && at === "down" && t(`closed.${closed}`),
    publication === "published" &&
      revision !== "none" &&
      t(`beside.${at === "fix" ? "rejected" : revision}`),
  ].filter((note) => typeof note === "string");
  return (
    <>
      {at === "fix" && why && (
        <Alert color="red" icon="warning" title={t("why")}>
          {why}
        </Alert>
      )}
      {removed && <Removed held={held} of={removed} />}
      {held.land_ended && !removed && <LandEnded held={held} />}
      {notes.map((note) => (
        <Alert key={note}>{note}</Alert>
      ))}
    </>
  );
}

/** 나뉘거나 합쳐져 지번이 없어진 땅: 저절로 바꾸지 않으니 주인이 다시 골라요. */
function LandEnded({ held }: { readonly held: MyListing }) {
  const t = useTranslations("sell.landEnded");
  const router = useRouter();
  const to = ROUTES.me.listingEdit(held.listing.listing_id, "address");
  const wait = landWaitOf(held);
  if (!needsLand(held)) {
    return (
      <Alert color="yellow" title={t("title")}>
        {wait && t(`wait.${wait}`)}
      </Alert>
    );
  }
  return (
    <Stack gap="8" align="start">
      <Alert color="red" icon="warning" title={t("title")}>
        {t(isRechecked(held) ? "whatRecheck" : "what")}
      </Alert>
      <Button onPress={() => router.push(to as Route)}>{t("go")}</Button>
    </Stack>
  );
}

/** 직원이 내린 매물: 무엇 때문인지와, 잘못 내렸으면 말할 곳. */
function Removed({
  held: { listing, address },
  of,
}: {
  readonly held: MyListing;
  readonly of: Removal;
}) {
  const t = useTranslations("sell.manage");
  const why = reportedAs([of.report_reason]);
  // 주소만으로는 같은 자리의 다른 매물과 헷갈려서 번호도 함께 보내요.
  const which = [address, `(${listing.listing_id})`].filter(Boolean).join(" ");
  return (
    <Stack gap="8">
      <Alert color="red" icon="warning" title={t(`removed.${of.by_report ? "report" : "staff"}`)}>
        {of.reason ?? (why ? t("removed.reportWhat", { reason: why }) : t("closed.reported"))}
      </Alert>
      <Stack row>
        <Inquiry subject={t("removed.subject", { which })}>{t("removed.object")}</Inquiry>
      </Stack>
    </Stack>
  );
}

/** 지금 어디에 있는지, 값, 그리고 무엇을 하면 되는지. */
function Head({ held }: { readonly held: MyListing }) {
  const t = useTranslations("sell");
  const words = useTranslations("listings.values");
  const priceOf = useListingPrice();
  const wait = useTranslations("find.card");
  const { listing, state, address } = held;
  const at = standingOf(state);
  const [photo] = photosOf(held);
  const { contract } = state;
  const straight = at === "shown" && state.revision === "none" && state.can_edit;
  return (
    <Stack row gap="12" align="start">
      <Stack gap="4" grow>
        <Text typography="caption" color={STANDING_COLORS[at]} strong>
          {contract
            ? t("manage.held.status", {
                starts: formatDay(contract.starts_on),
                ends: formatDay(contract.ends_on),
              })
            : t(`standing.${at}`)}
        </Text>
        <Text as="h3" typography="title-small">
          {`${words(`DealType.${listing.deal_type}`)} ${priceOf(listing)}`}
        </Text>
        <Text typography="caption" color="tertiary">
          <Split
            items={[words(kindOf(listing)), address ? townOf(address) : wait("addressWait")]}
          />
        </Text>
        {contract && (
          <Text typography="caption" color="tertiary">
            {t("manage.held.what")}
          </Text>
        )}
        {(straight || at === "down" || at === "draft") &&
          state.can_edit &&
          state.closed_reason !== "reported" && (
            <Text typography="caption" color="tertiary">
              {t(`manage.how.${straight ? "shown" : at}`)}
            </Text>
          )}
      </Stack>
      {photo && <OwnThumb src={photo.src} />}
    </Stack>
  );
}
