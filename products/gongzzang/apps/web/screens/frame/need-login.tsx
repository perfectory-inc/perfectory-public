/** @jsxImportSource @perfectory/ui */
"use client";

import { Button, Panel, PanelSection, Result, useNarrow } from "@perfectory/ui";
import type { Route } from "next";
import { usePathname, useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { usePostPage } from "@/lib/http/post-page";
import { API, ROUTES } from "@/lib/routes";
import { Slot } from "@/parts/board";
import { LegalLinks } from "../legal/links";
import { MapBoard } from "./map-board";

const PLACES = [
  { under: ROUTES.listings.new, name: "newListing" },
  { under: ROUTES.me.sell, name: "sell" },
  { under: ROUTES.me.listings, name: "myListings" },
  { under: ROUTES.me.bookmarks, name: "bookmarks" },
  { under: ROUTES.me.notifications, name: "notifications" },
  { under: ROUTES.me.business, name: "business" },
  { under: ROUTES.me.contact, name: "contact" },
  { under: ROUTES.me.help, name: "help" },
  { under: ROUTES.me.agent, name: "agent" },
  { under: ROUTES.me.leads, name: "leads" },
] as const;

/** 로그인하지 않고 연 메뉴: 판은 그대로 열리고 그 안에서 말해요. 로그인하면 이 자리로 돌아와요. */
export function NeedLogin(): React.ReactElement {
  const t = useTranslations("frame.need");
  const router = useRouter();
  const path = usePathname();
  const { sending, post } = usePostPage();
  const narrow = useNarrow();
  const place =
    PLACES.find(({ under }) => path === under || path.startsWith(`${under}/`))?.name ?? "me";
  return (
    <MapBoard>
      <Slot>
        <Panel
          title={t(`${place}.title`)}
          onClose={() => router.push(ROUTES.listings.index as Route)}
        >
          <Result
            title={t("title")}
            description={t(`${place}.why`)}
            action={
              <Button
                loading={sending}
                onPress={() =>
                  post(API.auth.login, { returnTo: `${path}${window.location.search}` })
                }
              >
                {t("login")}
              </Button>
            }
          />
          {narrow && (
            <PanelSection>
              <LegalLinks />
            </PanelSection>
          )}
        </Panel>
      </Slot>
    </MapBoard>
  );
}
