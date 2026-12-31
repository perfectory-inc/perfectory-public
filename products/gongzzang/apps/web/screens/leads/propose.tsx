/** @jsxImportSource @perfectory/ui */
"use client";

import type { DealLead } from "@perfectory/platform/member";
import {
  Alert,
  Button,
  Form,
  Panel,
  PanelSection,
  RadioCards,
  Skeleton,
  Text,
  toast,
} from "@perfectory/ui";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useEffect, useState } from "react";
import { refusalDetail } from "@/lib/api/refusal";
import { fits, usePropose } from "@/lib/data/leads";
import leadsProposeWords from "@/lib/i18n/messages/leads-propose.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import type { MyListing } from "@/lib/listings/mutations";
import { useDealPrice } from "@/lib/listings/price";
import { ROUTES } from "@/lib/routes";
import { useSaidConditions } from "../deals/said";
import { Points, useFirmName } from "../deals/terms";
import { useWayOut } from "../me/way-out";
import { Named } from "../sell/named";
import { standingOf } from "../sell/standing";
import { useMyListings } from "../sell/use-my-listings";
import { useShortName } from "../talks/who";

const useTranslations = translationsFrom(leadsProposeWords);

const NEW = "new";

/** 제안할 수 있는 매물: 사무소가 올려 손님에게 보이는 매매. */
const isOfferable = ({ listing, state }: MyListing) =>
  listing.deal_type === "sale" &&
  listing.transaction_method === "brokerage" &&
  listing.visibility !== "private" &&
  standingOf(state) === "shown";

/** 우리 매물로 제안하기. 조건에 맞는 것이 위에 있어요. */
export function Propose({
  lead: { lead_id, conditions, proposals },
  office,
}: {
  readonly lead: DealLead;
  readonly office: string | undefined;
}): React.ReactElement {
  const t = useTranslations("leads.propose");
  const router = useRouter();
  const way = useWayOut(ROUTES.me.lead(lead_id), ROUTES.me.leads);
  const firm = useFirmName();
  const priceOf = useDealPrice();
  const shortName = useShortName();
  const { name, said } = useSaidConditions(conditions.regions ?? []);
  const [picked, setPicked] = useState<string>();
  const propose = usePropose(office);
  const read = useMyListings("office");
  const { hasNextPage, isFetching, isError, fetchNextPage } = read;
  // 맞는 매물이 뒤의 쪽에 있을 수 있어서 끝까지 읽어요.
  useEffect(() => {
    if (hasNextPage && !isFetching && !isError) void fetchNextPage();
  }, [hasNextPage, isFetching, isError, fetchNextPage]);
  const waiting = read.isPending || (hasNextPage && !isError);
  const had = new Set(proposals.map(({ listing_id }) => listing_id));
  const listings = (read.data?.pages ?? [])
    .flatMap(({ items }) => items)
    .filter((held) => isOfferable(held) && !had.has(held.listing.listing_id))
    .map((held) => ({ held, fit: fits(held, conditions) }))
    .toSorted((a, b) => Number(b.fit) - Number(a.fit));

  const shared = listings.some(
    ({ held: { listing, state } }) => listing.listing_id === picked && state.co_brokerage,
  );

  const submit = () => {
    if (!picked || propose.isPending) return;
    if (picked === NEW) return router.push(ROUTES.listings.newForLead(lead_id) as Route);
    propose.mutate(
      { lead_id, listing_id: picked },
      {
        onSuccess: () => {
          toast(t("done"));
          router.push(ROUTES.me.lead(lead_id) as Route);
        },
      },
    );
  };
  return (
    <Form onSubmit={submit}>
      <Panel
        title={t("title")}
        {...way}
        note={
          propose.error ? (
            <Alert color="red" icon="warning" title={t("failed")}>
              {refusalDetail(propose.error, t("failedWhat"))}
            </Alert>
          ) : (
            !shared && (
              <Text typography="caption" color="tertiary">
                {t("agree")}
              </Text>
            )
          )
        }
        footer={
          <Button block size="l" type="submit" loading={propose.isPending}>
            {t(picked === NEW ? "sendNew" : "send")}
          </Button>
        }
      >
        <PanelSection
          look="question"
          title={t("ask")}
          description={[name(conditions), said(conditions).price].filter(Boolean).join(" · ")}
        >
          {waiting ? (
            <Skeleton size="block" />
          ) : (
            <RadioCards
              label={t("label")}
              value={picked}
              onChange={(to) => {
                setPicked(to);
                propose.reset();
              }}
              items={[
                ...listings.map(({ held: { listing, address }, fit }) => ({
                  value: listing.listing_id,
                  label: shortName({ address, category: listing.category }),
                  note: t(fit ? "fits" : "differs", {
                    price: priceOf(listing),
                  }),
                  icon: listing.category === "land" ? ("area" as const) : ("factory" as const),
                })),
                { value: NEW, label: t("new"), note: t("newWhat"), icon: "plus" as const },
              ]}
              {...(!picked && { check: t("lack") })}
            />
          )}
          <Named name={t("money")}>
            <Points
              items={[
                { icon: "sell", title: t("seller") },
                { icon: "search", title: t("buyer", { firm }) },
              ]}
            />
          </Named>
        </PanelSection>
      </Panel>
    </Form>
  );
}
