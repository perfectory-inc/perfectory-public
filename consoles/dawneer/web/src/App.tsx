import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useMemo, useState } from "react";

import { DawneerClient, loadSession, type SessionInfo, signOut } from "./api/client";
import { SignedOut } from "./components/SignedOut";
import { MENU, movedTo, resolveRoute } from "./lib/routes";
import { AuditPage } from "./pages/AuditPage";
import { ClaimsPage } from "./pages/ClaimsPage";
import { ComplexesPage } from "./pages/ComplexesPage";
import { DocumentListPage, DocumentPage } from "./pages/DocumentPages";
import { FlowPage } from "./pages/FlowPage";
import { InquiryListPage, InquiryPage } from "./pages/InquiryPages";
import { ListingReviewItemPage } from "./pages/ListingReviewItemPage";
import { ListingReviewListPage } from "./pages/ListingReviewListPage";
import { MemberPage } from "./pages/MemberPage";
import { ReportItemPage } from "./pages/ReportItemPage";
import { ReportListPage } from "./pages/ReportListPage";
import { ReviewItemPage } from "./pages/ReviewItemPage";
import { ReviewListPage } from "./pages/ReviewListPage";
import { TermsPage } from "./pages/TermsPage";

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

  if (session.isPending || another) return <p className="p-8 text-slate-500">불러오는 중…</p>;
  if (session.isError && !held) return <p className="p-8 text-red-700">서버에 연결할 수 없습니다: {session.error.message}</p>;
  if (!held || !client) {
    return (
      <main className="mx-auto mt-32 max-w-sm rounded-xl border border-slate-200 bg-white p-8 text-center shadow-sm">
        <h1 className="text-2xl font-semibold">더니어</h1>
        <p className="mt-2 text-sm text-slate-500">직원 통합 콘솔</p>
        <a
          href="/auth/login"
          className="mt-6 inline-block w-full rounded-lg bg-slate-900 px-4 py-2 text-white hover:bg-slate-700"
        >
          로그인
        </a>
      </main>
    );
  }

  const page = resolveRoute(route);
  const current = held;
  const onSignOut = async () => {
    window.location.href = await signOut(current);
  };

  return (
    <>
    {!now && <SignedOut />}
    <div className="min-h-screen" hidden={!now}>
      <header className="border-b border-slate-200 bg-white">
        <div className="mx-auto flex max-w-[1600px] flex-wrap items-center justify-between gap-x-6 gap-y-2 px-4 py-3 sm:px-6">
          <nav className="flex flex-wrap items-center gap-x-6 gap-y-1 whitespace-nowrap">
            <a href="#/" className="text-lg font-semibold">
              더니어
            </a>
            {MENU.map((item) => (
              <a
                key={item.href}
                href={item.href}
                className={`text-sm hover:text-slate-900 ${(item.page as readonly string[]).includes(page.page) ? "font-semibold text-slate-900" : "text-slate-600"}`}
              >
                {item.label}
              </a>
            ))}
          </nav>
          <div className="flex items-center gap-3 whitespace-nowrap text-sm">
            <span className="text-slate-600">{current.name || current.email}</span>
            <button type="button" onClick={onSignOut} className="rounded border border-slate-300 px-3 py-1 hover:bg-slate-100">
              로그아웃
            </button>
          </div>
        </div>
      </header>
      <main className="mx-auto max-w-[1600px] px-4 py-6 sm:px-6">
        {page.page === "review-item" ? (
          <ReviewItemPage client={client} itemId={page.itemId} me={current.sub} />
        ) : page.page === "flow" ? (
          <FlowPage client={client} tab={page.tab} focus={page.focus} />
        ) : page.page === "complexes" ? (
          <ComplexesPage client={client} />
        ) : page.page === "listing-review-list" ? (
          <ListingReviewListPage client={client} />
        ) : page.page === "listing-review-item" ? (
          <ListingReviewItemPage key={page.listingId} client={client} listingId={page.listingId} />
        ) : page.page === "report-list" ? (
          <ReportListPage client={client} />
        ) : page.page === "report-item" ? (
          <ReportItemPage key={page.reportId} client={client} reportId={page.reportId} />
        ) : page.page === "terms" ? (
          <TermsPage client={client} me={current.sub} />
        ) : page.page === "claims" ? (
          <ClaimsPage client={client} claimId={page.claimId} />
        ) : page.page === "members" ? (
          <MemberPage client={client} opened={page.memberId} />
        ) : page.page === "document-list" ? (
          <DocumentListPage client={client} query={page.query} />
        ) : page.page === "document" ? (
          <DocumentPage key={page.documentId} client={client} documentId={page.documentId} />
        ) : page.page === "inquiry-list" ? (
          <InquiryListPage client={client} />
        ) : page.page === "inquiry" ? (
          <InquiryPage key={page.inquiryId} client={client} inquiryId={page.inquiryId} />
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
      </main>
    </div>
    </>
  );
}
