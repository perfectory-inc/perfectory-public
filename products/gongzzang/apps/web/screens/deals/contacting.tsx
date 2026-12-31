/** @jsxImportSource @perfectory/ui */
"use client";

import type { BrokerageNotice } from "@perfectory/platform/member";
import { myMembershipsOptions } from "@perfectory/platform/member/query";
import { Alert, Button, type PanelProps } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useState } from "react";
import { dealNoticeQuery } from "@/lib/data/deals";
import { talkOfQuery } from "@/lib/data/talks";
import dealsAskWords from "@/lib/i18n/messages/deals-ask.ko.json";
import dealsTermsWords from "@/lib/i18n/messages/deals-terms.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import type { ListingView } from "@/lib/listings/platform";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { ROUTES } from "@/lib/routes";
import { useSignedIn } from "@/lib/session/signed-in";
import { isNotMember, useAskToJoin } from "../frame/join-first";
import { HowToContact } from "./how";

const useTranslations = translationsFrom(dealsAskWords, dealsTermsWords);

/**
 * 매물 하나에 연락하는 단추. 직거래 매매는 직접 할지 맡길지 먼저 묻고, 임대와 이미 이야기하는 매물은 바로 채팅이에요. 우리
 * 매물이거나 중개사무소 사람이면 단추가 없어요.
 */
export function useContacting(
  { listing, organization_id }: ListingView,
  office: BrokerageNotice | undefined,
): {
  readonly button: React.ReactElement | null;
  readonly note: React.ReactNode;
  readonly ask: PanelProps["ask"];
} {
  const t = useTranslations("deals.contact");
  const how = useTranslations("deals.how");
  const router = useRouter();
  const { push } = usePanelStack();
  const signedIn = useSignedIn();
  const askToJoin = useAskToJoin();
  const [asking, setAsking] = useState(false);
  const { listing_id: id } = listing;
  const direct = listing.transaction_method === "direct";
  const memberships = useQuery({ ...myMembershipsOptions(), enabled: signedIn });
  const talk = useQuery({ ...talkOfQuery(id), enabled: signedIn });
  const notice = useQuery({
    ...dealNoticeQuery(id),
    enabled: direct && listing.deal_type === "sale",
  }).data;
  const ours = memberships.data?.some(
    ({ organization: mine }) =>
      mine.kind === "brokerage" || mine.organization_id === organization_id,
  );
  if (ours || (signedIn && memberships.isPending)) {
    return { button: null, note: null, ask: undefined };
  }
  const go = () => router.push(ROUTES.me.newTalk(id) as Route);
  const start = notice && !talk.data ? () => setAsking(true) : go;
  const press = isNotMember(memberships.error) ? askToJoin : start;
  return {
    button: (
      <Button block size="l" onPress={press}>
        {t(direct ? "contact" : "talk")}
      </Button>
    ),
    note: !direct && office?.name && office.phone && (
      <Alert icon="phone" title={`${office.name} ${office.phone}`}>
        {t("phone")}
      </Alert>
    ),
    ask:
      asking && notice
        ? {
            title: how("title"),
            onClose: () => setAsking(false),
            children: (
              <HowToContact
                fee={notice.fee_percent}
                directOnly={notice.direct_only}
                onTalk={go}
                onEntrust={() => push({ kind: "entrust", id, view: "summary" })}
              />
            ),
          }
        : undefined,
  };
}
