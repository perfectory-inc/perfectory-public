// The console's menus and where each address goes.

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
  return `#/flow/${tab}${focus ? `?${focus.kind === "lane" ? "lane" : "node"}=${encodeURIComponent(focus.id)}` : ""}`;
}

export type Route =
  | { page: "review-list" }
  | { page: "review-item"; itemId: string }
  | { page: "flow"; tab: FlowTab; focus: FlowFocus | null }
  | { page: "complexes"; complexId: string | null }
  | { page: "listing-review-list" }
  | { page: "listing-review-item"; listingId: string }
  | { page: "report-list" }
  | { page: "report-item"; listingId: string; reportId: string }
  | { page: "talk-report-list" }
  | { page: "talk-report"; reportId: string }
  | { page: "terms" }
  | { page: "claims"; claimId: string | null }
  | { page: "members"; memberId: string | null }
  | { page: "document-list"; query: string }
  | { page: "document"; documentId: string }
  | { page: "inquiries"; inquiryId: string | null }
  | { page: "deals" }
  | { page: "deal"; requestId: string }
  | { page: "deal-send"; requestId: string }
  | { page: "held" }
  | { page: "talks" }
  | { page: "talk"; conversationId: string }
  | { page: "staff" }
  | { page: "audit"; actor: string | null; objectType: string | null; objectId: string | null };

/** Addresses that moved, and where they live now; an old link must still land somewhere. */
const MOVED: Record<string, string> = {
  "/operations": "/flow",
  "/catalog": "/flow/catalog",
};

/** Where `path` (the hash without `#`) now lives, or null when it has not moved. */
export function movedTo(path: string): string | null {
  return MOVED[path] ?? null;
}

export function resolveRoute(path: string): Route {
  const [bare = "", query = ""] = path.split("?", 2);
  const target = movedTo(bare) ?? bare;
  const itemId = target.match(/^\/items\/([0-9a-f-]{36})$/)?.[1];
  if (itemId) return { page: "review-item", itemId };
  const flow = target.match(/^\/flow(?:\/([a-z]+))?$/);
  if (flow) {
    const tab = FLOW_TABS.find((candidate) => candidate.id === flow[1])?.id ?? "status";
    return { page: "flow", tab, focus: flowFocus(new URLSearchParams(query)) };
  }
  const complex = target.match(/^\/complexes(?:\/([0-9a-f-]{36}))?$/);
  if (complex) return { page: "complexes", complexId: complex[1] ?? null };
  if (target === "/listings") return { page: "listing-review-list" };
  const listingId = target.match(/^\/listings\/([0-9a-f-]{36})$/)?.[1];
  if (listingId) return { page: "listing-review-item", listingId };
  if (target === "/reports") return { page: "report-list" };
  const report = target.match(/^\/reports\/([0-9a-f-]{36})\/([0-9a-f-]{36})$/);
  if (report?.[1] && report[2]) return { page: "report-item", listingId: report[1], reportId: report[2] };
  if (target === "/talk-reports") return { page: "talk-report-list" };
  const talkReport = target.match(/^\/talk-reports\/([0-9a-f-]{36})$/)?.[1];
  if (talkReport) return { page: "talk-report", reportId: talkReport };
  if (target === "/terms") return { page: "terms" };
  const claim = target.match(/^\/claims(?:\/([0-9a-f-]{36}))?$/);
  if (claim) return { page: "claims", claimId: claim[1] ?? null };
  const member = target.match(/^\/members(?:\/([0-9a-f-]{36}))?$/);
  if (member) return { page: "members", memberId: member[1] ?? null };
  if (target === "/documents") return { page: "document-list", query };
  const documentId = target.match(/^\/documents\/([0-9a-f-]{36})$/)?.[1];
  if (documentId) return { page: "document", documentId };
  if (target === "/inquiries") return { page: "inquiries", inquiryId: null };
  const inquiryId = target.match(/^\/inquiries\/([0-9A-Za-z-]+)$/)?.[1];
  if (inquiryId) return { page: "inquiries", inquiryId };
  if (target === "/deals") return { page: "deals" };
  if (target === "/held") return { page: "held" };
  if (target === "/talks") return { page: "talks" };
  const conversationId = target.match(/^\/talks\/([0-9a-f-]{36})$/)?.[1];
  if (conversationId) return { page: "talk", conversationId };
  const deal = target.match(/^\/deals\/([0-9a-f-]{36})(\/send)?$/);
  if (deal?.[1]) return { page: deal[2] ? "deal-send" : "deal", requestId: deal[1] };
  if (target === "/staff") return { page: "staff" };
  if (target === "/audit") return { page: "audit", actor: null, objectType: null, objectId: null };
  const actor = target.match(/^\/audit\/actor\/([0-9a-f-]{36}|me)$/)?.[1];
  if (actor) return { page: "audit", actor, objectType: null, objectId: null };
  const object = target.match(/^\/audit\/object\/([a-z_]+)\/(.+)$/);
  if (object?.[1] && object[2]) {
    const objectId = safeDecode(object[2]);
    if (objectId) return { page: "audit", actor: null, objectType: object[1], objectId };
  }
  return { page: "review-list" };
}

