/** @jsxImportSource @perfectory/ui */
"use client";

import { Alert, Button, List, ListRow, Panel, PanelSection, Stack, Text } from "@perfectory/ui";
import { useMutation } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useState } from "react";
import { leave } from "@/lib/auth/account";
import meWords from "@/lib/i18n/messages/me.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { ROUTES } from "@/lib/routes";
import { useWayOut } from "./way-out";

const useTranslations = translationsFrom(meWords);

/** 탈퇴: 무엇이 없어지는지 먼저 보이고, 한 번 더 물어요. 접수되면 어디서나 로그아웃돼요. */
export function LeavePanel(): React.ReactElement {
  const t = useTranslations("me.leave");
  const router = useRouter();
  const wayOut = useWayOut();
  const [asking, setAsking] = useState(false);
  const leaving = useMutation({
    mutationFn: leave,
    onSuccess: (signedOutAt) => window.location.assign(signedOutAt),
  });
  const going = leaving.isPending || leaving.isSuccess;
  return (
    <Panel
      title={t("title")}
      {...wayOut}
      footer={
        <>
          <Button size="l" color="neutral" variant="weak" onPress={() => setAsking(true)}>
            {t("title")}
          </Button>
          <Button block size="l" onPress={() => router.push(ROUTES.me.index as Route)}>
            {t("stay")}
          </Button>
        </>
      }
      ask={
        asking
          ? {
              title: t("ask.title"),
              description: t("ask.what"),
              onClose: () => going || setAsking(false),
              children: (
                <Stack gap="8">
                  {leaving.isError && (
                    <Text as="p" typography="body-small" color="danger" role="alert">
                      {t("failed")}
                    </Text>
                  )}
                  <Button
                    block
                    size="l"
                    color="danger"
                    loading={going}
                    onPress={() => leaving.mutate()}
                  >
                    {t("title")}
                  </Button>
                  <Button
                    block
                    size="l"
                    color="neutral"
                    variant="weak"
                    onPress={() => going || setAsking(false)}
                  >
                    {t("stay")}
                  </Button>
                </Stack>
              ),
            }
          : undefined
      }
    >
      <PanelSection look="question" title={t("what")}>
        <List look="plain">
          <ListRow icon="sell" title={t("listings")} note={t("listingsNote")} />
          <ListRow icon="factory" title={t("office")} note={t("officeNote")} />
          <ListRow icon="heart" title={t("saved")} />
        </List>
        <Alert>{t("return")}</Alert>
      </PanelSection>
    </Panel>
  );
}
