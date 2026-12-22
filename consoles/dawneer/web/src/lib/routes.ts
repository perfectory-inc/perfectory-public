// The console's menus and where each address goes.

/** The tabs under the 데이터 흐름 graph. A lane's runs and checks are Dagster's own screen. */
export const FLOW_TABS = [
  { id: "freshness", label: "수집·적재 기록" },
  { id: "catalog", label: "데이터 찾기" },
] as const;
export type FlowTab = (typeof FLOW_TABS)[number]["id"];

/** What a link into the flow screen opens: a dataset's panel (`?node=`) or a lane's (`?lane=`). */
export type FlowFocus = { kind: "dataset" | "lane"; id: string };

export type Route =
  | { page: "review-list" }
  | { page: "review-item"; itemId: string }
  | { page: "flow"; tab: FlowTab; focus: FlowFocus | null }
  | { page: "tiles" }
  | { page: "complexes" }
  | { page: "listing-review-list" }
  | { page: "listing-review-item"; listingId: string }
  | { page: "report-list" }
  | { page: "report-item"; reportId: string }
  | { page: "terms" }
  | { page: "office-members" }
  | { page: "inquiry-list" }
  | { page: "inquiry"; inquiryId: string }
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
    const tab = FLOW_TABS.find((candidate) => candidate.id === flow[1])?.id ?? "freshness";
    return { page: "flow", tab, focus: flowFocus(new URLSearchParams(query)) };
  }
  if (target === "/tiles") return { page: "tiles" };
  if (target === "/complexes") return { page: "complexes" };
  if (target === "/listings") return { page: "listing-review-list" };
  const listingId = target.match(/^\/listings\/([0-9a-f-]{36})$/)?.[1];
  if (listingId) return { page: "listing-review-item", listingId };
  if (target === "/reports") return { page: "report-list" };
  const reportId = target.match(/^\/reports\/([0-9a-f-]{36})$/)?.[1];
  if (reportId) return { page: "report-item", reportId };
  if (target === "/terms") return { page: "terms" };
  if (target === "/office-members") return { page: "office-members" };
  if (target === "/inquiries") return { page: "inquiry-list" };
  const inquiryId = target.match(/^\/inquiries\/([0-9A-Za-z-]+)$/)?.[1];
  if (inquiryId) return { page: "inquiry", inquiryId };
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

/** The console's menus; each is a platform's own screen composed here. */
export const MENU = [
  { href: "#/", label: "필지 계보 검토", page: ["review-list", "review-item"] },
  { href: "#/flow", label: "데이터 흐름", page: ["flow"] },
  { href: "#/tiles", label: "지도 타일 발행", page: ["tiles"] },
  { href: "#/complexes", label: "산업단지", page: ["complexes"] },
  { href: "#/listings", label: "매물 검토", page: ["listing-review-list", "listing-review-item"] },
  { href: "#/reports", label: "매물 신고", page: ["report-list", "report-item"] },
  { href: "#/terms", label: "약관", page: ["terms"] },
  { href: "#/office-members", label: "중개사무소 소속", page: ["office-members"] },
  { href: "#/inquiries", label: "문의함", page: ["inquiry-list", "inquiry"] },
  { href: "#/audit", label: "감사 기록", page: ["audit"] },
] as const;
