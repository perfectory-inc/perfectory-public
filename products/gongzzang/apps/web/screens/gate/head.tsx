/** @jsxImportSource @perfectory/ui */
"use client";

import { Asset, type AssetProps, Button, Stack, Text } from "@perfectory/ui";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import gateWords from "@/lib/i18n/messages/gate.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { ROUTES } from "@/lib/routes";

const useTranslations = translationsFrom(gateWords);

/** 화면의 제목과 그 아래 한마디. */
export function Head({
  title,
  description,
  asset,
}: {
  readonly title: string;
  readonly description?: string | undefined;
  readonly asset?: AssetProps;
}): React.ReactElement {
  return (
    <>
      {asset && <Asset {...asset} />}
      <Stack gap="4">
        <Text as="h1" typography="title">
          {title}
        </Text>
        {description && (
          <Text as="p" typography="body-small" color="tertiary">
            {description}
          </Text>
        )}
      </Stack>
    </>
  );
}

/** 지도로 가는 단추. */
export function LookAround({ soft }: { readonly soft?: boolean }): React.ReactElement {
  const t = useTranslations("gate");
  const router = useRouter();
  return (
    <Button
      block
      size="l"
      {...(soft && { color: "neutral", variant: "weak" })}
      onPress={() => router.push(ROUTES.listings.index as Route)}
    >
      {t("lookAround")}
    </Button>
  );
}
