import { useQuery } from "@tanstack/react-query";

import type { DawneerClient } from "../api/client";
import { Badge } from "../components/OperationsTables";
import {
	type DocumentFilter,
	documentFilter,
	documentQuery,
	documentRefusal,
	KIND_LABEL,
	MASKING_WAIT_LABEL,
	STATE,
	time,
	whyUnread,
} from "../lib/documents";
import { DocumentCard, MemberLink, UsedIn } from "./DocumentCard";

const TH = "px-3 py-2 font-medium";
const TD = "px-3 py-2 align-top";

function Choice({
	label,
	value,
	options,
	onChange,
}: {
	label: string;
	value: string | undefined;
	options: [value: string, label: string][];
	onChange: (value: string) => void;
}) {
	return (
		<label className="flex items-center gap-1">
			<span className="text-slate-500">{label}</span>
			<select
				className="rounded border border-slate-300 p-1.5"
				value={value ?? ""}
				onChange={(event) => onChange(event.target.value)}
			>
				<option value="">모두</option>
				{options.map(([id, name]) => (
					<option key={id} value={id}>
						{name}
					</option>
				))}
			</select>
		</label>
	);
}

/** Every document members uploaded, newest first, used by a claim or listing or not; `attention` keeps the ones staff
 * have something to do with (not read, partly read, a resident number left to paint). The member who uploaded is named; what was read from the document
 * (an owner, a number, an address) is not here. Each page read is one audit event. */
