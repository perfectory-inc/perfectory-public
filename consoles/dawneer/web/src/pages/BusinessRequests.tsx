import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import type {
	BusinessRequest,
	DawneerClient,
	StaffBusinessCertificate,
} from "../api/client";

/** Why a claim waits for staff. */
const OUTCOME_LABEL: Record<BusinessRequest["outcome"], string> = {
	represented: "다른 대표 있음",
	address_unchecked: "주소 확인 못 함",
	named_in_building: "같은 건물 중개사무소 대표",
	delegated: "회사 담당자(위임장·인감증명서)",
};

/** What an agent's documents are called. */
const DOCUMENT_LABEL: Record<string, string> = {
	power_of_attorney: "위임장",
	seal_certificate: "인감증명서",
};

/** 123-45-67890. */
function businessNo(no: string): string {
	return no.length === 10
		? `${no.slice(0, 3)}-${no.slice(3, 5)}-${no.slice(5)}`
		: no;
}

type Evidence = StaffBusinessCertificate["evidence"][number];

const FIELD_LABEL: Record<Evidence["field"], string> = {
	business_no: "등록번호",
	trade_name: "상호",
	start_date: "개업일",
	address: "소재지",
	sectors: "업태",
	items: "종목",
};

/** Where on the photo each field was read: numbered boxes over the picture (ratios of the page, as Textract gives them),
 * and each box's field, what it read and how sure (%). A PDF shows the list alone. */
function Readings({ certificate }: { certificate: StaffBusinessCertificate }) {
	if (certificate.evidence.length === 0) return null;
	const percent = (ratio: number) => `${ratio * 100}%`;
	return (
		<figure className="mt-2 flex flex-col gap-1">
			{certificate.media_type !== "application/pdf" && (
				<div className="relative max-w-xl">
					<img
						src={certificate.url}
						alt="사업자등록증 사진"
						className="block w-full"
					/>
					{certificate.evidence.map((e, at) => (
						<span
							// biome-ignore lint/suspicious/noArrayIndexKey: a read-only list; the same field can come twice
							key={`${e.field}-${at}`}
							aria-hidden="true"
							className="absolute border-2 border-red-600 text-xs text-red-700"
							style={{
								left: percent(e.left),
								top: percent(e.top),
								width: percent(e.width),
								height: percent(e.height),
							}}
						>
							<span className="absolute -top-4 left-0 bg-white px-0.5">
								{at + 1}
							</span>
						</span>
					))}
				</div>
			)}
			<figcaption>
				<ol className="list-decimal pl-5">
					{certificate.evidence.map((e, at) => (
						// biome-ignore lint/suspicious/noArrayIndexKey: a read-only list; the same field can come twice
						<li key={`${e.field}-${at}`}>
							{FIELD_LABEL[e.field]} → {e.text} ({Math.round(e.confidence)}%)
						</li>
					))}
				</ol>
			</figcaption>
		</figure>
	);
}

/** The claimant's registration certificates, asked for only when staff open them (each look is audited); a link
 * opens a photo for five minutes. */
function Certificates({
	client,
	memberId,
	describe,
}: {
	client: DawneerClient;
	memberId: string;
	describe: (error: unknown) => string;
}) {
	const certificates = useMutation({
		mutationFn: () => client.staffMemberCertificates(memberId),
	});
	if (!certificates.data)
		return (
			<button
				type="button"
				disabled={certificates.isPending}
				onClick={() => certificates.mutate()}
				className="underline disabled:opacity-40"
			>
				{certificates.isError ? describe(certificates.error) : "등록증 보기"}
			</button>
		);
	if (certificates.data.length === 0) return <span>올린 등록증 없음</span>;
	return (
		<span>
			{certificates.data.map((c) => (
				<span key={c.certificate_id} className="block">
					<a
						href={c.url}
						target="_blank"
						rel="noreferrer"
						className="mr-2 underline"
					>
						등록증 {c.recorded_at.slice(0, 10)}
						{c.business_no
							? ` (${businessNo(c.business_no)})`
							: c.unread_reason === "not_read"
								? " (옛 공짱에서 옮김, 안 읽음)"
								: " (번호 못 읽음)"}
					</a>
					<Readings certificate={c} />
				</span>
			))}
		</span>
	);
}

/** The claimant's documents, asked for only when staff open them (each look is audited): the ones the claim names
 * first, then the rest (the old Gongzzang's); a link opens a photo for five minutes. */
function Documents({
	client,
	memberId,
	named,
	describe,
}: {
	client: DawneerClient;
	memberId: string;
	named: string[];
	describe: (error: unknown) => string;
}) {
	const documents = useMutation({
		mutationFn: () => client.staffMemberDocuments(memberId),
	});
	if (!documents.data)
		return (
			<button
				type="button"
				disabled={documents.isPending}
				onClick={() => documents.mutate()}
				className="underline disabled:opacity-40"
			>
				{documents.isError ? describe(documents.error) : "서류 보기"}
			</button>
		);
	const shown = [...documents.data].sort(
		(a, b) =>
			Number(named.includes(b.document_id)) -
			Number(named.includes(a.document_id)),
	);
	if (shown.length === 0) return <span>올린 서류 없음</span>;
	return (
		<span>
			{shown.map((d) => (
				<a
					key={d.document_id}
					href={d.url}
					target="_blank"
					rel="noreferrer"
					className="mr-2 underline"
				>
					{DOCUMENT_LABEL[d.document_type] ?? d.document_type}{" "}
					{d.recorded_at.slice(0, 10)}
					{named.includes(d.document_id) && " (이 신청)"}
				</a>
			))}
		</span>
	);
}

