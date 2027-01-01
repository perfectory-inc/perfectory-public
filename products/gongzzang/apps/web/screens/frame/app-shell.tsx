/** @jsxImportSource @perfectory/ui */
"use client";

import { Button, NarrowGuess, SideNav, type SideNavItem, TabBar } from "@perfectory/ui";
import { LostReads, useRead } from "@perfectory/ui/read";
import type { Route } from "next";
import Link from "next/link";
import { usePathname, useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import type { ReactNode } from "react";
import { useAside } from "@/lib/aside";
import { unreadOptions } from "@/lib/data/notifications";
import { usePostPage } from "@/lib/http/post-page";
import { isMap } from "@/lib/panel/codec";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { useLeavesMap } from "@/lib/panel/use-panel-way";
import { API, ROUTES } from "@/lib/routes";
import { DATA_API_SERVING } from "@/lib/search/data-api";
import { useSignedIn } from "@/lib/session/signed-in";
import { Shell } from "@/parts/shell";
import { useRecentListings } from "@/stores/recent";
import { LegalLinks } from "../legal/links";
import { useOffice } from "../me/use-business";
import { HeldInstead } from "./held";
import { useMembership } from "./member";
import { Search } from "./search";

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

/** 묻는 것은 로그인한, 정지되지 않은 회원의 것이에요. */
function useAsks(): boolean {
  const suspended = useMembership()?.state === "suspended";
  return useSignedIn() && !suspended;
}

const useUnread = () => useRead(useAsks() ? unreadOptions() : null);

/** 지금 있는 자리는 주소가 정해요. */
function useAt(): (href: string) => boolean {
  const path = usePathname();
  return (href) =>
    href === ROUTES.listings.index ? isMap(path) : path === href || path.startsWith(`${href}/`);
}

/**
 * 옆 메뉴. 손님의 것과 사무소의 것이 달라요. 어느 쪽인지 모르는 동안에는 누구에게나 있는 줄만 있어요: 한쪽으로 짐작하면 다른
 * 사람의 메뉴예요.
 */
function Menu(): React.ReactElement {
  const t = useTranslations("frame.nav");
  const at = useAt();
  const whose = useAside(
    useOffice(useAsks()).map((office) => (office ? "office" : "guest")),
    "memberships",
  );
  const { count = 0, contacts = 0, deal_leads: leads = 0 } = useAside(useUnread(), "unread") ?? {};
  const recent = useRecentListings((state) => state.listings)
    .slice(0, RECENT)
    .map(({ id, label, note }) => ({ href: ROUTES.listings.detail(id), label, note }));
  const only = (who: "office" | "guest", item: SideNavItem) => (whose === who ? [item] : []);
  const find: SideNavItem[] = [
    { href: ROUTES.listings.index, icon: "map", label: t("map") },
    { href: ROUTES.me.bookmarks, icon: "heart", label: t("bookmarks") },
    { href: ROUTES.me.notifications, icon: "bell", label: t("notifications"), count },
    { href: ROUTES.me.contact, icon: "chat", label: t("contact"), count: contacts },
    // 사무소 사람은 손님의 의뢰를 하지 않고 받아요.
    ...only("guest", { href: ROUTES.me.help, icon: "search", label: t("help") }),
  ];
  const sell: SideNavItem[] = [
    ...only("office", { href: ROUTES.me.leads, icon: "search", label: t("leads"), count: leads }),
    { href: ROUTES.me.listings, icon: "list", label: t("myListings") },
    ...only("guest", { href: ROUTES.me.agent, icon: "person", label: t("agent") }),
    { href: ROUTES.me.business, icon: "document", label: t("business") },
  ];
  const here = (item: SideNavItem) => ({ ...item, current: at(item.href) });
  return (
    <SideNav
      label={t("label")}
      groups={[
        { title: t("find"), items: find.map(here) },
        { title: t(whose === "office" ? "office" : "sell"), items: sell.map(here) },
        { title: t("recent"), items: recent },
      ]}
      foot={<LegalLinks />}
    />
  );
}

/** 휴대폰의 아래 메뉴. 새것의 수를 못 읽었으면 수만 없어요: 여기에는 그렇다고 적을 자리가 없어요. */
function Tabs(): React.ReactElement {
  const t = useTranslations("frame");
  const path = usePathname();
  const at = useAt();
  const unknown = () => ({ count: 0, contacts: 0 });
  const { count, contacts } = useUnread().match({
    waiting: unknown,
    lost: unknown,
    read: (unread) => unread ?? unknown(),
  });
  return (
    <TabBar
      label={t("nav.label")}
      items={[
        {
          href: ROUTES.listings.index,
          icon: "search",
          label: t("tab.find"),
          current: at(ROUTES.listings.index),
        },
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
  );
}

/** 머리, 메뉴, 휴대폰의 아래 메뉴. */
export function AppShell({
  name,
  phone,
  children,
}: {
  /** 본인인증한 이름. */
  readonly name: string | null;
  /** 요청이 말한 기기가 휴대폰이에요: 서버가 그리는 첫 모습이 이것을 따라요. */
  readonly phone: boolean;
  readonly children: ReactNode;
}): React.ReactElement {
  const t = useTranslations("frame");
  const path = usePathname();
  const router = useRouter();
  const signedIn = useSignedIn();
  const at = useAt();
  const { sending, post } = usePostPage();
  // 휴대폰에서 화면을 덮은 판에는 「뒤로」가 있어요.
  const top = usePanelStack().stack.entries.at(-1);
  const half = useLeavesMap(top);
  const covered = top !== undefined && !half;

  return (
    <Shell
      name={t("brand")}
      brand={<Link href={ROUTES.listings.index as Route}>{t("brand")}</Link>}
      search={DATA_API_SERVING ? <Search /> : null}
      searchOnPhone={isMap(path) && !covered}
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
        <LostReads>
          <Menu />
        </LostReads>
      }
      tabsOnPhone={
        !covered && !NEXT_SCREENS.some(at) && !LISTS.some((list) => path.startsWith(`${list}/`))
      }
      tabs={<Tabs />}
    >
      <NarrowGuess value={phone}>
        <HeldInstead>{children}</HeldInstead>
      </NarrowGuess>
    </Shell>
  );
}
