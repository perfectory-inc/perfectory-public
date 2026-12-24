import { useQuery } from "@tanstack/react-query";
import { useState } from "react";

import type { DawneerClient, StaffInquiry, StaffInquiryPage } from "../api/client";
import { ApiError } from "../api/client";

type Head = StaffInquiryPage["inquiries"][number];

const BLOCKED: Record<NonNullable<StaffInquiry["blocked"]>, string> = {
  virus: "바이러스 검사를 통과하지 못해 내용을 열지 않습니다.",
  too_large: "10MB보다 커서 내용을 열지 않습니다.",
};

function refusal(error: Error): string {
  if (!(error instanceof ApiError)) return error.message;
  if (error.status === 403) return "문의함을 볼 권한이 없습니다.";
  if (error.status === 404) return "없는 메일이거나 보관 기간(3년)이 지났습니다.";
  if (error.status === 503) return "문의함이 아직 설정되지 않았습니다.";
  return error.message;
}

/** A reply in the staff member's own mail program. The address is a stranger's: nothing in it may add a header. */
const replyTo = (address: string, subject: string | null) =>
  `mailto:${encodeURIComponent(address).replace("%40", "@")}?subject=${encodeURIComponent(`Re: ${subject ?? ""}`)}`;

const sender = (mail: Head) =>
  mail.from_name ? `${mail.from_name} <${mail.from_address ?? "주소 없음"}>` : (mail.from_address ?? "보낸 사람 없음");

const kilobytes = (bytes: number) => `${Math.ceil(bytes / 1024).toLocaleString("ko-KR")}KB`;

function Mark({ children }: { children: string }) {
  return <span className="mr-2 rounded bg-amber-100 px-1.5 py-0.5 text-xs text-amber-900">{children}</span>;
}

/** Customers' mails to the inquiry address, newest first, page by page. */
export function InquiryListPage({ client }: { client: DawneerClient }) {
  const [cursors, setCursors] = useState<string[]>([]);
  const cursor = cursors.at(-1);
  const page = useQuery({
    queryKey: ["staff-inquiries", cursor ?? ""],
    queryFn: () => client.staffInquiries(cursor),
  });
  const next = page.data?.next_before;

  return (
    <section>
      <h1 className="text-xl font-semibold">문의함</h1>
      <p className="mt-1 text-sm text-slate-500">
        고객이 문의 주소로 보낸 메일을 새것부터 봅니다. 받은 날부터 3년 뒤 지워지며, 누가 보았는지 감사 기록에 남습니다.
        답장은 회사 메일로 합니다.
      </p>
      {page.isPending && <p className="mt-6 text-slate-500">불러오는 중…</p>}
      {page.isError && <p className="mt-6 text-red-700">{refusal(page.error)}</p>}
      {page.data?.inquiries.length === 0 && <p className="mt-6 text-slate-500">받은 문의가 없습니다.</p>}
      {page.data && page.data.inquiries.length > 0 && (
        <table className="mt-6 w-full rounded-lg bg-white text-sm shadow-sm">
          <thead className="text-left text-slate-500">
            <tr>
              <th className="px-3 py-2">받은 때</th>
              <th className="px-3 py-2">보낸 사람</th>
              <th className="px-3 py-2">제목</th>
            </tr>
          </thead>
          <tbody>
            {page.data.inquiries.map((mail) => (
              <tr key={mail.inquiry_id} className="border-t border-slate-100 hover:bg-slate-50">
                <td className="whitespace-nowrap px-3 py-2">{new Date(mail.received_at).toLocaleString("ko-KR")}</td>
                <td className="max-w-xs truncate px-3 py-2">{sender(mail)}</td>
                <td className="max-w-xl truncate px-3 py-2">
                  {mail.spam && <Mark>스팸</Mark>}
                  {mail.blocked === "virus" && <Mark>바이러스 의심</Mark>}
                  <a href={`#/inquiries/${mail.inquiry_id}`} className="text-blue-700 hover:underline">
                    {mail.subject || "(제목 없음)"}
                  </a>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {page.data && (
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
            disabled={!next}
            onClick={() => next && setCursors([...cursors, next])}
            className="rounded border border-slate-300 px-3 py-1 text-sm disabled:opacity-40"
          >
            다음
          </button>
        </div>
      )}
    </section>
  );
}

/** One customer's mail, as text alone. */
export function InquiryPage({ client, inquiryId }: { client: DawneerClient; inquiryId: string }) {
  const mail = useQuery({
    queryKey: ["staff-inquiry", inquiryId],
    queryFn: () => client.staffInquiry(inquiryId),
    // Every read is one audit event: only opening the mail reads it, not a window coming back.
    refetchOnWindowFocus: false,
  });

  return (
    <section>
      <a href="#/inquiries" className="text-sm text-blue-700 hover:underline">
        ← 문의함
      </a>
      {mail.isPending && <p className="mt-6 text-slate-500">불러오는 중…</p>}
      {mail.isError && <p className="mt-6 text-red-700">{refusal(mail.error)}</p>}
      {mail.data && (
        <article className="mt-4 rounded-lg bg-white p-6 shadow-sm">
          <h1 className="text-xl font-semibold">
            {mail.data.spam && <Mark>스팸</Mark>}
            {mail.data.subject || "(제목 없음)"}
          </h1>
          <p className="mt-1 text-sm text-slate-500">
            {sender(mail.data)} · {new Date(mail.data.received_at).toLocaleString("ko-KR")}
          </p>
          {mail.data.from_address && (
            <p className="mt-2 text-sm text-slate-500">
              회사 메일로 답해 주세요:{" "}
              <a
                href={replyTo(mail.data.from_address, mail.data.subject)}
                className="text-blue-700 hover:underline"
              >
                {mail.data.from_address}
              </a>
              . 회원의 이메일과 같다는 것만으로 본인이라고 보지 마세요.
            </p>
          )}
          {mail.data.blocked ? (
            <p className="mt-6 text-red-700">{BLOCKED[mail.data.blocked]}</p>
          ) : (
            <p className="mt-6 whitespace-pre-wrap break-words text-sm">{mail.data.text ?? "(본문 없음)"}</p>
          )}
          {mail.data.attachments.length > 0 && (
            <>
              <h2 className="mt-6 text-sm font-semibold">첨부 (이름과 크기만 보입니다)</h2>
              <ul className="mt-1 text-sm text-slate-600">
                {mail.data.attachments.map((file, index) => (
                  <li key={`${index}-${file.name}`}>
                    {file.name ?? "이름 없음"} ({kilobytes(file.size_bytes)})
                  </li>
                ))}
              </ul>
            </>
          )}
        </article>
      )}
    </section>
  );
}
