/** @jsxImportSource @perfectory/ui */
"use client";

import { Alert, Button, List, ListRow, PanelSection, Stack, Switch, toast } from "@perfectory/ui";
import { useMutation } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { refusalDetail } from "@/lib/api/refusal";
import { useDeals } from "@/lib/data/deals";
import { agreeToShare, type MyListing, sayStillOffered } from "@/lib/listings/mutations";
import { ROUTES } from "@/lib/routes";
import { isEntrustable } from "../deals/entrustable";
import { useFirmName } from "../deals/terms";
import { standingOf } from "./standing";
import { useReread } from "./use-act";

/** 이 매물을 맡긴, 아직 끝나지 않은 내 의뢰. */
export const useDealOf = (listing: string, enabled: boolean) =>
  useDeals(enabled)
    .data?.pages.flatMap(({ items }) => items)
    .find(({ listing_id, status }) => listing_id === listing && status !== "ended");

/** 사무소의 보이는 매매를 우리 중개법인과 공동중개할지. 누르면 바로 바뀌어요. */
export function CoBrokerage({ held }: { readonly held: MyListing }) {
  const t = useTranslations("sell.manage.co");
  const firm = useFirmName();
  const { listing, state } = held;
  const reread = useReread(listing.listing_id);
  const share = useMutation({
    mutationFn: (agreed: boolean) => agreeToShare(listing.listing_id, agreed),
    onSuccess: (_, agreed) => toast(t(agreed ? "on" : "off")),
    onError: (error) => toast(refusalDetail(error, t("failed")), { done: false }),
    onSettled: reread,
  });
  const offered =
    listing.transaction_method === "brokerage" &&
    listing.deal_type === "sale" &&
    listing.visibility !== "private" &&
    standingOf(state) === "shown";
  if (!offered && !state.co_brokerage) return null;
  const on = share.isPending ? share.variables : state.co_brokerage;
  return (
    <PanelSection title={t("title")}>
      <Switch
        label={t("label", { firm })}
        help={t(on ? "helpOn" : "helpOff")}
        on={on}
        disabled={share.isPending}
        onChange={(to) => share.mutate(to)}
      />
    </PanelSection>
  );
}

/** 「아직 내놓고 계신가요?」 답하면 계속 보이고, 답이 없어 안 보이던 매물도 바로 다시 보여요. */
export function StillOffered({
  held: { listing, state },
  onNo,
}: {
  readonly held: MyListing;
  /** 그만 내놓을지 물어요. */
  readonly onNo: () => void;
}) {
  const t = useTranslations("sell.manage.still");
  const id = listing.listing_id;
  const reread = useReread(id);
  const say = useMutation({
    mutationFn: () => sayStillOffered(id),
    onSuccess: reread,
    onError: (error) => toast(refusalDetail(error, t("failed")), { done: false }),
  });
  if (say.data) {
    const next = say.data.buyer_matched
      ? "matched"
      : isEntrustable({ listing, state })
        ? "entrust"
        : "later";
    return (
      <PanelSection>
        <div role="status">
          <Alert color="blue" icon="check" title={t("done")}>
            {t(next)}
          </Alert>
        </div>
      </PanelSection>
    );
  }
  if (!state.asked_at && state.hidden !== "unanswered") return null;
  return (
    <PanelSection>
      <Stack gap="8">
        <Alert color="yellow" icon="bell" title={t("title")}>
          {t("what")}
        </Alert>
        <Stack row gap="8">
          <Button loading={say.isPending} onPress={() => say.mutate()}>
            {t("yes")}
          </Button>
          <Button color="neutral" variant="weak" onPress={onNo}>
            {t("no")}
          </Button>
        </Stack>
      </Stack>
    </PanelSection>
  );
}

/** 보이는 직거래 매매를 중개 맡기거나, 이미 맡긴 의뢰를 봐요. */
export function Entrust({ held }: { readonly held: MyListing }) {
  const t = useTranslations("sell.manage.entrust");
  const router = useRouter();
  const { listing_id } = held.listing;
  const able = isEntrustable(held);
  const deal = useDealOf(listing_id, able);
  if (!able) return null;
  const to = deal ? ROUTES.me.deal(deal.request_id) : ROUTES.me.agentFor(listing_id);
  return (
    <PanelSection>
      <List>
        <ListRow
          icon="person"
          title={t(deal ? "asked" : "title")}
          note={t(deal ? "askedWhat" : "what")}
          onPress={() => router.push(to as Route)}
        />
      </List>
    </PanelSection>
  );
}
