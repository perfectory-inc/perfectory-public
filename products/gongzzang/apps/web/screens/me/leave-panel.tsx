/** @jsxImportSource @perfectory/ui */
"use client";

import { Alert, Button, List, ListRow, Panel, PanelSection, Stack } from "@perfectory/ui";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { leave } from "@/lib/auth/account";
import { returnDaysOf } from "@/lib/data/membership";
import { ROUTES } from "@/lib/routes";
import { useSend } from "@/lib/send";
import { useMembership } from "../frame/member";
import { useWayOut } from "./way-out";

/** 탈퇴: 무엇이 없어지는지 먼저 보이고, 한 번 더 물어요. 접수되면 어디서나 로그아웃돼요. */
export function LeavePanel(): React.ReactElement {
  const t = useTranslations("me.leave");
  const router = useRouter();
  const wayOut = useWayOut();
  const member = useMembership();
  const days = member && returnDaysOf(member);
  const [asking, setAsking] = useState(false);
  const leaving = useSend({
    shows: "after",
    leaves: true,
    tells: "here",
    failed: t("failed"),
    send: leave,
    done: (signedOutAt) => window.location.assign(signedOutAt),
  });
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
              onClose: () => leaving.busy || setAsking(false),
              children: (
                <Stack gap="8">
                  {leaving.line}
                  <Button
                    block
                    size="l"
                    color="danger"
                    loading={leaving.busy}
                    onPress={() => leaving.send()}
                  >
                    {t("title")}
                  </Button>
                  <Button
                    block
                    size="l"
                    color="neutral"
                    variant="weak"
                    onPress={() => leaving.busy || setAsking(false)}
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
          <ListRow
            icon="sell"
            title={t("listings")}
            note={days && days !== "none" ? t("listingsNote", { days }) : undefined}
          />
          <ListRow icon="factory" title={t("office")} note={t("officeNote")} />
          <ListRow icon="heart" title={t("saved")} />
        </List>
        {days && <Alert>{t("return", { days })}</Alert>}
      </PanelSection>
    </Panel>
  );
}
