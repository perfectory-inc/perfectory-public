// The console's menus and the flow screen's addresses.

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

/** What a data route asks the identity service about a person: `<resource>/<action>`. */
export type Right = "foundation.lineage/review" | "foundation.metadata/read" | "foundation.operations/audit_read";

interface MenuItem {
  href: string;
  label: string;
  /** The other screens of this menu, by their addresses. */
  also?: readonly string[];
  /** One of these roles opens the route the screen reads first; routes.test.ts holds them to the API's own document. */
  roles?: readonly string[];
  /** The identity service answers for this one. */
  right?: Right;
}

/** The console's menus; each is a platform's own screen composed here. One that names nothing is every staff member's. */
export const MENU: readonly MenuItem[] = [
  { href: "/deals", label: "의뢰", also: ["/held", "/talks"], roles: ["Admin", "DealAgent"] },
  { href: "/lineage", label: "필지 계보 검토", right: "foundation.lineage/review" },
  { href: "/flow", label: "데이터 흐름", right: "foundation.metadata/read" },
  { href: "/complexes", label: "산업단지" },
  { href: "/listings", label: "매물 검토", roles: ["Admin", "Operator"] },
  { href: "/reports", label: "매물 신고", roles: ["Admin", "Operator"] },
  { href: "/talk-reports", label: "대화 신고", roles: ["Admin", "Operator"] },
  { href: "/terms", label: "약관", roles: ["Admin", "Operator"] },
  { href: "/claims", label: "회원·인증", also: ["/members"], roles: ["BrokerVerifier"] },
  // Who suspends a member finds them too, without the claims: the one menu, opened at its other screen.
  { href: "/members", label: "회원·인증", roles: ["Admin", "BrokerVerifier", "Operator"] },
  { href: "/documents", label: "서류", roles: ["BrokerVerifier"] },
  { href: "/inquiries", label: "문의함", roles: ["Admin", "Operator"] },
  { href: "/audit", label: "감사 기록", right: "foundation.operations/audit_read" },
  { href: "/staff", label: "권한 설정", roles: ["Admin"] },
];

export const RIGHTS: readonly Right[] = MENU.flatMap(({ right }) => right ?? []);

/** The menus a person may open, by the roles they hold and what the identity service said they may do; of two with one name, the first. */
export function menuFor(roles: readonly string[], may: (right: Right) => boolean): MenuItem[] {
  const opens = MENU.filter((item) => (item.right ? may(item.right) : !item.roles || item.roles.some((role) => roles.includes(role))));
  return opens.filter(({ label }, at) => opens.findIndex((item) => item.label === label) === at);
}

/** Whether the address is one of this menu's screens. */
export function under({ href, also = [] }: MenuItem, pathname: string): boolean {
  return [href, ...also].some((path) => pathname === path || pathname.startsWith(`${path}/`));
}