/** A path segment decoded, or null when it is not valid percent-encoding. */
function safeDecode(segment: string): string | null {
  try {
    return decodeURIComponent(segment);
  } catch {
    return null;
  }
}

function flowFocus(params: URLSearchParams): FlowFocus | null {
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
  page: readonly Route["page"][];
  /** One of these roles opens the route the screen reads first; routes.test.ts holds them to the API's own document. */
  roles?: readonly string[];
  /** The identity service answers for this one. */
  right?: Right;
}

/** The console's menus; each is a platform's own screen composed here. One that names nothing is every staff member's. */
export const MENU: readonly MenuItem[] = [
  { href: "#/deals", label: "의뢰", page: ["deals", "deal", "deal-send", "held", "talks", "talk"], roles: ["Admin", "DealAgent"] },
  { href: "#/", label: "필지 계보 검토", page: ["review-list", "review-item"], right: "foundation.lineage/review" },
  { href: "#/flow", label: "데이터 흐름", page: ["flow"], right: "foundation.metadata/read" },
  { href: "#/complexes", label: "산업단지", page: ["complexes"] },
  { href: "#/listings", label: "매물 검토", page: ["listing-review-list", "listing-review-item"], roles: ["Admin", "Operator"] },
  { href: "#/reports", label: "매물 신고", page: ["report-list", "report-item"], roles: ["Admin", "Operator"] },
  { href: "#/talk-reports", label: "대화 신고", page: ["talk-report-list", "talk-report"], roles: ["Admin", "Operator"] },
  { href: "#/terms", label: "약관", page: ["terms"], roles: ["Admin", "Operator"] },
  { href: "#/claims", label: "회원·인증", page: ["claims", "members"], roles: ["BrokerVerifier"] },
  // Who suspends a member finds them too, without the claims: the one menu, opened at its other screen.
  { href: "#/members", label: "회원·인증", page: ["members"], roles: ["Admin", "BrokerVerifier", "Operator"] },
  { href: "#/documents", label: "서류", page: ["document-list", "document"], roles: ["BrokerVerifier"] },
  { href: "#/inquiries", label: "문의함", page: ["inquiries"], roles: ["Admin", "Operator"] },
  { href: "#/audit", label: "감사 기록", page: ["audit"], right: "foundation.operations/audit_read" },
  { href: "#/staff", label: "권한 설정", page: ["staff"], roles: ["Admin"] },
];

export const RIGHTS: readonly Right[] = MENU.flatMap(({ right }) => right ?? []);

/** The menus a person may open, by the roles they hold and what the identity service said they may do; of two with one name, the first. */
export function menuFor(roles: readonly string[], may: (right: Right) => boolean): MenuItem[] {
  const opens = MENU.filter((item) => (item.right ? may(item.right) : !item.roles || item.roles.some((role) => roles.includes(role))));
  return opens.filter(({ label }, at) => opens.findIndex((item) => item.label === label) === at);
}
