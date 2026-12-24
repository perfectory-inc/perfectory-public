import { useMutation, useQueryClient } from "@tanstack/react-query";

import type { DawneerClient, FieldRead, StaffDocument, StaffDocumentRow } from "../api/client";
import { Badge } from "../components/OperationsTables";
import {
	documentRefusal,
	FIELD_LABEL,
	KIND_LABEL,
	MASKING_WAIT_LABEL,
	REASON_LABEL,
	resultPill,
	shortId,
	STATE,
	time,
	WHY_LABEL,
	WITH_LABEL,
} from "../lib/documents";
import { PaperPages, placed } from "./PaperPages";

const CARD = "space-y-3 rounded-lg bg-white p-4 shadow-sm";
const TD = "py-2 pr-3 align-top";

/** A member by name, their number small beside it: the end of it alone tells two of one name apart. */
export function MemberLink({ of }: { of: Pick<StaffDocumentRow, "member_id" | "member_name"> }) {
	return (
		<a href={`#/members/${of.member_id}`} title={of.member_id} className="text-blue-700 hover:underline">
			{of.member_name ?? "이름 모름"} <span className="font-mono text-xs text-slate-500">{shortId(of.member_id)}</span>
		</a>
	);
}

/** The claims and listings a document serves; an upload nothing uses yet says so. */
export function UsedIn({ row }: { row: Pick<StaffDocumentRow, "claim_ids" | "listing_ids"> }) {
	if (row.claim_ids.length + row.listing_ids.length === 0)
		return <span className="text-slate-500">아직 없음 (올리기만 함)</span>;
	return (
		<ul>
			{row.claim_ids.map((id) => (
				<li key={id}>
					<a href={`#/claims/${id}`} title={id} className="text-blue-700 hover:underline">
						신청 <span className="font-mono">{shortId(id)}</span>
					</a>
				</li>
			))}
			{row.listing_ids.map((id) => (
				<li key={id}>
					<a href={`#/listings/${id}`} title={id} className="text-blue-700 hover:underline">
						매물 <span className="font-mono">{shortId(id)}</span>
					</a>
				</li>
			))}
		</ul>
	);
}

const numbered = (field: FieldRead) => `${field.unsure ? "bg-amber-600" : "bg-red-600"} px-1 text-xs text-white`;

/** How many fields before the one at `at` were read from its very place. */
const sharing = (fields: FieldRead[], at: number) => {
	const place = JSON.stringify(fields[at]?.region);
	return fields.slice(0, at).filter((field) => JSON.stringify(field.region) === place).length;
};

/** One field: its number on the page, what was read and how sure, and each thing it was compared with. */
function Field({
	field,
	number,
	needed,
	paged,
	compares,
}: {
	field: FieldRead;
	number: number;
	needed: boolean;
	/** The document has more pages than the one shown, so the field says which it is on. */
	paged: boolean;
	/** Something of the document was compared, so an empty cell means there was nothing to compare with. */
	compares: boolean;
}) {
	return (
		<tr className="border-t border-slate-100">
			<th scope="row" className={`${TD} whitespace-nowrap font-normal`}>
				{field.region && (
					<span className={`mr-1 inline-block ${numbered(field)}`}>{number}</span>
				)}
				{FIELD_LABEL[field.field]}
				{paged && field.region && <span className="ml-1 text-slate-500">{field.region.page}쪽</span>}
			</th>
			<td className={`${TD} break-words`}>
				{field.read ? (
					(field.text ?? <span className="text-slate-500">읽음 (값은 남기지 않음)</span>)
				) : needed ? (
					<span className="text-amber-700">못 읽음. 그림을 보세요.</span>
				) : (
					<span className="text-slate-500">찾지 못함 (없을 수 있는 칸)</span>
				)}
				{field.confidence !== null && (
					<span className="ml-1 text-slate-500">
						{Math.round(field.confidence)}%
					</span>
				)}
				{field.unsure && (
					<span className="ml-1">
						<Badge tone="warn">흐림</Badge>
					</span>
				)}
			</td>
			{compares && (
				<td className={TD}>
					<ul className="space-y-1">
						{field.compared.map((compared) => {
							const [tone, label] = resultPill(compared);
							return (
								<li key={`${compared.with}-${compared.id}`}>
									<Badge tone={tone}>{label}</Badge> {WITH_LABEL[compared.with]}
									{compared.id && (
										<span className="ml-1 font-mono text-slate-500" title={compared.id}>
											{shortId(compared.id)}
										</span>
									)}
									{compared.why && <span className="ml-1 text-slate-500">{WHY_LABEL[compared.why]}</span>}
								</li>
							);
						})}
					</ul>
					{field.compared.length === 0 && <span className="text-slate-500">비교할 것 없음</span>}
				</td>
			)}
		</tr>
	);
}

