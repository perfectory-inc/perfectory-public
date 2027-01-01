/** @jsxImportSource @perfectory/ui */
"use client";

import type { BrokerageNotice } from "@perfectory/platform/member";
import { myMembershipsOptions } from "@perfectory/platform/member/query";
import { Alert, Button, type PanelProps } from "@perfectory/ui";
import { isWaiting, Read, useRead } from "@perfectory/ui/read";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { isNotMember } from "@/lib/api/refusal";
import { useAside } from "@/lib/aside";
import { dealNoticeQuery } from "@/lib/data/deals";
import { talkOfQuery } from "@/lib/data/talks";
import type { ListingView } from "@/lib/listings/platform";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { ROUTES } from "@/lib/routes";
import { useSignedIn } from "@/lib/session/signed-in";
import { useAskToJoin } from "../frame/join-first";
import { HowToContact } from "./how";

/** 이 매물에 연락할 수 있는지: 할 수 있거나(`yes`), 먼저 가입해야 하거나(`join`), 우리 매물이거나 중개사무소 사람이에요(`no`). */
function useMayContact(organization_id: string | null): "yes" | "join" | "no" | undefined {
  const read = useRead(useSignedIn() ? myMembershipsOptions() : null).map((memberships = []) =>
    memberships.some(
      ({ organization: mine }) =>
        mine.kind === "brokerage" || mine.organization_id === organization_id,
    )
      ? ("no" as const)
      : ("yes" as const),
  );
  const said = read.match<Read<"yes" | "join" | "no">>({
    waiting: () => read,
    lost: ({ error }) => (isNotMember(error) ? Read.of("join") : read),
    read: () => read,
  });
  return useAside(said, "memberships");
}

/**
 * 매물 하나에 연락하는 단추. 직거래 매매는 직접 할지 맡길지 먼저 묻고, 임대와 이미 이야기하는 매물은 바로 채팅이에요. 우리
 * 매물이거나 중개사무소 사람이면 단추가 없어요. 그런지, 누르면 어디로 가는지 아직 모르는 동안에도 없어요.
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
  const may = useMayContact(organization_id);
  const talking = useRead(signedIn ? talkOfQuery(id) : null);
  const talk = useAside(talking, "talk");
  const sale = direct && listing.deal_type === "sale";
  const firm = useRead(sale ? dealNoticeQuery(id) : null);
  const notice = useAside(firm, "firm");
  const unsure = may === undefined || isWaiting(talking) || isWaiting(firm);
  if (unsure || may === "no") return { button: null, note: null, ask: undefined };
  const go = () => router.push(ROUTES.me.newTalk(id) as Route);
  const start = notice && !talk ? () => setAsking(true) : go;
  const press = may === "join" ? askToJoin : start;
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
                fees={notice.words}
                directOnly={notice.direct_only}
                onTalk={go}
                onEntrust={() => push({ kind: "entrust", id, view: "summary" })}
              />
            ),
          }
        : undefined,
  };
}