/**
 * The business claims left to staff: one the tax office confirmed for a business another member already represents, or
 * one whose address could not be checked while its trade name or the roster says broker, or a company agent's with a
 * power of attorney and the 대표's seal certificate. Staff check the documents and approve (the claimant takes the
 * business over, whoever held it told) or refuse, once, with a memo.
 */
export function BusinessRequests({
	client,
	onNotice,
	onOpenMember,
	describe,
}: {
	client: DawneerClient;
	onNotice: (notice: string | null) => void;
	onOpenMember: (memberId: string) => void;
	describe: (error: unknown) => string;
}) {
	const queries = useQueryClient();
	const [memo, setMemo] = useState("");
	const requests = useQuery({
		queryKey: ["staff-business-requests"],
		queryFn: () => client.staffBusinessRequests(),
	});
	const decide = useMutation({
		mutationFn: ({ claimId, approve }: { claimId: string; approve: boolean }) =>
			client.staffDecideBusinessRequest(claimId, {
				approve,
				evidence: memo.trim(),
			}),
		onSuccess: (_, { approve }) => {
			onNotice(
				approve
					? "인증을 받아 사업자를 넘겼습니다(쥐고 있던 회원에게 알림)."
					: "인증을 거절했습니다.",
			);
			setMemo("");
			void queries.invalidateQueries({
				queryKey: ["staff-business-requests"],
			});
		},
		onError: (e) => onNotice(describe(e)),
	});

	return (
		<div className="space-y-3 rounded-lg bg-white p-4 shadow-sm">
			<h2 className="font-semibold">사업자 인증 확인 대기</h2>
			<p className="text-sm text-slate-500">
				국세청 확인은 마쳤지만 자동으로 넣지 않은 신청입니다: 주소를
				동·층·호까지 맞추지 못했는데 상호나 명부가 중개사무소라고 하거나, 같은
				건물 중개사무소의 명부 대표가 본인이거나, 대표가 아닌 회사 담당자가
				위임장·인감증명서를 냈습니다. 서류를 확인하고 받거나 거절하세요. 받으면
				신청한 회원이 사업자를 이어받고 쥐고 있던 회원은 빠지며 알림을 받습니다.
			</p>
			{requests.isPending && <p className="text-slate-500">불러오는 중…</p>}
			{requests.isError && (
				<p className="text-red-700">{describe(requests.error)}</p>
			)}
			{requests.data &&
				(requests.data.length === 0 ? (
					<p className="text-sm text-slate-500">기다리는 신청이 없습니다.</p>
				) : (
					<ul className="space-y-2 text-sm">
						{requests.data.map((r) => (
							<li
								key={r.claim_id}
								className="flex flex-wrap items-center justify-between gap-2"
							>
								<span>
									<span className="font-mono">{businessNo(r.business_no)}</span>{" "}
									{r.trade_name} · {OUTCOME_LABEL[r.outcome]}
									{r.roster_office &&
										` (명부 ${r.roster_office.registration_no}: 같은 건물 ✓ · 대표 이름 같음 ✓ · 호수 ${r.roster_office.units === "met" ? "어긋나지 않음 ✓" : "비교 못 함"})`}{" "}
									· 신청한 회원{" "}
									<button
										type="button"
										onClick={() => onOpenMember(r.member_id)}
										className="font-mono underline"
									>
										{r.member_id}
									</button>{" "}
									·{" "}
									<Certificates
										client={client}
										memberId={r.member_id}
										describe={describe}
									/>
									{r.documents && (
										<>
											{" "}
											·{" "}
											<Documents
												client={client}
												memberId={r.member_id}
												named={[
													r.documents.power_of_attorney,
													r.documents.seal_certificate,
												]}
												describe={describe}
											/>
										</>
									)}{" "}
									· 지금 대표{" "}
									{r.representatives.map((id) => (
										<button
											key={id}
											type="button"
											onClick={() => onOpenMember(id)}
											className="mr-1 font-mono underline"
										>
											{id}
										</button>
									))}
								</span>
								<span className="flex gap-1">
									<button
										type="button"
										disabled={decide.isPending || !memo.trim()}
										onClick={() => {
											onNotice(null);
											decide.mutate({ claimId: r.claim_id, approve: true });
										}}
										className="rounded bg-slate-900 px-2 py-0.5 text-white disabled:opacity-40"
									>
										받기
									</button>
									<button
										type="button"
										disabled={decide.isPending || !memo.trim()}
										onClick={() => {
											onNotice(null);
											decide.mutate({ claimId: r.claim_id, approve: false });
										}}
										className="rounded border border-red-300 px-2 py-0.5 text-red-700 disabled:opacity-40"
									>
										거절
									</button>
								</span>
							</li>
						))}
					</ul>
				))}
			<label className="block text-sm">
				<span className="text-slate-500">
					근거 (필수, 사업자등록증·대표 신분 확인 메모 — 개인정보는 적지 마세요)
				</span>
				<textarea
					className="mt-1 w-full rounded border border-slate-300 p-2"
					rows={2}
					maxLength={2000}
					value={memo}
					onChange={(e) => setMemo(e.target.value)}
				/>
			</label>
		</div>
	);
}
