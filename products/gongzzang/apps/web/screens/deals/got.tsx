/** @jsxImportSource @perfectory/ui */
"use client";

import { formatPrice } from "@perfectory/korean";
import type { DealAnswer, DealListing, DealListingCard } from "@perfectory/platform/member";
import {
  Alert,
  Badge,
  Button,
  List,
  ListRow,
  PressCard,
  Stack,
  Text,
  TextButton,
} from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import dealsDealWords from "@/lib/i18n/messages/deals-deal.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { wordOf } from "@/lib/i18n/word-of";
import { formatAreaRound } from "@/lib/listings/format";
import { listingWords } from "@/lib/listings/words";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { Split } from "@/parts/card";
import { OwnThumb } from "@/parts/photos";
import { useMapStore } from "@/stores/map";
import { shortTownOf } from "../find/listing-card";
import { listingQuery, Photo } from "../talks/about";
import { useShortName } from "../talks/who";

const useTranslations = translationsFrom(dealsDealWords, listingWords);

/** 의뢰로 받은 매물 하나와 그 답. 답은 거래하기 전까지 바꿀 수 있어요. */
export function Got({
  of,
  open,
  busy,
  onAnswer,
  onContact,
}: {
  readonly of: DealListing;
  /** 아직 찾고 있는 의뢰예요. */
  readonly open: boolean;
  /** 답을 보내고 있어요. */
  readonly busy: boolean;
  readonly onAnswer: (answer: DealAnswer) => void;
  readonly onContact: () => void;
}): React.ReactElement {
  const t = useTranslations("deals.deal.got");
  const { card, answer } = of;
  const [changing, setChanging] = useState(false);
  if (!card) {
    return (
      <List>
        <ListRow icon="lock" title={t("gone")} note={t("goneWhat")} />
      </List>
    );
  }
  const direct = card.handled_by === "direct";
  const say = (to: DealAnswer) => {
    setChanging(false);
    onAnswer(to);
  };
  const weak = (to: "known" | "no") => (
    <Button color="neutral" variant="weak" disabled={busy} onPress={() => say(to)}>
      {t(to)}
    </Button>
  );
  return (
    <Stack gap="16">
      <Card id={of.listing_id} card={card} />
      <Stack gap="8">
        <Stack row gap="8" wrap>
          <Badge {...(direct && { color: "blue" as const })}>{t(`by.${card.handled_by}`)}</Badge>
          {card.not_public && <Badge>{t("hidden")}</Badge>}
        </Stack>
        {answer && (
          <Stack row between align="center" gap="8">
            <Text typography="caption" color="secondary">
              {t(`said.${answer}`)}
            </Text>
            {open && (
              <TextButton
                size="caption"
                color="neutral"
                underline
                onPress={() => setChanging(!changing)}
              >
                {t(changing ? "keep" : "change")}
              </TextButton>
            )}
          </Stack>
        )}
        {open && answer === "broker" && of.direct_only && <Alert>{t("directOnly")}</Alert>}
        {open && (!answer || changing) && (
          <Stack row gap="8" wrap>
            {direct ? (
              <Button disabled={busy} onPress={onContact}>
                {t("contact")}
              </Button>
            ) : (
              <Button disabled={busy} onPress={() => say("visit")}>
                {t("visit")}
              </Button>
            )}
            {weak("known")}
            {weak("no")}
          </Stack>
        )}
      </Stack>
    </Stack>
  );
}

/** 모두에게 보이지 않는 매물의 첫 사진: 이 매물을 받은 손님에게만 잠깐 열리는 주소가 매물과 함께 와요. */
function Shown({ id }: { readonly id: string }) {
  const [photo] = useQuery(listingQuery(id)).data?.photos?.items ?? [];
  return photo ? <OwnThumb src={photo.url} /> : null;
}

/** 무엇·어디 → 값 → 면적 → 호이스트, 옆에 사진. */
function Card({ id, card }: { readonly id: string; readonly card: DealListingCard }) {
  const t = useTranslations("deals.deal.got");
  const words = useTranslations("listings.values");
  const { open } = usePanelStack();
  const pyeong = useMapStore((state) => state.pyeong);
  const what = useShortName()(card);
  const { address, category, price_krw: price, land_area_m2: land, building_area_m2: floor } = card;
  const area = (m2: number) => formatAreaRound(m2, pyeong);
  // 무거운 것부터 오니 첫째가 가장 무거워요.
  const [lift] = card.hoists;
  return (
    <PressCard
      flat
      label={t("open", { what })}
      onPress={() => open({ kind: "listing", id, view: "summary" })}
    >
      <Stack row gap="12" align="start">
        <Stack gap="4" grow>
          <Text typography="caption" color="secondary">
            <Split
              items={[wordOf(words, `Category.${category}`), address && shortTownOf(address)]}
            />
          </Text>
          <Text typography="title-small">
            {[words("DealType.sale"), price && formatPrice(price)].filter(Boolean).join(" ")}
          </Text>
          <Text typography="body-small">
            <Split
              items={[
                land !== null && t("land", { area: area(land) }),
                floor !== null && t("building", { area: area(floor) }),
              ]}
            />
          </Text>
          {lift?.capacity_ton && (
            <Text typography="body-small" color="tertiary">
              {t(lift.lifting_type === "crane" ? "crane" : "hoist", { ton: lift.capacity_ton })}
            </Text>
          )}
        </Stack>
        {card.not_public ? <Shown id={id} /> : <Photo of={card} />}
      </Stack>
    </PressCard>
  );
}
