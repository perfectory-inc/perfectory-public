/** @jsxImportSource @perfectory/ui */
"use client";

import {
  handOverListingsMutation,
  listingsInChargeOptions,
} from "@perfectory/platform/listing/query";
import type { Membership, Organization } from "@perfectory/platform/member";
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
import { Read, useRead } from "@perfectory/ui/read";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { refusalDetail } from "@/lib/api/not-done";
import { useAside } from "@/lib/aside";
import { organizationName } from "@/lib/data/business";
import { type MyListing, rereadListings } from "@/lib/listings/mutations";
import { ROUTES } from "@/lib/routes";
import { Split } from "@/parts/card";
import { OwnThumb } from "@/parts/photos";
import { ReadPanel } from "../frame/read-panel";
import { useMemberships } from "../me/use-business";
import { useWayOut } from "../me/way-out";
import { type InCharge, usePeople, whereMay } from "./in-charge";
import { isOf, Pick, useEveryListing, useLine } from "./pick";
import { photosOf } from "./use-act";

/**
 * 담당자 바꾸기. 대표가 매물 하나(`held`)나 여럿을 같은 사무소나 사업자의 다른 사람에게 맡겨요. 새 소식은 그때부터 그
 * 사람에게 가요.
 */
export function HandOver({ held }: { readonly held?: MyListing }): React.ReactElement {
  const t = useTranslations("sell.handOver");
  const [picked, setPicked] = useState<string>();
  const read = useMemberships().map((memberships) => {
    const mine = whereMay(memberships, "oversee");
    const at = (id: string | null | undefined) =>
      mine.find(({ organization }) => organization.organization_id === id);
    const of = held ? at(held.state.organization_id) : (at(picked) ?? mine[0]);
    const among = held || mine.length < 2 ? [] : mine.map(({ organization }) => organization);
    return of && { of, among };
  });
  return (
    <ReadPanel
      title={t("title")}
      way={useWay(held)}
      read={read}
      none={{ title: t("notMine"), what: t("notMineWhat") }}
    >
      {({ of, among }) => (
        <At
          key={of.organization.organization_id}
          of={of}
          held={held}
          among={among}
          onAmong={setPicked}
        />
      )}
    </ReadPanel>
  );
}

interface Among {
  /** 내가 대표인 곳이 여럿이면 어디의 매물인지부터 골라요. */
  readonly among: readonly Organization[];
  readonly onAmong: (id: string) => void;
}

function At({
  of,
  held,
  ...among
}: Among & { readonly of: Membership; readonly held: MyListing | undefined }) {
  const t = useTranslations("sell.handOver");
  const [people = Read.waiting] = usePeople([of]);
  const open = useEveryListing(held ? null : of.organization.organization_id, isOpen);
  return (
    <ReadPanel title={t("title")} way={useWay(held)} read={Read.all({ people, open })}>
      {(read) => <Handing of={of.organization} held={held} {...among} {...read} />}
    </ReadPanel>
  );
}

/** 하나를 바꾸러 왔으면 그 매물로 돌아가요. */
const useWay = (held: MyListing | undefined) =>
  useWayOut(held && ROUTES.me.listing(held.listing.listing_id), ROUTES.me.listings);

/** 끝난 매물에는 맡을 일이 없어요. */
const isOpen = ({ state }: MyListing) =>
  !(state.publication === "closed" && state.revision === "none");

function Handing({
  of,
  held,
  among,
  onAmong,
  people: all,
  open,
}: Among & {
  readonly of: Organization;
  readonly held: MyListing | undefined;
  readonly people: readonly InCharge[];
  /** 넘길 수 있는 매물들. */
  readonly open: readonly MyListing[];
}) {
  const t = useTranslations("sell.handOver");
  const router = useRouter();
  const queryClient = useQueryClient();
  const way = useWay(held);
  const { organization_id, kind } = of;
  const path = { organization_id };
  const people = all.filter(({ can }) => can.includes("take_charge"));
  const noteOf = useNote(organization_id);
  const [ids, setIds] = useState<ReadonlySet<string>>(new Set());
  const [to, setTo] = useState<string>();
  const [pressed, setPressed] = useState(false);

  const picked = held ? [held] : open.filter(({ listing }) => ids.has(listing.listing_id));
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
        rereadListings(queryClient),
        queryClient.invalidateQueries({ queryKey: listingsInChargeOptions({ path }).queryKey }),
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
        {among.length > 0 && (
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
            listings={open}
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

/** 받을 사람 아래의 말: 직위와 지금 맡은 매물 수. */
function useNote(organization_id: string) {
  const t = useTranslations("sell.handOver");
  const held = useAside(
    useRead(listingsInChargeOptions({ path: { organization_id } })),
    "inCharge",
  );
  return ({ member_id, does }: InCharge) => {
    const count = held?.find((each) => each.member_id === member_id)?.count ?? 0;
    return [does, held && t("holds", { count })].filter(Boolean).join(" · ");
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
