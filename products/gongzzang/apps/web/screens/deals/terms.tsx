/** @jsxImportSource @perfectory/ui */
"use client";

import type { BrokerageNotice, DealSide } from "@perfectory/platform/member";
import {
  Accordion,
  Alert,
  Button,
  InfoList,
  List,
  ListRow,
  type ListRowProps,
  Panel,
  Result,
  Text,
} from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { dealNoticeQuery } from "@/lib/data/deals";
import dealsTermsWords from "@/lib/i18n/messages/deals-terms.ko.json";
import findCardWords from "@/lib/i18n/messages/find-card.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { ROUTES } from "@/lib/routes";
import { Named } from "../sell/named";

const useTranslations = translationsFrom(dealsTermsWords, findCardWords);

/** 무엇을 맡기나: 찾기, 팔기, 그리고 찾은 직거래 매물 하나. */
export type Entrusting = DealSide | "one";

/** 아이콘 하나와 한 줄씩. */
export const Points = ({
  items,
}: {
  readonly items: readonly Pick<ListRowProps, "icon" | "title" | "note">[];
}): React.ReactElement => (
  <List look="plain">
    {items.map((item) => (
      <ListRow key={item.title} {...item} />
    ))}
  </List>
);

const MONEY = {
  buy: [
    ["check", "onlyOurs"],
    ["minus", "known"],
    ["chat", "direct"],
  ],
  sell: [["check", "others"]],
  one: [
    ["check", "noDeal"],
    ["chat", "directOne"],
  ],
} as const;

/** 거래가 되면 내는 돈. 누르기 전에 늘 보여요. */
export function Money({ of, fee }: { readonly of: Entrusting; readonly fee: number }) {
  const t = useTranslations("deals.money");
  return (
    <Named name={t("name")}>
      <Alert color="blue" title={t("fee", { fee })}>
        {t(of === "one" ? "buyerOnly" : "free")}
      </Alert>
      <Points items={MONEY[of].map(([icon, key]) => ({ icon, title: t(key) }))} />
    </Named>
  );
}

/** 단추 위에 적는 돈 한 줄. */
export function MoneyLine({ of, fee }: { readonly of: Entrusting; readonly fee: number }) {
  const t = useTranslations("deals.money");
  return (
    <Text typography="caption" color="tertiary">
      {t(of === "one" ? "lineOne" : "line", { fee })}
    </Text>
  );
}

/** 누가 회원의 이름과 연락처를 보는지. `told` 는 조건만 보낸 사무소의 수예요. */
export function Who({
  asks = false,
  told = 0,
}: {
  /** 맞는 공장이 없으면 지역 중개사에게 물어봐요. */
  readonly asks?: boolean;
  readonly told?: number;
}) {
  const t = useTranslations("deals.who");
  return (
    <Points
      items={[
        { icon: "person", title: t("agent") },
        ...(asks ? [{ icon: "share", title: t("asks"), note: t("asksNote") } as const] : []),
        ...(told > 0
          ? [{ icon: "share", title: t("told", { count: told }), note: t("toldNote") } as const]
          : []),
      ]}
    />
  );
}

/** 의뢰를 받는 중개법인을 부르는 말. */
export function useFirmName(): string {
  const ours = useTranslations("deals.firm")("ours");
  return useQuery(dealNoticeQuery()).data?.brokerage.name ?? ours;
}

/** 의뢰를 맡는 중개법인. */
export function Firm({ of }: { readonly of: BrokerageNotice }) {
  const t = useTranslations("find.listing.office");
  const tFirm = useTranslations("deals.firm");
  const said = (text: string | null) => text || t("unsaid");
  return (
    <Accordion
      items={[
        {
          id: "firm",
          title: said(of.name),
          summary: tFirm("what"),
          children: (
            <InfoList
              look="lines"
              rows={[
                [t("owner"), said(of.representative_name)],
                [t("number"), of.registration_number],
                [t("address"), said(of.address)],
                [t("phone"), said(of.phone)],
              ]}
            />
          ),
        },
      ]}
    />
  );
}

/** 아직 의뢰를 받지 않아요. 묻기 전에 보여서, 다 적은 뒤에 막히는 일이 없어요. */
export function Closed({
  title,
  way,
}: {
  readonly title: string;
  readonly way: { readonly onBack?: () => void; readonly onClose?: () => void };
}) {
  const t = useTranslations("deals.closed");
  const router = useRouter();
  return (
    <Panel title={title} {...way}>
      <Result
        failed
        title={t("title")}
        description={t("what")}
        action={
          <Button
            color="neutral"
            variant="weak"
            onPress={() => router.push(ROUTES.listings.index as Route)}
          >
            {t("toMap")}
          </Button>
        }
      />
    </Panel>
  );
}
