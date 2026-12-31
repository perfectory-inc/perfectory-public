/** @jsxImportSource @perfectory/ui */
"use client";

import {
  handOverListingsMutation,
  listingsInChargeOptions,
} from "@perfectory/platform/listing/query";
import type { Organization } from "@perfectory/platform/member";
import {
  Alert,
  Button,
  Form,
  Panel,
  PanelSection,
  RadioCards,
  Result,
  Stack,
  Text,
  toast,
} from "@perfectory/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useState } from "react";
import { refusalDetail } from "@/lib/api/refusal";
import { colleaguesQuery, organizationName } from "@/lib/data/business";
import sellHandOverWords from "@/lib/i18n/messages/sell-hand-over.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { MY_LISTINGS_KEY, type MyListing, newestListingKey } from "@/lib/listings/mutations";
import { ROUTES } from "@/lib/routes";
import { Split } from "@/parts/card";
import { OwnThumb } from "@/parts/photos";
import { WaitingPanel, waitOn } from "../frame/waiting-panel";
import { useBusiness } from "../me/use-business";
import { useWayOut } from "../me/way-out";
import { type InCharge, usePeople, useRepresented } from "./in-charge";
import { isOf, Pick, useEveryListing, useLine } from "./pick";
import { photosOf } from "./use-act";

const useTranslations = translationsFrom(sellHandOverWords);

/**
 * 담당자 바꾸기. 대표가 매물 하나(`held`)나 여럿을 같은 사무소나 사업자의 다른 사람에게 맡겨요. 새 소식은 그때부터 그
 * 사람에게 가요.
 */
export function HandOver({ held }: { readonly held?: MyListing }): React.ReactElement {
  const t = useTranslations("sell.handOver");
  const way = useWay(held);
  const business = useBusiness();
  const mine = useRepresented();
  const [picked, setPicked] = useState<string>();
  const at = (of?: string | null) => mine.find(({ organization_id }) => organization_id === of);
  const now = held ? at(held.state.organization_id) : (at(picked) ?? mine[0]);
  const people = useQuery({
    ...colleaguesQuery(now?.organization_id ?? ""),
    enabled: now !== undefined,
  });
  if (!now) {
    const none = { title: t("notMine"), what: t("notMineWhat") };
    return <WaitingPanel title={t("title")} way={way} read={business} none={none} />;
  }
  if (!people.data) return <WaitingPanel title={t("title")} way={way} read={waitOn(people)} />;
  return (
    <Handing
      key={now.organization_id}
      of={now}
      {...(held && { held })}
      {...(!held && mine.length > 1 && { among: mine, onAmong: setPicked })}
    />
  );
}

/** 하나를 바꾸러 왔으면 그 매물로 돌아가요. */
const useWay = (held?: MyListing) =>
  useWayOut(held && ROUTES.me.listing(held.listing.listing_id), ROUTES.me.listings);

/** 끝난 매물에는 맡을 일이 없어요. */
const isOpen = ({ state }: MyListing) =>
  !(state.publication === "closed" && state.revision === "none");

