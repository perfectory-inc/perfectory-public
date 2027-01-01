/** @jsxImportSource @perfectory/ui */
"use client";

import type { DealNotice, DealRequest } from "@perfectory/platform/member";
import { Alert, Button, Form, Panel, PanelSection, PressCard } from "@perfectory/ui";
import { Read, useRead } from "@perfectory/ui/read";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { dealNoticeQuery, useMyDeal, useNewDeal } from "@/lib/data/deals";
import { usePostPage } from "@/lib/http/post-page";
import { kindOf, type ListingView, listingQuery } from "@/lib/listings/platform";
import { useDealPrice } from "@/lib/listings/price";
import { lotOf } from "@/lib/listings/said";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import { API, ROUTES } from "@/lib/routes";
import { useSignedIn } from "@/lib/session/signed-in";
import { ReadPanel } from "../frame/read-panel";
import { Named } from "../sell/named";
import { Lines, Photo } from "../talks/about";
import { isOpenBuy } from "./conditions";
import { useDealing } from "./dealing";
import { useDealNames } from "./said";
import { Closed, Firm, Money, MoneyLine, thenFree, Who } from "./terms";

/** 지역 번호는 필지 번호의 앞 다섯 자리예요. */
const REGION_LENGTH = 5;

/** 직거래 매물 하나의 중개를 맡겨요(`?p=entrust:<매물>.summary`). */
export default function EntrustPanel({ id }: { readonly id: string }): React.ReactElement {
  const title = useTranslations("deals.entrust")("title");
  const way = usePanelWay();
  const signedIn = useSignedIn();
  const view = useRead(listingQuery(id));
  const notice = useRead(dealNoticeQuery(id));
  // 찾고 있는 의뢰가 있으면 거기에 더해져요. 어느 의뢰인지 모르면 새 의뢰로 보내게 돼요.
  const there = useMyDeal(isOpenBuy, signedIn);
  const read = Read.all({ view, notice, there }).map(
    ({ view, ...all }) => view && { view, ...all },
  );
  return (
    <ReadPanel title={title} way={way} read={read}>
      {({ view, notice, there }) => {
        if (!notice) return <Closed title={title} way={way} />;
        return signedIn ? (
          <Ask view={view} notice={notice} there={there} />
        ) : (
          <LogIn view={view} notice={notice} />
        );
      }}
    </ReadPanel>
  );
}

/** 로그인하기 전에 보는 판. */
function LogIn({ view, notice }: { readonly view: ListingView; readonly notice: DealNotice }) {
  const t = useTranslations("deals.entrust");
  const way = usePanelWay();
  const { post } = usePostPage();
  const {
    words: { one },
    brokerage,
  } = notice;
  const back = () =>
    post(API.auth.login, { returnTo: `${window.location.pathname}${window.location.search}` });
  return (
    <Panel
      title={t("title")}
      {...way}
      note={<MoneyLine of={one} />}
      footer={
        <Button block size="l" onPress={back}>
          {t("login")}
        </Button>
      }
    >
      <PanelSection look="question" title={t("ask")} description={t("what")}>
        <Which view={view} />
        <Money of={one} />
        <Firm of={brokerage} />
      </PanelSection>
    </Panel>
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

function Ask({
  view,
  notice,
  there,
}: {
  readonly view: ListingView;
  readonly notice: DealNotice;
  /** 이 매물이 더해질 의뢰. 없으면 새 의뢰예요. */
  readonly there: DealRequest | undefined;
}) {
  const t = useTranslations("deals.entrust");
  const deals = useTranslations("deals");
  const way = usePanelWay();
  const router = useRouter();
  const { listing } = view;
  const { listing_id, category } = listing;
  const nameOf = useDealNames(there ? [there] : []);
  const add = useNewDeal();
  const { agree, unverified, refused, submit, busy, ask } = useDealing(
    notice,
    listing_id,
    (listing_id, notice_version, once) => {
      const region = listing.parcels[0]?.pnu.slice(0, REGION_LENGTH);
      const conditions = {
        regions: region ? [region] : [],
        categories: category ? [category] : [],
      };
      return add({ listing_id, notice_version, purpose: "undecided", conditions }, once);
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
          <Alert title={t("directOnly")}>{thenFree(t("directOnlyWhat"), notice.words)}</Alert>
        </PanelSection>
      </Panel>
    );
  }
  const terms = notice.words.one;
  const word = unverified ? "flow.verify" : there ? "entrust.send" : "flow.send";
  return (
    <Form onSubmit={submit}>
      <Panel
        title={t("title")}
        {...way}
        ask={ask}
        note={refused ?? <MoneyLine of={terms} />}
        footer={
          <Button block size="l" type="submit" loading={busy}>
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
          <Money of={terms} />
          <Named name={deals("who.title")}>
            <Who of={terms.seen_by} />
          </Named>
          <Firm of={notice.brokerage} />
          {agree}
        </PanelSection>
      </Panel>
    </Form>
  );
}
