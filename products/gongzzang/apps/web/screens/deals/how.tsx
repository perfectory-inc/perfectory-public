/** @jsxImportSource @perfectory/ui */
"use client";

import { Alert, Icon, type IconName, PressCard, Stack, Text } from "@perfectory/ui";
import dealsTermsWords from "@/lib/i18n/messages/deals-terms.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";

const useTranslations = translationsFrom(dealsTermsWords);

/** 직거래 매물에 연락하는 두 길. 누가 얼마를 내는지 누르기 전에 보여요. */
export function HowToContact({
  fee,
  directOnly,
  onTalk,
  onEntrust,
}: {
  /** 중개보수의 요율. 지금 의뢰를 받지 않으면 없어요. */
  readonly fee: number | null;
  /** 파는 분이 중개법인의 연락을 받지 않아요. */
  readonly directOnly: boolean;
  readonly onTalk: () => void;
  readonly onEntrust: () => void;
}): React.ReactElement {
  const t = useTranslations("deals.how");
  return (
    <Stack gap="8">
      <Way
        icon="chat"
        title={t("direct")}
        what={t("directWhat")}
        fee={t("directFee")}
        onPress={onTalk}
      />
      {directOnly && <Alert>{t("directOnly")}</Alert>}
      {!directOnly && fee !== null && (
        <Way
          icon="person"
          title={t("entrust")}
          what={t("entrustWhat")}
          fee={t("entrustFee", { fee })}
          onPress={onEntrust}
        />
      )}
    </Stack>
  );
}

/** 갈 수 있는 길 하나. 돈이 드는지 누르기 전에 보여요. */
export function Way({
  icon,
  title,
  what,
  fee,
  onPress,
}: {
  readonly icon: IconName;
  readonly title: string;
  readonly what: string;
  readonly fee?: string;
  readonly onPress: () => void;
}) {
  return (
    <PressCard lined label={[title, fee].filter(Boolean).join(", ")} onPress={onPress}>
      <Stack row gap="12" align="start">
        <Icon name={icon} size={24} />
        <Stack gap="4" grow>
          <Text typography="body" strong>
            {title}
          </Text>
          <Text typography="caption" color="tertiary">
            {what}
          </Text>
          {fee && (
            <Text typography="body-small" color="brand" strong>
              {fee}
            </Text>
          )}
        </Stack>
        <Icon name="right" size={16} />
      </Stack>
    </PressCard>
  );
}