function Handing({
  of,
  held,
  among,
  onAmong,
}: {
  readonly of: Organization;
  readonly held?: MyListing;
  /** 내가 대표인 곳이 여럿이면 어디의 매물인지부터 골라요. */
  readonly among?: readonly Organization[];
  readonly onAmong?: (id: string) => void;
}) {
  const t = useTranslations("sell.handOver");
  const router = useRouter();
  const queryClient = useQueryClient();
  const way = useWay(held);
  const { organization_id, kind } = of;
  const path = { organization_id };
  const people = [...usePeople([of]).values()].filter(({ role }) => role !== "assistant");
  const noteOf = useNote(organization_id);
  const open = useEveryListing(organization_id, "office", isOpen, !held);
  const [ids, setIds] = useState<ReadonlySet<string>>(new Set());
  const [to, setTo] = useState<string>();
  const [pressed, setPressed] = useState(false);

  const picked = held ? [held] : open.listings.filter(({ listing }) => ids.has(listing.listing_id));
  // 고른 매물을 이미 모두 맡은 사람에게는 넘길 것이 없어요.
  const takers = people.filter(
    ({ member_id }) => picked.length === 0 || !picked.every(isOf(member_id)),
  );
  const taker = takers.find(({ member_id }) => member_id === to);
  const moving = taker ? picked.filter((each) => !isOf(taker.member_id)(each)) : picked;

  const give = useMutation({
    ...handOverListingsMutation(),
    onSuccess: ({ count }) => {
      const name = taker?.called ?? "";
      toast(held ? t("doneOne", { name }) : t("done", { count, name }));
      router.push(
        (held ? ROUTES.me.listing(held.listing.listing_id) : ROUTES.me.listings) as Route,
      );
    },
    onSettled: () =>
      Promise.all([
        queryClient.invalidateQueries({ queryKey: MY_LISTINGS_KEY }),
        queryClient.invalidateQueries({ queryKey: listingsInChargeOptions({ path }).queryKey }),
        ...moving.map(({ listing }) =>
          queryClient.invalidateQueries({ queryKey: newestListingKey(listing.listing_id) }),
        ),
      ]),
  });

  if (people.length < 2) return <Alone of={of} way={way} />;
  return (
    <Form
      onSubmit={() => {
        setPressed(true);
        if (!taker || moving.length === 0) return;
        const listing_ids = moving.map(({ listing }) => listing.listing_id);
        give.mutate({ path, body: { to: taker.member_id, listing_ids } });
      }}
    >
      <Panel
        title={t("title")}
        {...way}
        note={
          give.isError && (
            <div role="alert">
              <Alert color="red" icon="warning">
                {refusalDetail(give.error, t("failed"))}
              </Alert>
            </div>
          )
        }
        footer={
          <Button block size="l" type="submit" loading={give.isPending || give.isSuccess}>
            {held || moving.length === 0 ? t("title") : t("give", { count: moving.length })}
          </Button>
        }
      >
        {among && onAmong && (
          <PanelSection look="question" title={t("among")}>
            <RadioCards
              label={t("among")}
              value={organization_id}
              onChange={onAmong}
              items={among.map((each) => ({
                value: each.organization_id,
                label: organizationName(each),
              }))}
            />
          </PanelSection>
        )}
        {held ? (
          <PanelSection>
            <One held={held} by={people.find(({ member_id }) => isOf(member_id)(held))?.called} />
          </PanelSection>
        ) : (
          <Pick
            title={t("which")}
            lack={pressed && picked.length === 0 && t("whichLack")}
            none={t("noListings")}
            people={people}
            read={open}
            ids={ids}
            onIds={setIds}
          />
        )}
        <PanelSection look="question" title={t("who")} description={t("whoWhat")}>
          <RadioCards
            label={t("who")}
            value={taker?.member_id}
            onChange={setTo}
            items={takers.map((person) => ({
              value: person.member_id,
              label: person.me ? t("me", { name: person.called }) : person.called,
              note: noteOf(person),
            }))}
            // 빠진 것은 묻는 차례로 말해요. 매물부터예요.
            {...(!taker && picked.length > 0 && { check: t("whoLack") })}
          />
          {kind === "brokerage" && (
            <Text as="p" typography="caption" color="tertiary">
              {t("noAssistant")}
            </Text>
          )}
        </PanelSection>
      </Panel>
    </Form>
  );
}

/** 받을 사람 아래의 말: 직위와 지금 맡은 매물 수. 수를 못 읽어도 고를 수는 있어요. */
function useNote(organization_id: string) {
  const t = useTranslations("sell.handOver");
  const { data } = useQuery(listingsInChargeOptions({ path: { organization_id } }));
  return ({ member_id, does }: InCharge) => {
    const count = data?.find((each) => each.member_id === member_id)?.count ?? 0;
    return [does, data && t("holds", { count })].filter(Boolean).join(" · ");
  };
}

/** 받을 사람이 아직 없을 때. */
function Alone({
  of: { kind, organization_id },
  way,
}: {
  readonly of: Organization;
  readonly way: ReturnType<typeof useWay>;
}) {
  const t = useTranslations("sell.handOver");
  const router = useRouter();
  return (
    <Panel title={t("title")} {...way}>
      <PanelSection>
        <Result
          title={t("alone")}
          description={t(`aloneWhat.${kind}`)}
          action={
            kind === "brokerage" && (
              <Button
                onPress={() => router.push(ROUTES.me.organizationInvite(organization_id) as Route)}
              >
                {t("invite")}
              </Button>
            )
          }
        />
      </PanelSection>
    </Panel>
  );
}

/** 넘기려는 매물 하나와, 지금 맡은 사람. */
function One({ held, by }: { readonly held: MyListing; readonly by: string | undefined }) {
  const t = useTranslations("sell.handOver");
  const { what, where, price } = useLine()(held);
  const [photo] = photosOf(held);
  return (
    <Stack row gap="12" align="start">
      <Stack gap="4" grow>
        {by && (
          <Text typography="caption" color="tertiary">
            {t("now", { name: by })}
          </Text>
        )}
        <Text as="h3" typography="title-small">
          {price}
        </Text>
        <Text typography="caption" color="tertiary">
          <Split items={[what, where]} />
        </Text>
      </Stack>
      {photo && <OwnThumb src={photo.src} />}
    </Stack>
  );
}
