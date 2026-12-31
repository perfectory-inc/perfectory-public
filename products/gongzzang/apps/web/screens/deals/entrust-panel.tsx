/** @jsxImportSource @perfectory/ui */
"use client";

import type { DealNotice } from "@perfectory/platform/member";
import { Alert, Button, Form, Panel, PanelSection, PressCard } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { dealNoticeQuery, useDeals, useNewDeal } from "@/lib/data/deals";
import { usePostPage } from "@/lib/http/post-page";
import dealsAskWords from "@/lib/i18n/messages/deals-ask.ko.json";
import dealsTermsWords from "@/lib/i18n/messages/deals-terms.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { kindOf, type ListingView } from "@/lib/listings/platform";
import { useDealPrice } from "@/lib/listings/price";
import { listingWords } from "@/lib/listings/words";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import { API, ROUTES } from "@/lib/routes";
import { useSignedIn } from "@/lib/session/signed-in";
import { lotOf } from "../find/listing-card";
import { WaitingPanel, waitOn } from "../frame/waiting-panel";
import { Named } from "../sell/named";
import { Lines, listingQuery, Photo } from "../talks/about";
import { isOpenBuy } from "./conditions";
import { useDealing } from "./dealing";
import { useDealNames } from "./said";
import { Closed, Firm, Money, MoneyLine, Who } from "./terms";

const useTranslations = translationsFrom(dealsAskWords, dealsTermsWords, listingWords);

/** 지역 번호는 필지 번호의 앞 다섯 자리예요. */
const REGION_LENGTH = 5;

/** 직거래 매물 하나의 중개를 맡겨요(`?p=entrust:<매물>.summary`). */
export default function EntrustPanel({ id }: { readonly id: string }): React.ReactElement {
  const t = useTranslations("deals.entrust");
  const way = usePanelWay();
  const { post } = usePostPage();
  const signedIn = useSignedIn();
  const listing = useQuery(listingQuery(id));
  const notice = useQuery(dealNoticeQuery(id));
  if (listing.data && notice.data && !signedIn) {
    const { fee_percent: fee, brokerage } = notice.data;
    const back = () =>
      post(API.auth.login, { returnTo: `${window.location.pathname}${window.location.search}` });
    return (
      <Panel
        title={t("title")}
        {...way}
        note={<MoneyLine of="one" fee={fee} />}
        footer={
          <Button block size="l" onPress={back}>
            {t("login")}
          </Button>
        }
      >
        <PanelSection look="question" title={t("ask")} description={t("what")}>
          <Which view={listing.data} />
          <Money of="one" fee={fee} />
          <Firm of={brokerage} />
        </PanelSection>
      </Panel>
    );
  }
  if (listing.data && notice.data) return <Ask view={listing.data} notice={notice.data} />;
  if (notice.data === null) return <Closed title={t("title")} way={way} />;
  return (
    <WaitingPanel title={t("title")} way={way} read={waitOn(listing.data ? notice : listing)} />
  );
}

function Which({ view }: { readonly view: ListingView }) {
  const words = useTranslations("listings.values");
  const { open } = usePanelStack();
  const priceOf = useDealPrice();
  const { listing, address } = view;
  const kind = words(kindOf(listing));
  const small = [address && lotOf(address), kind].filter(Boolean).join(" ");
  const big = priceOf(listing);
  return (
    <PressCard
      flat
      label={`${small}, ${big}`}
      onPress={() => open({ kind: "listing", id: listing.listing_id, view: "summary" })}
    >
      <Lines
        small={small}
        big={big}
        photo={<Photo of={{ photo: view.photos ? null : (listing.photos?.[0] ?? null) }} />}
      />
    </PressCard>
  );
}

function Ask({ view, notice }: { readonly view: ListingView; readonly notice: DealNotice }) {
  const t = useTranslations("deals.entrust");
  const deals = useTranslations("deals");
  const way = usePanelWay();
  const router = useRouter();
  const { listing } = view;
  const { listing_id, category } = listing;
  const read = useDeals();
  const there = read.data?.pages.flatMap(({ items }) => items).find(isOpenBuy);
  const nameOf = useDealNames(there ? [there] : []);
  const add = useNewDeal();
  const { agree, unverified, refused, submit, busy, ask } = useDealing(
    notice,
    (notice_version) => {
      const region = listing.parcels[0]?.pnu.slice(0, REGION_LENGTH);
      return add.mutateAsync({
        listing_id,
        notice_version,
        purpose: "undecided",
        conditions: {
          regions: region ? [region] : [],
          categories: category ? [category] : [],
        },
      });
    },
    ({ request }) => router.push(ROUTES.me.deal(request.request_id) as Route),
  );
  if (notice.direct_only) {
    return (
      <Panel
        title={t("title")}
        {...way}
        footer={
          <Button
            block
            size="l"
            onPress={() => router.push(ROUTES.me.newTalk(listing_id) as Route)}
          >
            {t("talk")}
          </Button>
        }
      >
        <PanelSection>
          <Alert title={t("directOnly")}>{t("directOnlyWhat")}</Alert>
        </PanelSection>
      </Panel>
    );
  }
  const word = unverified ? "flow.verify" : there ? "entrust.send" : "flow.send";
  return (
    <Form onSubmit={submit}>
      <Panel
        title={t("title")}
        {...way}
        ask={ask}
        note={refused ?? <MoneyLine of="one" fee={notice.fee_percent} />}
        footer={
          // 어느 의뢰에 더해지는지 알기 전에는 보내지 않아요.
          <Button block size="l" type="submit" loading={busy || read.isPending}>
            {deals(word)}
          </Button>
        }
      >
        <PanelSection
          look="question"
          title={t("ask")}
          description={there ? t("add", { name: nameOf(there) }) : t("what")}
        >
          <Which view={view} />
          <Money of="one" fee={notice.fee_percent} />
          <Named name={deals("who.title")}>
            <Who />
          </Named>
          <Firm of={notice.brokerage} />
          {agree}
        </PanelSection>
      </Panel>
    </Form>
  );
}
