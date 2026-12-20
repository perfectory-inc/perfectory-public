import { useQuery } from "@tanstack/react-query";

import type { DawneerClient } from "../api/client";
import { ApiError } from "../api/client";
import { koreaToday, TERMS_KIND_LABEL, TERMS_STATUS_LABEL, type TermsStatus, termsStatuses } from "../lib/terms";

/**
 * The terms versions the member service published, read only. A version is written in the repository
 * (`config/member-consent-terms.contract.json`); its review and approval are that commit's landing, and once published
 * its wording never changes.
 */
export function TermsPage({ client }: { client: DawneerClient }) {
  const versions = useQuery({
    queryKey: ["terms-versions"],
    queryFn: () => client.termsVersions(),
  });
  const statuses = versions.data
    ? termsStatuses(versions.data, koreaToday())
    : new Map<string, TermsStatus>();

  return (
    <section>
      <h1 className="text-xl font-semibold">약관</h1>
      <p className="mt-1 text-sm text-slate-500">
        회원 서비스가 낸 약관 판입니다. 새 판은 저장소에서 쓰고
        검토·승인(병합)으로 게시하며, 게시된 판은 고칠 수 없습니다. 중대한
        변경은 회원에게 다음 로그인 때 다시 묻습니다.
      </p>
      {versions.isPending && (
        <p className="mt-6 text-slate-500">불러오는 중…</p>
      )}
      {versions.isError && (
        <p className="mt-6 text-red-700">
          {versions.error instanceof ApiError
            ? `불러오지 못했습니다 (${versions.error.status})`
            : versions.error.message}
        </p>
      )}
      {versions.data &&
        (versions.data.length === 0 ? (
          <p className="mt-6 text-slate-500">아직 낸 판이 없습니다.</p>
        ) : (
          <table className="mt-6 w-full rounded-lg bg-white text-sm shadow-sm">
            <thead className="text-left text-slate-500">
              <tr>
                <th className="px-3 py-2">종류</th>
                <th className="px-3 py-2">제목</th>
                <th className="px-3 py-2">시행일</th>
                <th className="px-3 py-2">상태</th>
                <th className="px-3 py-2">중대한 변경</th>
                <th className="px-3 py-2">판 id</th>
              </tr>
            </thead>
            <tbody>
              {versions.data.map((version) => (
                <tr
                  key={version.terms_id}
                  className="border-t border-slate-100 align-top"
                >
                  <td className="px-3 py-2">
                    {TERMS_KIND_LABEL[version.kind]}
                  </td>
                  <td className="px-3 py-2">
                    <details>
                      <summary className="cursor-pointer">
                        {version.title}
                      </summary>
                      <div className="mt-2 max-h-96 overflow-y-auto whitespace-pre-wrap text-slate-700">
                        {version.body}
                      </div>
                    </details>
                  </td>
                  <td className="px-3 py-2">{version.effective_from}</td>
                  <td className="px-3 py-2">
                    {
                      TERMS_STATUS_LABEL[
                        statuses.get(version.terms_id) ?? "past"
                      ]
                    }
                  </td>
                  <td className="px-3 py-2">
                    {version.major ? "예(다시 동의)" : "아니요"}
                  </td>
                  <td className="px-3 py-2 font-mono">{version.terms_id}</td>
                </tr>
              ))}
            </tbody>
          </table>
        ))}
    </section>
  );
}
