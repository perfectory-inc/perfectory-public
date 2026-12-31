/** @jsxImportSource @perfectory/ui */
"use client";

import { Button, SideNav, type SideNavItem, TabBar } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import type { Route } from "next";
import Link from "next/link";
import { usePathname, useRouter } from "next/navigation";
import type { ReactNode } from "react";
import { unreadOptions } from "@/lib/data/notifications";
import { usePostPage } from "@/lib/http/post-page";
import commonWords from "@/lib/i18n/ko.json";
import frameWords from "@/lib/i18n/messages/frame.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { useLeavesMap } from "@/lib/panel/use-panel-way";
import { API, ROUTES } from "@/lib/routes";
import { DATA_API_SERVING } from "@/lib/search/data-api";
import { useSignedIn } from "@/lib/session/signed-in";
import { Shell } from "@/parts/shell";
import { useRecentListings } from "@/stores/recent";
import { useOffice } from "../me/use-business";
import { HeldInstead } from "./held";
import { useMembership } from "./member";
import { Search } from "./search";

const useTranslations = translationsFrom(commonWords, frameWords);

/** 휴대폰의 아래 메뉴가 바로 여는 화면. 그다음 화면에는 메뉴 대신 「뒤로」가 있어요. */
const NEXT_SCREENS = [
  ROUTES.listings.new,
  ROUTES.me.agent,
  ROUTES.me.business,
  ROUTES.me.help,
  ROUTES.me.leads,
  ROUTES.me.leave,
  ROUTES.me.listings,
  ROUTES.me.terms,
];
/** 그 옆의 하나가 화면을 덮는 목록들. */
const LISTS = [ROUTES.me.contact];

/** 옆 메뉴에 보이는 최근 본 매물의 수. */
const RECENT = 2;

/** 머리, 메뉴, 휴대폰의 아래 메뉴. 지금 있는 자리는 주소가 정해요. */
export function AppShell({
  name,
  children,
}: {
  /** 본인인증한 이름. */
  readonly name: string | null;
  readonly children: ReactNode;
}): React.ReactElement {
  const t = useTranslations("frame");
  const path = usePathname();
  const router = useRouter();
  const signedIn = useSignedIn();
  const suspended = useMembership()?.state === "suspended";
  const office = useOffice(signedIn && !suspended) !== undefined;
  const { sending, post } = usePostPage();
  const unread = useQuery({ ...unreadOptions(), enabled: signedIn && !suspended });
  const at = (href: string) => path === href || path.startsWith(`${href}/`);
  const { count = 0, contacts = 0, deal_leads: leads = 0 } = unread.data ?? {};

  const find: SideNavItem[] = [
    { href: ROUTES.listings.index, icon: "map", label: t("nav.map") },
    { href: ROUTES.me.bookmarks, icon: "heart", label: t("nav.bookmarks") },
    { href: ROUTES.me.notifications, icon: "bell", label: t("nav.notifications"), count },
    { href: ROUTES.me.contact, icon: "chat", label: t("nav.contact"), count: contacts },
    // 사무소 사람은 손님의 의뢰를 하지 않고 받아요.
    ...(office ? [] : [{ href: ROUTES.me.help, icon: "search", label: t("nav.help") } as const]),
  ];
  const sell: SideNavItem[] = [
    ...(office
      ? [
          {
            href: ROUTES.me.leads,
            icon: "search",
            label: t("nav.leads"),
            count: leads,
          } as const,
        ]
      : []),
    { href: ROUTES.me.listings, icon: "list", label: t("nav.myListings") },
    ...(office ? [] : [{ href: ROUTES.me.agent, icon: "person", label: t("nav.agent") } as const]),
    { href: ROUTES.me.business, icon: "document", label: t("nav.business") },
  ];
  const recent = useRecentListings((state) => state.listings)
    .slice(0, RECENT)
    .map(({ id, label, note }) => ({ href: ROUTES.listings.detail(id), label, note }));
  // 휴대폰에서 화면을 덮은 판에는 「뒤로」가 있어요.
  const top = usePanelStack().stack.entries.at(-1);
  const half = useLeavesMap(top);
  const covered = top !== undefined && !half;
  // 매물을 올리는 화면은 지도의 주소 아래에 있지만 지도가 아니에요.
  const onMap = at(ROUTES.listings.index) && !at(ROUTES.listings.new);
  const here = (item: SideNavItem) => ({
    ...item,
    current: item.href === ROUTES.listings.index ? onMap : at(item.href),
  });

  return (
    <Shell
      name={t("brand")}
      brand={<Link href={ROUTES.listings.index as Route}>{t("brand")}</Link>}
      search={DATA_API_SERVING ? <Search /> : null}
      searchOnPhone={path === ROUTES.listings.index && !covered}
      account={
        <>
          <Button variant="weak" onPress={() => router.push(ROUTES.listings.new as Route)}>
            {t("newListing")}
          </Button>
          {signedIn ? (
            <Button
              color="neutral"
              variant="weak"
              onPress={() => router.push(ROUTES.me.index as Route)}
            >
              {name ?? t("me")}
            </Button>
          ) : (
            <Button
              color="neutral"
              variant="weak"
              loading={sending}
              onPress={() =>
                post(API.auth.login, {
                  returnTo: `${window.location.pathname}${window.location.search}`,
                })
              }
            >
              {t("login")}
            </Button>
          )}
        </>
      }
      nav={
        <SideNav
          label={t("nav.label")}
          groups={[
            { title: t("nav.find"), items: find.map(here) },
            { title: t(office ? "nav.office" : "nav.sell"), items: sell.map(here) },
            { title: t("nav.recent"), items: recent },
          ]}
        />
      }
      tabsOnPhone={
        !covered && !NEXT_SCREENS.some(at) && !LISTS.some((list) => path.startsWith(`${list}/`))
      }
      tabs={
        <TabBar
          label={t("nav.label")}
          items={[
            { href: ROUTES.listings.index, icon: "search", label: t("tab.find"), current: onMap },
            {
              href: ROUTES.me.bookmarks,
              icon: "heart",
              label: t("tab.bookmarks"),
              current: at(ROUTES.me.bookmarks),
            },
            {
              href: ROUTES.me.sell,
              icon: "sell",
              label: t("tab.sell"),
              current: at(ROUTES.me.sell),
            },
            {
              href: ROUTES.me.contact,
              icon: "chat",
              label: t("nav.contact"),
              current: at(ROUTES.me.contact),
              count: contacts,
            },
            {
              href: ROUTES.me.index,
              icon: "person",
              label: t("me"),
              current: path === ROUTES.me.index || at(ROUTES.me.notifications),
              count,
            },
          ]}
        />
      }
    >
      <HeldInstead>{children}</HeldInstead>
    </Shell>
  );
}
