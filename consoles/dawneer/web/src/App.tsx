import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Result, Toasts } from "@perfectory/ui";
import { useEffect, useMemo, useState } from "react";

import { DawneerClient, loadSession, type SessionInfo, signOut } from "./api/client";
import { menuFor, movedTo, type Right, RIGHTS, resolveRoute } from "./lib/routes";
import { AuditPage } from "./pages/AuditPage";
import { ClaimsPage } from "./pages/ClaimsPage";
import { ComplexesPage } from "./pages/ComplexesPage";
import { DealPage } from "./pages/DealPage";
import { DealSendPage } from "./pages/DealSendPage";
import { DealsPage } from "./pages/DealsPage";
import { DocumentListPage, DocumentPage } from "./pages/DocumentPages";
import { FlowPage } from "./pages/FlowPage";
import { HeldPage } from "./pages/HeldPage";
import { InquiriesPage } from "./pages/InquiryPages";
import { ListingReviewItemPage } from "./pages/ListingReviewItemPage";
import { ListingReviewListPage } from "./pages/ListingReviewListPage";
import { MemberPage } from "./pages/MemberPage";
import { ReportItemPage } from "./pages/ReportItemPage";
import { ReportListPage } from "./pages/ReportListPage";
import { ReviewItemPage } from "./pages/ReviewItemPage";
import { ReviewListPage } from "./pages/ReviewListPage";
import { StaffPage } from "./pages/StaffPage";
import { TalkPage, TalksPage } from "./pages/TalkPages";
import { TalkReportListPage, TalkReportPage } from "./pages/TalkReportPages";
import { TermsPage } from "./pages/TermsPage";
import { Failed } from "./parts/Failed";
import { Frame } from "./parts/Frame";
import { SignedOut, SignIn } from "./parts/Gate";

