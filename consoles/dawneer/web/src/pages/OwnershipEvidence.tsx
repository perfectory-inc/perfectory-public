import { useMutation } from "@tanstack/react-query";

import {
	ApiError,
	type DawneerClient,
	type StaffOwnershipDocument,
} from "../api/client";

type Deed = NonNullable<StaffOwnershipDocument["deed"]>;
type Evidence = NonNullable<Deed["evidence"]>[number];

const DOCUMENT_LABEL: Record<string, string> = {
	title_deed: "등기부",
	power_of_attorney: "위임장",
	seal_certificate: "인감증명서",
};

const UNREAD_LABEL: Record<NonNullable<Deed["unread_reason"]>, string> = {
	refused: "Textract 가 받지 않음(깨진 파일·지원하지 않는 형식)",
	failed: "읽다 실패",
	job_gone: "읽은 결과가 7일 지나 사라짐",
};

const FIELD_LABEL: Record<Evidence["field"], string> = {
	address: "소재지",
	owner: "소유자",
};

/** Whether the deed's location is the listing's place. */
export function placeVerdict(
	deed: Deed,
	listingPlace: string | null | undefined,
): string {
	if (deed.place_id) {
		if (!listingPlace)
			return `등기부 장소 ${deed.place_id} — 매물 장소가 아직 없음`;
		return deed.place_id === listingPlace
			? "매물 장소와 같음"
			: `매물 장소와 다름(등기부 ${deed.place_id})`;
	}
	if (deed.place_unresolved_reason)
		return `장소로 놓지 못함: ${deed.place_unresolved_reason}`;
	return "장소로 놓는 중(몇 분)";
}

/** Yes, no or not known (null: nothing to compare with). */
function mark(value: boolean | null | undefined, unknown: string): string {
	if (value === true) return "같음";
	if (value === false) return "다름";
	return unknown;
}

function DeedCard({
	deed,
	listingPlace,
}: {
	deed: Deed;
	listingPlace: string | null | undefined;
}) {
	if (deed.state === "reading")
		return (
			<p className="text-slate-500">
				Textract 가 읽는 중 — 잠시 뒤 다시 여세요.
			</p>
		);
	if (deed.state === "unread")
		return (
			<p className="text-amber-700">
				읽지 못함: {deed.unread_reason ? UNREAD_LABEL[deed.unread_reason] : "—"}
			</p>
		);
	return (
		<dl className="grid grid-cols-[8rem_1fr] gap-x-3 gap-y-1">
			<dt className="text-slate-500">소재지</dt>
			<dd>
				{deed.address ?? "못 찾음 — 사진을 보세요"}
				<span className="ml-2 text-slate-600">
					({placeVerdict(deed, listingPlace)})
				</span>
			</dd>
			<dt className="text-slate-500">소유자</dt>
			<dd>
				{deed.owners?.length ? (
					<ol className="list-decimal pl-5">
						{deed.owners.map((o, at) => (
							<li key={at}>
								올린 회원 실명 {mark(o.is_lister, "본인인증 없음")} · 사업자
								대표 {mark(o.is_representative, "사업자 없음")}
							</li>
						))}
					</ol>
				) : (
					"못 찾음 — 사진을 보세요"
				)}
			</dd>
			<dt className="text-slate-500">법인등록번호</dt>
			<dd>
				{deed.corp_nos?.length ? deed.corp_nos.join(", ") : "법인 소유자 없음"}
				{deed.is_company !== undefined && deed.is_company !== null && (
					<span className="ml-2 text-slate-600">
						(사업자 법인번호와 {mark(deed.is_company, "")})
					</span>
				)}
			</dd>
			{deed.evidence?.length ? (
				<>
					<dt className="text-slate-500">근거</dt>
					<dd>
						<ol className="list-decimal pl-5">
							{deed.evidence.map((e, at) => (
								<li key={at}>
									{FIELD_LABEL[e.field]} → {e.text ?? "(개인, 이름 숨김)"} ·{" "}
									{e.page}쪽 · 신뢰도 {Math.round(e.confidence)}% · 상자 왼쪽{" "}
									{Math.round(e.left * 100)}% 위 {Math.round(e.top * 100)}%
								</li>
							))}
						</ol>
					</dd>
				</>
			) : null}
		</dl>
	);
}

/** A direct listing's ownership documents the lister uploaded, asked for only when staff open them (each look is
 * audited): the title deed as read and compared, an agent's two documents; staff decide on publish. */
export function OwnershipEvidence({
	client,
	listingId,
	businessId,
	listingPlace,
	describe,
}: {
	client: DawneerClient;
	listingId: string;
	businessId: string | null | undefined;
	listingPlace: string | null | undefined;
	describe: (error: unknown) => string;
}) {
	const documents = useMutation({
		mutationFn: () =>
			client.staffListingOwnership(listingId, businessId ?? null),
	});
	// Opening papers takes a role of its own, not the reviewer's.
	const refused = (error: unknown) =>
		error instanceof ApiError && error.status === 403
			? "소유 서류를 볼 역할(BrokerVerifier)이 없습니다."
			: describe(error);
	return (
		<div className="space-y-3 rounded-lg bg-white p-4 text-sm shadow-sm">
			<h2 className="font-semibold">소유 확인 (등기부)</h2>
			<p className="text-slate-600">
				이번 검토에서 등기부를 열어 본 뒤 게시해야 매물에 실소유 확인 표시가
				붙습니다.
			</p>
			{!documents.data ? (
				<button
					type="button"
					disabled={documents.isPending}
					onClick={() => documents.mutate()}
					className="underline disabled:opacity-40"
				>
					{documents.isError ? refused(documents.error) : "올린 서류 보기"}
				</button>
			) : documents.data.length === 0 ? (
				<p className="text-amber-700">올린 등기부가 없습니다.</p>
			) : (
				<ul className="space-y-3">
					{documents.data.map((d) => (
						<li key={d.document_id} className="space-y-1">
							<a
								href={d.url}
								target="_blank"
								rel="noreferrer"
								className="underline"
							>
								{DOCUMENT_LABEL[d.kind] ?? d.kind} {d.recorded_at.slice(0, 10)}
							</a>
							{d.deed && <DeedCard deed={d.deed} listingPlace={listingPlace} />}
						</li>
					))}
				</ul>
			)}
		</div>
	);
}