export function DocumentListPage({
	client,
	query,
}: {
	client: DawneerClient;
	query: string;
}) {
	const filter = documentFilter(query);
	const page = useQuery({
		queryKey: ["staff-documents", documentQuery(filter)],
		queryFn: () => client.staffDocuments(filter),
		gcTime: 0,
	});
	// Another filter starts at its first page.
	const go = (change: DocumentFilter) => {
		window.location.hash = `/documents?${documentQuery({ ...filter, page_token: undefined, ...change })}`;
	};
	const narrowed = filter.claim_id ?? filter.listing_id;
	const all = filter.show !== "attention";
	const next = page.data?.next_page_token;

	return (
		<section className="space-y-4">
			<h1 className="text-xl font-semibold">서류</h1>
			{page.data?.last_30_days && (
				<div className="rounded-lg bg-white p-4 text-sm shadow-sm">
					<h2 className="font-semibold">최근 30일에 올린 서류</h2>
					{page.data.last_30_days.length === 0 ? (
						<p className="mt-2 text-slate-500">없습니다.</p>
					) : (
						<table className="mt-2 w-full max-w-3xl">
							<thead className="text-left text-slate-500">
								<tr>
									<th className={TH}>서류 종류</th>
									<th className={TH}>다 읽음</th>
									<th className={TH}>일부 못 읽음</th>
									<th className={TH}>읽지 못함</th>
								</tr>
							</thead>
							<tbody>
								{page.data.last_30_days.map((count) => (
									<tr key={count.kind} className="border-t border-slate-100">
										<td className={TD}>{KIND_LABEL[count.kind]}</td>
										<td className={TD}>{count.read}</td>
										<td className={TD}>{count.partly_read}</td>
										<td className={TD}>{count.failed}</td>
									</tr>
								))}
							</tbody>
						</table>
					)}
				</div>
			)}
			<div className="space-y-3 rounded-lg bg-white p-4 text-sm shadow-sm">
				<div className="flex flex-wrap items-center gap-3">
					{(
						[
							["all", "전부"],
							["attention", "확인할 것만"],
						] as const
					).map(([show, label]) => (
						<button
							key={show}
							type="button"
							aria-pressed={all === (show === "all")}
							onClick={() => go({ show })}
							className={`rounded border px-3 py-1.5 ${all === (show === "all") ? "border-slate-900 bg-slate-900 text-white" : "border-slate-300"}`}
						>
							{label}
							{show === "attention" &&
								typeof page.data?.attention === "number" &&
								` (${page.data.attention})`}
						</button>
					))}
					<Choice
						label="서류 종류"
						value={filter.kind}
						options={Object.entries(KIND_LABEL)}
						onChange={(kind) => go({ kind })}
					/>
					<Choice
						label="상태"
						value={filter.state}
						options={Object.entries(STATE).map(([id, [, name]]) => [id, name])}
						onChange={(state) => go({ state })}
					/>
					{(["from", "to"] as const).map((name) => (
						<label key={name} className="flex items-center gap-1">
							<span className="text-slate-500">
								{name === "from" ? "올린 날" : "~"}
							</span>
							{/* A date being typed is not one yet: it is taken when the box is left. */}
							<input
								key={filter[name]}
								type="date"
								aria-label={name === "from" ? "이 날부터" : "이 날까지"}
								className="rounded border border-slate-300 p-1.5"
								defaultValue={filter[name]}
								onBlur={(event) =>
									event.target.value !== (filter[name] ?? "") &&
									go({ [name]: event.target.value })
								}
							/>
						</label>
					))}
					{narrowed && (
						<a href="#/documents" className="underline">
							{filter.claim_id ? "신청" : "매물"} 하나의 서류만 보는 중 · 풀기
						</a>
					)}
				</div>
				{page.isPending && <p className="text-slate-500">불러오는 중…</p>}
				{page.isError && (
					<p role="alert" className="text-red-700">
						{documentRefusal(page.error)}
					</p>
				)}
				{page.data?.items.length === 0 && (
					<p className="text-slate-500">
						{all ? "그런 서류가 없습니다." : "확인할 서류가 없습니다."}
					</p>
				)}
				{page.data && page.data.items.length > 0 && (
					<div className="overflow-x-auto">
						<table className="w-full">
							<thead className="text-left text-slate-500">
								<tr>
									<th className={TH}>올린 때</th>
									<th className={TH}>올린 회원</th>
									<th className={TH}>서류 종류</th>
									<th className={TH}>상태</th>
									<th className={TH}>이유</th>
									<th className={TH}>주민등록번호</th>
									<th className={TH}>쓰인 곳</th>
									<th className={TH} />
								</tr>
							</thead>
							<tbody>
								{page.data.items.map((row) => {
									const [tone, label] = STATE[row.state];
									return (
										<tr
											key={row.document_id}
											className="border-t border-slate-100"
										>
											<td className={`${TD} whitespace-nowrap`}>
												{time(row.recorded_at)}
											</td>
											<td className={TD}>
												<MemberLink of={row} />
											</td>
											<td className={TD}>{KIND_LABEL[row.kind]}</td>
											<td className={TD}>
												<Badge tone={tone}>{label}</Badge>
											</td>
											<td className={TD}>{whyUnread(row)}</td>
											<td className={TD}>
												{row.masking === "done" ? (
													"가림"
												) : row.masking === "running" ? (
													"가리는 중"
												) : (
													<span
														title={
															row.masking_waits_for
																? MASKING_WAIT_LABEL[row.masking_waits_for]
																: undefined
														}
													>
														<Badge tone="warn">직원이 가려야 함</Badge>
													</span>
												)}
											</td>
											<td className={TD}>
												<UsedIn row={row} />
											</td>
											<td className={TD}>
												<a
													href={`#/documents/${row.document_id}`}
													className="text-blue-700 hover:underline"
												>
													열기
												</a>
											</td>
										</tr>
									);
								})}
							</tbody>
						</table>
					</div>
				)}
				<div className="flex gap-3">
					{filter.page_token && (
						<button type="button" onClick={() => go({})} className="underline">
							처음 쪽
						</button>
					)}
					{next && (
						<button
							type="button"
							onClick={() => go({ page_token: next })}
							className="underline"
						>
							다음 쪽
						</button>
					)}
				</div>
				<p className="text-slate-500">
					올린 회원의 이름만 보입니다. 서류에서 읽은 이름·번호·주소는 서류를 열
					때만 나옵니다. 이 목록도 서류도 볼 때마다 누가 보았는지 기록이
					남습니다.
				</p>
			</div>
		</section>
	);
}

/** One document, opened by its id. */
export function DocumentPage({
	client,
	documentId,
}: {
	client: DawneerClient;
	documentId: string;
}) {
	return (
		<section className="space-y-4">
			<a href="#/documents" className="text-sm text-blue-700 hover:underline">
				← 서류
			</a>
			<DocumentView client={client} documentId={documentId} />
		</section>
	);
}

/** A document read by its id, for any screen that knows only that. */
export function DocumentView({
	client,
	documentId,
}: {
	client: DawneerClient;
	documentId: string;
}) {
	const document = useQuery({
		queryKey: ["staff-document", documentId],
		queryFn: () => client.staffDocument(documentId),
		// Every read is one audit event and its links last minutes: only opening it reads it, and nothing is kept.
		refetchOnReconnect: false,
		gcTime: 0,
	});
	if (document.isPending) return <p className="text-slate-500">불러오는 중…</p>;
	if (document.isError)
		return (
			<p role="alert" className="text-red-700">
				{documentRefusal(document.error)}
			</p>
		);
	return (
		<DocumentCard
			client={client}
			document={document.data}
			onAgain={() => void document.refetch()}
		/>
	);
}
