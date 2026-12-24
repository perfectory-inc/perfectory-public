import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import type {
	BusinessRequest,
	DawneerClient,
	StaffBusinessCertificate,
} from "../api/client";
import { ApiError } from "../api/client";
import { ConfirmAction } from "../components/ConfirmAction";
import { PaperPages, paperLabel, placed } from "./PaperPages";

/** Why a claim waits for staff. */
const OUTCOME_LABEL: Record<BusinessRequest["outcome"], string> = {
	represented: "다른 대표 있음",
	address_unchecked: "주소 확인 못 함",
	named_in_building: "같은 건물 중개사무소 대표",
	delegated: "회사 담당자(위임장·인감증명서)",
	unconfirmed: "등록증을 읽지 못함",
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
	corp_no: "법인등록번호",
	start_date: "개업일",
	address: "소재지",
	sectors: "업태",
	items: "종목",
};

/** A certificate's pages with where each field was read: numbered boxes over the page (ratios of it, as Textract gives
 * them), and each box's field, what it read and how sure (%). */
function Readings({
	client,
	certificate,
	onPainted,
	describe,
}: {
	client: DawneerClient;
	certificate: StaffBusinessCertificate;
	onPainted: () => void;
	describe: (error: unknown) => string;
}) {
	return (
		<figure className="mt-2 flex flex-col gap-1">
			<PaperPages
				client={client}
				paperId={certificate.certificate_id}
				onPainted={onPainted}
				describe={describe}
				name={paperLabel("business_certificate")}
				paper={certificate}
				over={(page) =>
					certificate.evidence.map(
						(e, at) =>
							e.page === page && (
								<span
									key={`${e.field}-${at}`}
									aria-hidden="true"
									className="absolute border-2 border-red-600 text-xs text-red-700"
									style={placed(e)}
								>
									<span className="absolute -top-4 left-0 bg-white px-0.5">
										{at + 1}
									</span>
								</span>
							),
					)
				}
			/>
			<figcaption>
				<ol className="list-decimal pl-5">
					{certificate.evidence.map((e, at) => (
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
export function Certificates({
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
		<div>
			{certificates.data.map((c) => (
				<div key={c.certificate_id}>
					등록증 {c.recorded_at.slice(0, 10)}
					{c.business_no
						? ` (${businessNo(c.business_no)})`
						: " (번호 못 읽음)"}
					<Readings
						client={client}
						certificate={c}
						onPainted={() => certificates.mutate()}
						describe={describe}
					/>
				</div>
			))}
		</div>
	);
}

/** The claimant's documents, asked for only when staff open them (each look is audited): the ones the claim names
 * first, then the rest (the old Gongzzang's); a link opens a photo for five minutes. */
export function Documents({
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
		<div>
			{shown.map((d) => (
				<div key={d.document_id}>
					{paperLabel(d.document_type)} {d.recorded_at.slice(0, 10)}
					{named.includes(d.document_id) && " (이 신청)"}
					<PaperPages
						client={client}
						paperId={d.document_id}
						name={paperLabel(d.document_type)}
						paper={d}
						onPainted={() => documents.mutate()}
						describe={describe}
					/>
				</div>
			))}
		</div>
	);
}

const MEMO =
	"근거 (필수, 사업자등록증·대표 신분 확인 메모 — 개인정보는 적지 마세요)";

/** How a claim stands, as the decision dialog shows it. */
function claimNow(r: BusinessRequest): [string, string][] {
	return [
		["사업자", `${businessNo(r.business_no)} ${r.trade_name}`],
		["기다리는 까닭", OUTCOME_LABEL[r.outcome]],
		[
			"국세청이 확인하지 않은 칸",
			r.unconfirmed.map((field) => FIELD_LABEL[field]).join(", ") || "없음",
		],
		["신청한 회원", r.test_member ? `${r.member_id} (시험 회원)` : r.member_id],
		["지금 대표", r.representatives.join(", ") || "없음"],
	];
}

/** What approving a claim does, as the member service does it: a claimant who is already a 대표 changes nothing. */
function approvalEffects(r: BusinessRequest): string[] {
	if (r.representatives.includes(r.member_id))
		return [
			"신청한 회원이 이미 이 사업자의 대표라 바뀌는 것이 없습니다. 신청만 끝납니다.",
		];
	return [
		"신청한 회원이 이 사업자의 대표가 됩니다.",
		r.representatives.length > 0
			? `지금 대표 ${r.representatives.length}명이 바로 빠지고, 빠졌다는 알림을 받습니다.`
			: "지금 대표가 없어 빠지는 회원은 없습니다.",
		"되돌리려면 회원마다 다시 넣고 빼야 합니다.",
	];
}

/**
 * The business claims left to staff: one the tax office confirmed for a business another member already represents, or
 * one whose address could not be checked while its trade name or the roster says broker, or a company agent's with a
 * power of attorney and the 대표's seal certificate, or one whose certificate could not be read. Staff check the documents and approve (the claimant takes the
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
	const requests = useQuery({
		queryKey: ["staff-business-requests"],
		queryFn: () => client.staffBusinessRequests(),
	});
	const decide = useMutation({
		mutationFn: ({
			request,
			approve,
			evidence,
		}: {
			request: BusinessRequest;
			approve: boolean;
			evidence: string;
		}) =>
			client.staffDecideBusinessRequest(request.claim_id, {
				approve,
				evidence,
			}),
		// An approval answers with the place the claimant now holds; a refusal with nothing.
		onSuccess: (held, { request }) =>
			onNotice(
				held
					? `${businessNo(held.business_no)}: ${request.representatives.includes(request.member_id) ? "신청을 받았습니다. 신청한 회원은 전부터 대표라 바뀐 것은 없습니다." : "신청을 받았습니다. 신청한 회원이 대표가 됐습니다."}`
					: `${businessNo(request.business_no)}: 신청을 거절했습니다.`,
			),
		onError: (e) =>
			onNotice(
				e instanceof ApiError && e.status === 404
					? "기다리는 신청이 아닙니다. 다른 직원이 이미 처리했거나 신청한 회원이 탈퇴했습니다."
					: describe(e),
			),
		onSettled: () =>
			void queries.invalidateQueries({
				queryKey: ["staff-business-requests"],
			}),
	});

	return (
		<div className="space-y-3 rounded-lg bg-white p-4 shadow-sm">
			<h2 className="font-semibold">사업자 인증 확인 대기</h2>
			<p className="text-sm text-slate-500">
				국세청 확인은 마쳤지만 자동으로 넣지 않은 신청입니다: 주소를
				동·층·호까지 맞추지 못했는데 상호나 명부가 중개사무소라고 하거나, 같은
				건물 중개사무소의 명부 대표가 본인이거나, 대표가 아닌 회사 담당자가
				위임장·인감증명서를 냈거나, 국세청이 확인하지 않은 칸을 등록증에서도 읽지
				못했습니다. 서류를 확인하고 받거나 거절하세요. 받으면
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
								<div>
									<span className="font-mono">{businessNo(r.business_no)}</span>{" "}
									{r.trade_name} · {OUTCOME_LABEL[r.outcome]}
									{r.roster_office &&
										` (명부 ${r.roster_office.registration_no}: 같은 건물 ✓ · 대표 이름 같음 ✓ · 호수 ${r.roster_office.units === "met" ? "어긋나지 않음 ✓" : "비교 못 함"})`}
									{r.unconfirmed.length > 0 &&
										` · 국세청이 확인하지 않음: ${r.unconfirmed.map((field) => FIELD_LABEL[field]).join(", ")}`}{" "}
									· 신청한 회원{" "}
									<button
										type="button"
										onClick={() => onOpenMember(r.member_id)}
										className="font-mono underline"
									>
										{r.member_id}
									</button>
									{r.test_member && <strong> 시험 회원</strong>} ·{" "}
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
								</div>
								<span className="flex gap-1">
									{r.papers_unpainted && (
										<span className="text-amber-700">
											서류의 주민등록번호를 먼저 가려 주세요
										</span>
									)}
									<ConfirmAction
										label="받기"
										title={`${r.trade_name} 신청 받기`}
										now={claimNow(r)}
										effects={approvalEffects(r)}
										memo={MEMO}
										disabled={decide.isPending || r.papers_unpainted}
										onConfirm={(evidence) => {
											onNotice(null);
											decide.mutate({ request: r, approve: true, evidence });
										}}
										className="rounded bg-slate-900 px-2 py-0.5 text-white disabled:opacity-40"
									/>
									<ConfirmAction
										label="거절"
										title={`${r.trade_name} 신청 거절`}
										now={claimNow(r)}
										effects={[
											"이 신청이 끝나고 되돌릴 수 없습니다. 회원이 다시 신청할 수는 있습니다.",
											"지금 대표는 그대로입니다.",
											"신청한 회원에게 알림은 가지 않습니다.",
										]}
										memo={MEMO}
										disabled={decide.isPending || r.papers_unpainted}
										onConfirm={(evidence) => {
											onNotice(null);
											decide.mutate({ request: r, approve: false, evidence });
										}}
										className="rounded border border-red-300 px-2 py-0.5 text-red-700 disabled:opacity-40"
									/>
								</span>
							</li>
						))}
					</ul>
				))}
		</div>
	);
}
