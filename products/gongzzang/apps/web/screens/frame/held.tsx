/** @jsxImportSource @perfectory/ui */
"use client";

import { Alert, Button, InfoList, Panel, PanelSection, Result, Stack } from "@perfectory/ui";
import type { Route } from "next";
import { usePathname, useRouter } from "next/navigation";
import type { ReactNode } from "react";
import { formatDay } from "@/lib/data/business";
import frameWords from "@/lib/i18n/messages/frame.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { wordOf } from "@/lib/i18n/word-of";
import { ROUTES } from "@/lib/routes";
import { Slot } from "@/parts/board";
import { Inquiry } from "../inquiry";
import { MapBoard } from "./map-board";
import { useMembership } from "./member";

const useTranslations = translationsFrom(frameWords);

/** 정지된 회원이 하려던 일의 자리와 그 이름. 여기 없는 곳(지도, 매물, 내 정보)은 그대로 봐요. */
const DOING = [
  { under: ROUTES.listings.new, title: "newListing" },
  { under: ROUTES.me.sell, title: "nav.sell" },
  { under: ROUTES.me.listings, title: "nav.myListings" },
  { under: ROUTES.me.bookmarks, title: "nav.bookmarks" },
  { under: ROUTES.me.notifications, title: "nav.notifications" },
  { under: ROUTES.me.business, title: "nav.business" },
  { under: ROUTES.me.help, title: "nav.help" },
  { under: ROUTES.me.agent, title: "nav.agent" },
  { under: ROUTES.me.leads, title: "nav.leads" },
  { under: `${ROUTES.me.contact}/new`, title: "nav.contact" },
] as const;

/** 정지된 회원에게는 하려던 일 대신 이유를 볼 자리를 보여요. */
export function HeldInstead({ children }: { readonly children: ReactNode }): ReactNode {
  const t = useTranslations("frame");
  const router = useRouter();
  const path = usePathname();
  const suspended = useMembership()?.state === "suspended";
  const doing = DOING.find(({ under }) => path === under || path.startsWith(`${under}/`))?.title;
  if (!suspended || !doing) return children;
  return (
    <MapBoard>
      <Slot>
        <Panel title={t(doing)} onClose={() => router.push(ROUTES.listings.index as Route)}>
          <Result
            title={t("held.stopped")}
            description={t("held.seeMe")}
            action={
              <Button onPress={() => router.push(ROUTES.me.index as Route)}>
                {t("held.toMe")}
              </Button>
            }
          />
        </Panel>
      </Slot>
    </MapBoard>
  );
}

/** 내 정보에서 정지된 이유와 언제 풀리는지. */
export function HeldNote(): React.ReactElement | null {
  const t = useTranslations("frame.held");
  const suspension = useMembership()?.suspension;
  if (!suspension) return null;
  const rule = wordOf(t, `rule.${suspension.rule}`);
  return (
    <PanelSection>
      <Stack gap="12">
        <Alert color="red" icon="lock" title={t("title")}>
          {t("still")}
        </Alert>
        <InfoList
          rows={[
            rule !== undefined && [t("why"), rule],
            [
              t("untilWhen"),
              suspension.until ? t("until", { day: formatDay(suspension.until) }) : t("noEnd"),
            ],
          ]}
        />
        <Inquiry>{t("object")}</Inquiry>
      </Stack>
    </PanelSection>
  );
}