/** Each time the document was read, and having it read again. What was decided on it stays. */
function Readings({
	client,
	document,
	onAgain,
}: {
	client: DawneerClient;
	document: StaffDocument;
	onAgain: () => void;
}) {
	const again = useMutation({
		mutationFn: () => client.staffReadDocumentAgain(document.document_id),
		onSuccess: onAgain,
	});
	const left = document.reads_left_today;
	const busy = document.state === "waiting" || document.state === "reading";
	return (
		<div className={CARD}>
			<h3 className="font-semibold">읽은 기록</h3>
			{document.history.length > 0 && (
				<table className="w-full text-left">
					<tbody>
						{document.history.map((reading) => {
							const [tone, label] = STATE[reading.state];
							return (
								<tr key={reading.reading_id} className="border-t border-slate-100">
									<td className={TD}>{time(reading.recorded_at)}</td>
									<td className={TD}>
										{!reading.masked && <Badge tone={tone}>{label}</Badge>}
										{!reading.masked && reading.reason && <span className="ml-1">{REASON_LABEL[reading.reason]}</span>}
									</td>
									<td className={TD}>
										{reading.masked ? "직원이 번호를 가림" : reading.made_by_staff_id ? "직원이 다시 읽음" : "올릴 때 읽음"}
										{reading.made_by_staff_id && ` (직원 ${shortId(reading.made_by_staff_id)})`}
									</td>
								</tr>
							);
						})}
					</tbody>
				</table>
			)}
			{document.kind !== "other" && (
				<p className="flex flex-wrap items-center gap-2">
					<button
						type="button"
						disabled={busy || left === 0 || again.isPending}
						onClick={() => again.mutate()}
						className="rounded bg-slate-900 px-3 py-1.5 text-white disabled:opacity-40"
					>
						다시 읽기
					</button>
					<span className="text-slate-500">
						{busy
							? "읽기를 기다리는 중입니다."
							: left === 0
								? "오늘은 더 다시 읽을 수 없습니다."
								: `오늘 ${left}번 더 할 수 있습니다. 이미 결정한 신청이나 매물은 바뀌지 않습니다.`}
					</span>
				</p>
			)}
			{again.isError && (
				<p role="alert" className="text-red-700">
					{documentRefusal(again.error)}
				</p>
			)}
		</div>
	);
}

/** One document as every screen shows it: its painted pages with a numbered box where each field was read, and beside
 * them what was read, what it was compared with and where it is used. `onAgain` looks at the
 * document again, which is another audit event: nothing here does it on its own but a press. */
export function DocumentCard({
	client,
	document,
	onAgain,
}: {
	client: DawneerClient;
	document: StaffDocument;
	onAgain: () => void;
}) {
	const queries = useQueryClient();
	// A list or a claim that shows this document is asked for again: it may be decided now, on what is seen now.
	const changed = () => {
		for (const key of ["staff-documents", "staff-claims", "staff-claim"])
			void queries.invalidateQueries({ queryKey: [key] });
		onAgain();
	};
	const [tone, label] = STATE[document.state];
	const compares = document.fields.some((field) => field.compared.length > 0);
	const busy = document.state === "waiting" || document.state === "reading";
	return (
		<article className="space-y-3 text-sm">
			<h2 className="text-lg font-semibold">
				{KIND_LABEL[document.kind]} · {time(document.recorded_at)} <Badge tone={tone}>{label}</Badge>
			</h2>
			<div className="grid items-start gap-4 lg:grid-cols-2">
				<div className={CARD}>
					{document.masking_waits_for && (
						<p className="text-amber-700">직원이 가려야 함: {MASKING_WAIT_LABEL[document.masking_waits_for]}</p>
					)}
					<PaperPages
						client={client}
						documentId={document.document_id}
						name={KIND_LABEL[document.kind]}
						paper={document}
						describe={documentRefusal}
						over={(page) =>
							document.fields.map(
								(field, at) =>
									field.region?.page === page && (
										<span
											key={at}
											aria-hidden="true"
											className={`absolute border-2 ${field.unsure ? "border-amber-600" : "border-red-600"}`}
											style={placed(field.region)}
										>
											{/* Two fields read from one place (a corporate owner and its number) keep both numbers in view. */}
											<span
												className={`absolute bottom-full ${numbered(field)}`}
												style={{ left: `${sharing(document.fields, at) * 1.25}rem` }}
											>
												{at + 1}
											</span>
										</span>
									),
							)
						}
						onPainted={changed}
					/>
					<p className="text-slate-500">
						그림은 {new Date(document.url_expires_at).toLocaleTimeString("ko-KR")}까지 열립니다.{" "}
						<button type="button" onClick={onAgain} className="underline">
							다시 보기
						</button>
					</p>
				</div>
				<div className="space-y-4 lg:sticky lg:top-4">
					<div className={CARD}>
						<h3 className="font-semibold">{compares ? "읽은 값과 비교 결과" : "읽은 값"}</h3>
						{busy ? (
							<p className="text-slate-500">읽기를 기다리는 중입니다. 잠시 뒤 다시 보기를 누르세요.</p>
						) : document.reason ? (
							<p className="text-amber-700">읽지 못함: {REASON_LABEL[document.reason]}. 그림을 보고 확인하세요.</p>
						) : document.fields.length === 0 ? (
							<p className="text-slate-500">값을 읽지 않는 서류입니다. 번호만 가립니다.</p>
						) : (
							<table className="w-full text-left">
								<thead className="text-slate-500">
									<tr>
										<th className={`${TD} font-medium`}>칸</th>
										<th className={`${TD} font-medium`}>
											읽은 값 <span className="font-normal">· 읽은 정확도(추정) %</span>
										</th>
										{compares && <th className={`${TD} font-medium`}>비교한 것</th>}
									</tr>
								</thead>
								<tbody>
									{document.fields.map((field, at) => (
										<Field
											key={at}
											field={field}
											number={at + 1}
											needed={document.unread_fields.includes(field.field)}
											paged={document.pages.length > 1}
											compares={compares}
										/>
									))}
								</tbody>
							</table>
						)}
					</div>
					<div className={CARD}>
						<h3 className="font-semibold">쓰인 곳</h3>
						<UsedIn row={document} />
						<p>
							올린 회원 <MemberLink of={document} />
						</p>
						{document.kind === "title_deed" && (
							<p className="text-slate-500">
								이 매물은 매물 검토 화면에서 등기부를 열어 확인한 뒤 게시하세요.
							</p>
						)}
					</div>
					<Readings client={client} document={document} onAgain={changed} />
				</div>
			</div>
		</article>
	);
}
