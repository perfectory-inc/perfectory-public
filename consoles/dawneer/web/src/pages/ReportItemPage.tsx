import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import type { DawneerClient, ListingReport, ReportDecision, ReviewReport } from "../api/client";
import { ApiError } from "../api/client";
import { ConfirmAction } from "../components/ConfirmAction";
import {
  DECISION_LABEL,
  decisionEffects,
  decisionOutcome,
  decisionReady,
  decisionRequest,
  REPORT_REASON_LABEL,
  RESTRICT_DAYS,
  type RestrictDays,
  reportRefusal,
} from "../lib/listingReport";
import { CATEGORY_LABEL, descriptionText, LISTING_STATUS_LABEL, priceText } from "../lib/listingReview";

const message = (error: unknown) =>
  error instanceof ApiError ? reportRefusal(error.status, error.message) : String((error as Error)?.message ?? error);

const when = (at: string) => new Date(at).toLocaleString("ko-KR");

/** One report: what the member said, the listing as it stands, its other reports, and the one decision. */
export function ReportItemPage({ client, reportId }: { client: DawneerClient; reportId: string }) {
  const queries = useQueryClient();
  const view = useQuery({
    queryKey: ["review-report", reportId],
    queryFn: () => client.reviewReport(reportId),
  });
  const [decision, setDecision] = useState<ReportDecision["decision"]>("dismiss");
  const [note, setNote] = useState("");
  const [days, setDays] = useState<RestrictDays>(RESTRICT_DAYS[0] ?? 7);
  const [notice, setNotice] = useState<string | null>(null);
  const decide = useMutation({
    mutationFn: () => client.decideReport(reportId, decisionRequest(decision, note, days)),
    onSuccess: (next: ReviewReport) => {
      const before = queries.getQueryData<ReviewReport>(["review-report", reportId])?.listing?.status;
      queries.setQueryData(["review-report", reportId], next);
      void queries.invalidateQueries({ queryKey: ["review-reports"] });
      setNotice(decisionOutcome(decision, before, next.listing?.status));
      setNote("");
    },
    onError: (e) => setNotice(message(e)),
  });

  if (view.isPending) return <p className="text-slate-500">불러오는 중…</p>;
  if (view.isError) return <p className="text-red-700">{message(view.error)}</p>;
  const { report, listing, other_reports: others, owner_restrictions: restrictions } = view.data;
  const open = report.decision === null;
  const now = Date.now();
  const restricted =
    restrictions
      .filter((r) => Date.parse(r.until) > now)
      .map((r) => `${when(r.until)}까지`)
      .join(", ") || "없음";

  return (
    <section className="space-y-6">
      <div>
        <a href="#/reports" className="text-sm text-blue-700 hover:underline">
          ← 매물 신고
        </a>
        <h1 className="mt-2 text-xl font-semibold">{REPORT_REASON_LABEL[report.reason]}</h1>
        <p className="text-sm text-slate-600">
          {when(report.reported_at)} · 신고한 판 {report.listing_version} · 이 매물의 신고 {report.reports_of_listing}건
        </p>
      </div>

      <dl className="grid grid-cols-[10rem_1fr] gap-x-4 gap-y-2 rounded-lg bg-white p-4 text-sm shadow-sm">
        <dt className="text-slate-500">신고자 메모</dt>
        <dd className="whitespace-pre-line">{report.memo ?? "—"}</dd>
        <dt className="text-slate-500">신고자</dt>
        <dd className="font-mono">{report.reporter_member_id}</dd>
        <dt className="text-slate-500">소유자</dt>
        <dd className="font-mono">{report.owner_member_id ?? "—"}</dd>
        <dt className="text-slate-500">사무소</dt>
        <dd className="font-mono">{report.brokerage_id ?? "—"}</dd>
        <dt className="text-slate-500">소유자 게시 제한</dt>
        <dd>{restricted}</dd>
      </dl>

      <div className="space-y-2 rounded-lg bg-white p-4 text-sm shadow-sm">
        <h2 className="font-semibold">매물</h2>
        {listing ? (
          <>
            <p>
              <a href={`#/listings/${listing.listing_id}`} className="text-blue-700 hover:underline">
                {(listing.category && CATEGORY_LABEL[listing.category]) ?? "매물"} · {priceText(listing)}
              </a>{" "}
              <span className="text-slate-500">
                {LISTING_STATUS_LABEL[listing.status]} · 판 {listing.version}
              </span>
            </p>
            <p className="font-mono text-slate-600">{listing.primary_pnu ?? "—"}</p>
            <p className="whitespace-pre-line text-slate-700">{descriptionText(listing.description) || "—"}</p>
          </>
        ) : (
          <p className="text-slate-500">매물이 보관 기간이 끝나 지워졌습니다.</p>
        )}
      </div>

      {others.length > 0 && (
        <div className="space-y-2 rounded-lg bg-white p-4 text-sm shadow-sm">
          <h2 className="font-semibold">같은 매물의 다른 신고</h2>
          <ul className="space-y-1">
            {others.map((other) => (
              <li key={other.report_id}>
                <a href={`#/reports/${other.report_id}`} className="text-blue-700 hover:underline">
                  {when(other.reported_at)}
                </a>{" "}
                {REPORT_REASON_LABEL[other.reason]} · {decided(other)}
              </li>
            ))}
          </ul>
        </div>
      )}

      <div className="space-y-3 rounded-lg bg-white p-4 shadow-sm">
        <h2 className="font-semibold">결정</h2>
        {open ? (
          <>
            <div className="flex flex-wrap gap-4 text-sm">
              {(Object.keys(DECISION_LABEL) as ReportDecision["decision"][]).map((choice) => (
                <label key={choice} className="flex items-center gap-1">
                  <input
                    type="radio"
                    name="decision"
                    checked={decision === choice}
                    onChange={() => setDecision(choice)}
                  />
                  {DECISION_LABEL[choice]}
                </label>
              ))}
            </div>
            {decision === "restrict" && (
              <label className="block text-sm">
                <span className="text-slate-500">기간</span>
                <select
                  className="ml-2 rounded border border-slate-300 p-1"
                  value={days}
                  onChange={(e) => setDays(Number(e.target.value) as RestrictDays)}
                >
                  {RESTRICT_DAYS.map((d) => (
                    <option key={d} value={d}>
                      {d}일
                    </option>
                  ))}
                </select>
              </label>
            )}
            <label className="block text-sm">
              <span className="text-slate-500">
                메모 (기각 말고는 필수, 감사 기록에 남고 신고자·소유자에게는 보이지 않습니다)
              </span>
              <textarea
                className="mt-1 w-full rounded border border-slate-300 p-2"
                rows={3}
                maxLength={2000}
                value={note}
                onChange={(e) => setNote(e.target.value)}
              />
            </label>
            <ConfirmAction
              label={DECISION_LABEL[decision]}
              title={`신고 처리: ${DECISION_LABEL[decision]}${decision === "restrict" ? ` ${days}일` : ""}`}
              now={[
                ["신고 까닭", REPORT_REASON_LABEL[report.reason]],
                ["매물", listing ? `${LISTING_STATUS_LABEL[listing.status]} · 판 ${listing.version}` : "지워짐"],
                ["신고한 판", `판 ${report.listing_version}`],
                ["소유자 게시 제한", restricted],
                ["메모", note.trim() || "없음"],
              ]}
              effects={decisionEffects(decision, days, listing?.status)}
              disabled={decide.isPending || !decisionReady(decision, note)}
              onConfirm={() => {
                setNotice(null);
                decide.mutate();
              }}
              className="rounded bg-slate-900 px-4 py-1.5 text-sm text-white disabled:opacity-40"
            />
          </>
        ) : (
          <p className="text-sm">{decided(report)}</p>
        )}
        {notice && <p className="text-sm">{notice}</p>}
      </div>
    </section>
  );
}

/** A report's decision in one line, or that it waits. */
function decided(report: ListingReport): string {
  const d = report.decision;
  if (!d) return "결정 대기";
  const until = d.restrict_until ? ` (${when(d.restrict_until)}까지)` : "";
  const note = d.note ? ` — ${d.note}` : "";
  return `${DECISION_LABEL[d.decision]}${until} · ${when(d.decided_at)} · ${d.decided_by}${note}`;
}