function useHashRoute(): string {
  const [hash, setHash] = useState(window.location.hash);
  useEffect(() => {
    const onChange = () => setHash(window.location.hash);
    window.addEventListener("hashchange", onChange);
    return () => window.removeEventListener("hashchange", onChange);
  }, []);
  const path = hash.replace(/^#/, "") || "/";
  // An old address (운영 현황, 데이터 카탈로그) is rewritten to where it lives now, without a history entry.
  const moved = movedTo(path);
  useEffect(() => {
    if (moved) window.history.replaceState(null, "", `#${moved}`);
  }, [moved]);
  return moved ?? path;
}

export function App() {
  const session = useQuery({
    queryKey: ["session"],
    queryFn: () => loadSession(),
    // Once, as the session ends.
    refetchInterval: ({ state: { data } }) => (data ? (data.ends_in_seconds + 1) * 1000 : false),
    refetchIntervalInBackground: true,
    // Back from the window they signed in again in.
    refetchOnWindowFocus: "always",
  });
  const queries = useQueryClient();
  const route = useHashRoute();
  // Whose screens these are: they stay behind the notice when the session ends, for that person alone.
  const [held, setHeld] = useState<SessionInfo | null>(null);
  const now = session.data ?? null;
  if (now && now !== held && (!held || held.sub === now.sub)) setHeld(now);
  const another = Boolean(held && now && held.sub !== now.sub);
  useEffect(() => {
    if (another) window.location.reload();
  }, [another]);
  const { csrf } = held ?? {};
  // A session's CSRF value is its identity; the time it has left is not.
  const client = useMemo(() => (held ? new DawneerClient(held) : null), [csrf]);
  useEffect(() => {
    // What was refused while signed out is asked again.
    if (csrf) void queries.refetchQueries({ type: "active", predicate: (query) => query.state.status === "error" });
  }, [csrf, queries]);

  const rights = useQuery({
    queryKey: ["rights", held?.sub],
    queryFn: async () => {
      const answers = await Promise.all(
        RIGHTS.map(async (right) => {
          const [resource = "", action = ""] = right.split("/");
          return client?.mayDo(resource, action);
        }),
      );
      return RIGHTS.filter((_, at) => answers[at]);
    },
    enabled: client !== null,
    staleTime: Number.POSITIVE_INFINITY,
  });
  // Unanswered, the menus stay: the screens behind them ask again and say why they do not open.
  const may = (right: Right) => rights.data?.includes(right) ?? true;

  if (session.isPending || another) return <Result title="불러오는 중이에요" />;
  if (session.isError && !held) {
    return <Failed title="서버에 연결하지 못했어요" why="인터넷 연결을 확인하고 다시 시도해 주세요." query={session} />;
  }
  if (!held || !client) return <SignIn />;

  if (rights.isPending) return <Result title="불러오는 중이에요" />;

  const menu = menuFor(held.roles, may);
  // The first address is the lineage review's; someone who may not open it starts at their own first menu.
  const first = menu.some(({ href }) => href === "#/") ? undefined : menu[0]?.href.slice(1);
  const page = resolveRoute(route === "/" && first ? first : route);
  const current = held;
  const onSignOut = async () => {
    window.location.href = await signOut(current);
  };

  return (
    <>
    {!now && <SignedOut />}
    <div hidden={!now}>
      <Frame
        menu={menu.map(({ href, label, page: pages }) => ({ href, label, current: pages.includes(page.page) }))}
        who={current.name || current.email}
        onSignOut={onSignOut}
      >
        {page.page === "review-item" ? (
          <ReviewItemPage client={client} itemId={page.itemId} me={current.sub} />
        ) : page.page === "flow" ? (
          <FlowPage client={client} tab={page.tab} focus={page.focus} />
        ) : page.page === "complexes" ? (
          <ComplexesPage client={client} complexId={page.complexId} />
        ) : page.page === "listing-review-list" ? (
          <ListingReviewListPage client={client} />
        ) : page.page === "listing-review-item" ? (
          <ListingReviewItemPage key={page.listingId} client={client} listingId={page.listingId} />
        ) : page.page === "report-list" ? (
          <ReportListPage client={client} />
        ) : page.page === "report-item" ? (
          <ReportItemPage key={page.reportId} client={client} listingId={page.listingId} reportId={page.reportId} />
        ) : page.page === "talk-report-list" ? (
          <TalkReportListPage client={client} />
        ) : page.page === "talk-report" ? (
          <TalkReportPage key={page.reportId} client={client} reportId={page.reportId} />
        ) : page.page === "terms" ? (
          <TermsPage client={client} me={current.sub} />
        ) : page.page === "deals" ? (
          <DealsPage client={client} me={current} />
        ) : page.page === "deal" ? (
          <DealPage key={page.requestId} client={client} requestId={page.requestId} me={current} />
        ) : page.page === "deal-send" ? (
          <DealSendPage key={page.requestId} client={client} requestId={page.requestId} me={current} />
        ) : page.page === "held" ? (
          <HeldPage client={client} me={current} />
        ) : page.page === "talks" ? (
          <TalksPage client={client} me={current} />
        ) : page.page === "talk" ? (
          <TalkPage key={page.conversationId} client={client} conversationId={page.conversationId} me={current} />
        ) : page.page === "staff" ? (
          <StaffPage client={client} />
        ) : page.page === "claims" ? (
          <ClaimsPage client={client} claimId={page.claimId} />
        ) : page.page === "members" ? (
          <MemberPage client={client} opened={page.memberId} me={current} />
        ) : page.page === "document-list" ? (
          <DocumentListPage client={client} query={page.query} />
        ) : page.page === "document" ? (
          <DocumentPage key={page.documentId} client={client} documentId={page.documentId} />
        ) : page.page === "inquiries" ? (
          <InquiriesPage client={client} inquiryId={page.inquiryId} />
        ) : page.page === "audit" ? (
          <AuditPage
            key={`${page.actor}/${page.objectType}/${page.objectId}`}
            client={client}
            actor={page.actor}
            objectType={page.objectType}
            objectId={page.objectId}
          />
        ) : (
          <ReviewListPage client={client} />
        )}
      </Frame>
    </div>
    <Toasts />
    </>
  );
}
