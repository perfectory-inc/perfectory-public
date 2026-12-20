import { useQuery } from "@tanstack/react-query";
import { useState } from "react";

import type { DawneerClient } from "../api/client";
import { ApiError } from "../api/client";
import { REPORT_REASON_LABEL, reportRefusal } from "../lib/listingReport";

/** Members' reports waiting for a decision, oldest first, page by page. */
export function ReportListPage({ client }: { client: DawneerClient }) {
  const [cursors, setCursors] = useState<string[]>([]);
  const cursor = cursors.at(-1);
  const page = useQuery({
    queryKey: ["review-reports", cursor ?? ""],
    queryFn: () => client.reviewReports(cursor),
  });

  return (
    <section>
      <h1 className="text-xl font-semibold">매물 신고</h1>
      <p className="mt-1 text-sm text-slate-500">
        회원이 신고한 매물을 오래된 것부터 봅니다. 기각하거나 매물을 내리고, 소유자에게 경고하거나 게시를 막습니다.
      </p>
      {page.isPending && <p className="mt-6 text-slate-500">불러오는 중…</p>}
      {page.isError && (
        <p className="mt-6 text-red-700">
          {page.error instanceof ApiError ? reportRefusal(page.error.status, page.error.message) : page.error.message}
        </p>
      )}
      {page.data && (
        <>
          {page.data.reports.length === 0 ? (
            <p className="mt-6 text-slate-500">결정을 기다리는 신고가 없습니다.</p>
          ) : (
            <table className="mt-6 w-full rounded-lg bg-white text-sm shadow-sm">
              <thead className="text-left text-slate-500">
                <tr>
                  <th className="px-3 py-2">신고</th>
                  <th className="px-3 py-2">사유</th>
                  <th className="px-3 py-2">이 매물의 신고</th>
                  <th className="px-3 py-2">메모</th>
                </tr>
              </thead>
              <tbody>
                {page.data.reports.map((report) => (
                  <tr key={report.report_id} className="border-t border-slate-100 hover:bg-slate-50">
                    <td className="px-3 py-2">
                      <a href={`#/reports/${report.report_id}`} className="text-blue-700 hover:underline">
                        {new Date(report.reported_at).toLocaleString("ko-KR")}
                      </a>
                    </td>
                    <td className="px-3 py-2">{REPORT_REASON_LABEL[report.reason]}</td>
                    <td className="px-3 py-2">{report.reports_of_listing}건</td>
                    <td className="max-w-md truncate px-3 py-2 text-slate-600">{report.memo ?? "—"}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          <div className="mt-4 flex gap-2">
            <button
              type="button"
              disabled={cursors.length === 0}
              onClick={() => setCursors(cursors.slice(0, -1))}
              className="rounded border border-slate-300 px-3 py-1 text-sm disabled:opacity-40"
            >
              이전
            </button>
            <button
              type="button"
              disabled={!page.data.next_cursor}
              onClick={() => page.data.next_cursor && setCursors([...cursors, page.data.next_cursor])}
              className="rounded border border-slate-300 px-3 py-1 text-sm disabled:opacity-40"
            >
              다음
            </button>
          </div>
        </>
      )}
    </section>
  );
}
