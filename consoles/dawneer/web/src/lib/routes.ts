// The console's menus and the flow screen's addresses.
import type { Operation } from "@perfectory/platform/relay-staff";

/** The tabs of the 데이터 흐름 screen. A lane's runs and checks are Dagster's own screen. */
export const FLOW_TABS = [
  { id: "status", label: "자료 상태" },
  { id: "catalog", label: "데이터 찾기" },
] as const;
export type FlowTab = (typeof FLOW_TABS)[number]["id"];

/** What a link into the flow screen opens: a dataset's panel (`?node=`) or a lane's (`?lane=`). */
export type FlowFocus = { kind: "dataset" | "lane"; id: string };

/** The address of a tab of the flow screen, with what is open beside it. */
export function flowHref(tab: FlowTab, focus?: FlowFocus): string {
  return `/flow/${tab}${focus ? `?${focus.kind === "lane" ? "lane" : "node"}=${encodeURIComponent(focus.id)}` : ""}`;
}

/** What the address of the flow screen opens beside the list. */
export function flowFocus(params: Pick<URLSearchParams, "get">): FlowFocus | null {
  const node = params.get("node");
  if (node) return { kind: "dataset", id: node };
  const lane = params.get("lane");
  return lane ? { kind: "lane", id: lane } : null;
}

export interface MenuItem {
  href: string;
  label: string;
  /** The other screens of this menu, by their addresses. */
  also?: readonly string[];
  /** What its first screen reads: whoever may read it has the menu. Everyone's when it names nothing. */
  reads?: Operation;
}

/** The console's menus; each is a platform's own screen composed here. */
export const MENU: readonly MenuItem[] = [
  { href: "/deals", label: "의뢰", also: ["/held", "/talks"], reads: "staffDealRequests" },
  { href: "/lineage", label: "필지 계보 검토", reads: "list_items" },
  { href: "/flow", label: "데이터 흐름", reads: "dataStatus" },
  { href: "/complexes", label: "산업단지" },
  { href: "/listings", label: "매물 검토", reads: "staffListings" },
  { href: "/reports", label: "매물 신고", reads: "staffReports" },
  { href: "/talk-reports", label: "대화 신고", reads: "staffConversationReports" },
  { href: "/terms", label: "약관", reads: "termsDrafts" },
  { href: "/claims", label: "회원·인증", also: ["/members"], reads: "staffClaims" },
  // Who suspends a member finds them too, without the claims: the one menu, opened at its other screen.
  { href: "/members", label: "회원·인증", reads: "staffMemberships" },
  { href: "/documents", label: "서류", reads: "staffDocuments" },
  { href: "/inquiries", label: "문의함", reads: "staffInquiries" },
  { href: "/audit", label: "감사 기록", reads: "listAuditEvents" },
  { href: "/staff", label: "권한 설정", reads: "listStaffAccounts" },
];

/** The menus a person may open, by what they can do; of two with one name, the first. */
export function menuFor(can: readonly Operation[]): MenuItem[] {
  const opens = MENU.filter(({ reads }) => !reads || can.includes(reads));
  return opens.filter(({ label }, at) => opens.findIndex((item) => item.label === label) === at);
}

/** Whether the address is one of this menu's screens. */
export function under({ href, also = [] }: MenuItem, pathname: string): boolean {
  return [href, ...also].some((path) => pathname === path || pathname.startsWith(`${path}/`));
}
