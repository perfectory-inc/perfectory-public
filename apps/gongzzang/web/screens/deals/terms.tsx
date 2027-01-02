/** @jsxImportSource @perfectory/ui */
"use client";

import type {
  BrokerageNotice,
  DealNoticeWords,
  DealPointCode,
  DealTerms,
  SeenBy,
} from "@perfectory/platform/member";
import {
  Accordion,
  Alert,
  Button,
  type IconName,
  InfoList,
  List,
  ListRow,
  type ListRowProps,
  Panel,
  Result,
  Text,
} from "@perfectory/ui";
import { useRead } from "@perfectory/ui/read";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useAside } from "@/lib/aside";
import { dealNoticeQuery } from "@/lib/data/deals";
import { ROUTES } from "@/lib/routes";
import { Named } from "../sell/named";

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

const POINT_ICON = {
  only_introduced: "check",
  known_before: "minus",
  direct_is_free: "chat",
  others_too: "check",
  no_deal_no_fee: "check",
} as const satisfies Record<DealPointCode, IconName>;

/** 거래가 되면 내는 돈. 누르기 전에 늘 보여요. 글은 서버의 판에서 와요. */
export function Money({ of }: { readonly of: DealTerms }) {
  const t = useTranslations("deals.money");
  return (
    <Named name={t("name")}>
      <Alert color="blue" title={of.fee}>
        {of.what}
      </Alert>
      <Points
        items={of.points.map(({ code, text }) => ({ icon: POINT_ICON[code], title: text }))}
      />
    </Named>
  );
}

/** `said` 뒤에 직접 연락하면 돈이 들지 않는다는 말을 이어요. 지금 의뢰를 받지 않으면 `said` 만이에요. */
export function thenFree(said: string, words: DealNoticeWords | undefined): string {
  const free = words?.one.points.find(({ code }) => code === "direct_is_free");
  return free ? `${said} ${free.text}.` : said;
}

/** 단추 위에 적는 돈 한 줄. */
export const MoneyLine = ({ of }: { readonly of: DealTerms }): React.ReactElement => (
  <Text typography="caption" color="tertiary">
    {of.line}
  </Text>
);

/** 누가 회원의 이름과 연락처를 보는지. */
export const Who = ({ of }: { readonly of: readonly SeenBy[] }): React.ReactElement => (
  <Points
    items={of.map(({ code, text, note }) => ({
      icon: code === "staff" ? "person" : "share",
      title: text,
      ...(note && { note }),
    }))}
  />
);

/** 의뢰를 받는 중개법인을 부르는 말. */
export function useFirmName(): string {
  const ours = useTranslations("deals.firm")("ours");
  return useAside(useRead(dealNoticeQuery()), "firm")?.brokerage.name ?? ours;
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
