/** @jsxImportSource @perfectory/ui */
"use client";

import type { DealRequest } from "@perfectory/platform/member";
import { Alert, Button, List, ListRow, PanelSection, Stack, Switch, toast } from "@perfectory/ui";
import { shownIn } from "@perfectory/ui/send";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { detailOf } from "@/lib/api/refusal";
import { useAside } from "@/lib/aside";
import { useMyDeal } from "@/lib/data/deals";
import {
  agreeToShare,
  type MyListing,
  newestListingQuery,
  sayStillOffered,
} from "@/lib/listings/mutations";
import { ROUTES } from "@/lib/routes";
import { useSend } from "@/lib/send";
import { isEntrustable } from "../deals/entrustable";
import { useFirmName } from "../deals/terms";
import { useMemberships } from "../me/use-business";
import { mayShare } from "./in-charge";
import { lacksAdvertised, useMissing } from "./missing";
import { isAsked, standingOf } from "./standing";
import { useReread } from "./use-act";

/** 이 매물을 맡긴, 아직 끝나지 않은 내 의뢰. `asked` 가 아니면 묻지 않아요. */
export const useDealOf = (listing: string, asked: boolean): DealRequest | undefined =>
  useAside(
    useMyDeal(({ listing_id, status }) => listing_id === listing && status !== "ended", asked),
    "deals",
  );

/** 사무소의 보이는 매매를 우리 중개법인과 공동중개할지. 누르면 바로 바뀌어요. 정할 수 없는 분은 지금 어떤지만 봐요. */
export function CoBrokerage({ held }: { readonly held: MyListing }) {
  const t = useTranslations("sell.manage.co");
  const firm = useFirmName();
  const { listing, state } = held;
  const reread = useReread();
  const memberships = useAside(useMemberships(), "memberships");
  const share = useSend({
    send: (agreed: boolean) => agreeToShare(listing.listing_id, agreed),
    shows: (co_brokerage) => [
      shownIn(
        newestListingQuery(listing.listing_id).queryKey,
        (now) => now && { ...now, state: { ...now.state, co_brokerage } },
      ),
    ],
    tells: "toast",
    failed: t("failed"),
    why: detailOf,
    done: (_, agreed) => toast(t(agreed ? "on" : "off")),
    reread,
  });
  const offered =
    listing.transaction_method === "brokerage" &&
    listing.deal_type === "sale" &&
    listing.visibility !== "private" &&
    standingOf(state) === "shown";
  if (!offered && !state.co_brokerage) return null;
  const on = state.co_brokerage;
  const may = memberships && mayShare(memberships, state.organization_id);
  return (
    <PanelSection title={t("title")}>
      <Switch
        label={t("label", { firm })}
        help={t(may === false ? "others" : on ? "helpOn" : "helpOff")}
        on={on}
        disabled={!may}
        onChange={(to) => share.send(to)}
      />
    </PanelSection>
  );
}

/** 「아직 내놓고 계신가요?」 답하면 계속 보이고, 답이 없어 안 보이던 매물도 바로 다시 보여요. */
export function StillOffered({
  held,
  onNo,
}: {
  readonly held: MyListing;
  /** 그만 내놓을지 물어요. */
  readonly onNo: () => void;
}) {
  const t = useTranslations("sell.manage.still");
  const router = useRouter();
  const missing = useMissing();
  const { listing, state } = held;
  const id = listing.listing_id;
  const reread = useReread();
  const say = useSend({
    shows: "after",
    tells: "toast",
    failed: t("failed"),
    why: detailOf,
    send: () => sayStillOffered(id),
    done: reread,
  });
  if (say.answer) {
    const next = say.answer.buyer_matched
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
  if (!isAsked(held)) return null;
  const lacks = lacksAdvertised(held);
  return (
    <PanelSection>
      <Stack gap="8">
        <Alert color="yellow" icon="bell" title={t("title")}>
          {lacks ? t("missing", { names: missing(state.missing) }) : t("what")}
        </Alert>
        <Stack row gap="8">
          {lacks ? (
            <Button onPress={() => router.push(ROUTES.me.listingEdit(id, "advertised") as Route)}>
              {t("fill")}
            </Button>
          ) : (
            <Button loading={say.busy} onPress={() => say.send()}>
              {t("yes")}
            </Button>
          )}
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
  // 중개 매물이 꼭 말할 것은 맡기기 전에 미리 물어요: 담당자가 계약을 다 적은 뒤에 막히지 않아요.
  const ask =
    held.state.missing.length > 0
      ? ROUTES.me.listingEdit(listing_id, "advertised")
      : ROUTES.me.agentFor(listing_id);
  const to = deal ? ROUTES.me.deal(deal.request_id) : ask;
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
