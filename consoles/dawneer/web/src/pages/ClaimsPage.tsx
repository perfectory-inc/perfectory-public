import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import {
	ApiError,
	type DawneerClient,
	type StaffClaim,
	type StaffClaimRow,
	type StaffDecision,
} from "../api/client";
import { ConfirmAction } from "../components/ConfirmAction";
import { Badge, When } from "../components/OperationsTables";
import {
	CLAIM_STATE,
	END_REASON_LABEL,
	type EndReason,
	ending,
	KIND_LABEL,
	NEXT_STEP_LABEL,
	REFUSAL_LABEL,
	REPRESENTS,
	registrationNumber,
	staffRefusal,
	WAITS_FOR,
} from "../lib/claims";
import {
	FIELD_LABEL,
	KIND_LABEL as PAPER_LABEL,
	STATE,
} from "../lib/documents";
import { MemberLink } from "./DocumentCard";
import { DocumentView } from "./DocumentPages";
import { MemberTabs } from "./MemberTabs";

const CARD = "space-y-3 rounded-lg bg-white p-4 shadow-sm";
const TH = "py-2 pr-3 font-medium";
const TD = "py-2 pr-3 align-top";
const PLAIN = "rounded border border-slate-300 px-3 py-1.5 disabled:opacity-40";
const STRONG =
	"rounded bg-slate-900 px-3 py-1.5 text-white disabled:opacity-40";
const MEMO = "메모 (필수, 확인한 서류와 방법. 개인정보는 적지 마세요)";

/** Members' claims to an office or a business: the ones waiting for staff first, and the one opened beside them. */
export function ClaimsPage({
	client,
	claimId,
}: {
	client: DawneerClient;
	claimId: string | null;
}) {
	const [state, setState] = useState<StaffClaimRow["state"]>("waiting");
	const [token, setToken] = useState<string | undefined>();
	const page = useQuery({
		queryKey: ["staff-claims", state, token],
		queryFn: () => client.staffClaims(state, token),
	});
	const next = page.data?.next_page_token;
	return (
		<section className="space-y-4">
			<MemberTabs current="claims" />
			<div className="grid items-start gap-4 lg:grid-cols-[26rem_1fr]">
				<div className="space-y-3 rounded-lg bg-white p-4 text-sm shadow-sm">
					<div className="flex flex-wrap gap-2">
						{(
							Object.keys(CLAIM_STATE) as (keyof typeof CLAIM_STATE)[]
						).map((each) => (
							<button
								key={each}
								type="button"
								aria-pressed={each === state}
								onClick={() => {
									setState(each);
									setToken(undefined);
								}}
								className={`rounded border px-3 py-1.5 ${each === state ? "border-slate-900 bg-slate-900 text-white" : "border-slate-300"}`}
							>
								{CLAIM_STATE[each][1]}
							</button>
						))}
					</div>
					{page.isPending && <p className="text-slate-500">불러오는 중…</p>}
					{page.isError && (
						<p role="alert" className="text-red-700">
							{staffRefusal(page.error)}
						</p>
					)}
					{page.data?.items.length === 0 && (
						<p className="text-slate-500">
							{state === "waiting"
								? "직원 확인을 기다리는 신청이 없습니다."
								: "그런 신청이 없습니다."}
						</p>
					)}
					<ul className="divide-y divide-slate-100">
						{page.data?.items.map((row) => (
							<li key={row.claim_id}>
								<a
									href={`#/claims/${row.claim_id}`}
									aria-current={row.claim_id === claimId || undefined}
									className={`block space-y-1 border-l-4 px-3 py-3 hover:bg-slate-50 ${row.claim_id === claimId ? "border-slate-900 bg-slate-50" : "border-transparent"}`}
								>
									<span className="block font-semibold">
										{row.name ?? "이름 모름"}
									</span>
									<span className="flex flex-wrap items-center gap-1">
										{row.waits_for && (
											<Badge tone="warn">{WAITS_FOR[row.waits_for][0]}</Badge>
										)}
										{row.refusal_reason && (
											<Badge tone="bad">
												{REFUSAL_LABEL[row.refusal_reason]}
											</Badge>
										)}
										{row.masking_waits && (
											<Badge tone="bad">서류의 번호를 먼저 가려야 함</Badge>
										)}
										{row.test_member && <Badge tone="idle">시험 회원</Badge>}
										<When iso={row.claimed_at} />
									</span>
								</a>
							</li>
						))}
					</ul>
					<div className="flex gap-3">
						{token && (
							<button
								type="button"
								onClick={() => setToken(undefined)}
								className="underline"
							>
								처음 쪽
							</button>
						)}
						{next && (
							<button
								type="button"
								onClick={() => setToken(next)}
								className="underline"
							>
								다음 쪽
							</button>
						)}
					</div>
				</div>
				{claimId ? (
					<ClaimView key={claimId} client={client} claimId={claimId} />
				) : (
					<p className="p-4 text-sm text-slate-500">
						왼쪽에서 신청을 고르세요. 신청을 열 때마다 누가 보았는지 기록이
						남습니다.
					</p>
				)}
			</div>
		</section>
	);
}

/** One claim, with everything its decision is made on. */
function ClaimView({
	client,
	claimId,
}: {
	client: DawneerClient;
	claimId: string;
}) {
	const claim = useQuery({
		queryKey: ["staff-claim", claimId],
		queryFn: () => client.staffClaim(claimId),
		// Every read is one audit event, so only opening it, or an act on it, reads it.
		refetchOnReconnect: false,
		gcTime: 0,
	});
	if (claim.isPending) return <p className="text-slate-500">불러오는 중…</p>;
	if (claim.isError)
		return (
			<p role="alert" className="text-red-700">
				{staffRefusal(claim.error)}
			</p>
		);
	const seen = claim.data;
	const [tone, label] = CLAIM_STATE[seen.state];
	return (
		<div className="min-w-0 space-y-4 text-sm">
			<div className={CARD}>
				<h2 className="text-base font-semibold">
					{seen.name ?? "이름 모름"}
					{seen.registration_number &&
						` · ${registrationNumber(seen.kind, seen.registration_number)}`}{" "}
					<Badge tone={tone}>{label}</Badge>
				</h2>
				<p>
					{KIND_LABEL[seen.kind]} · 신청한 회원 <MemberLink of={seen} />{" "}
					{seen.test_member && <Badge tone="idle">시험 회원</Badge>} ·{" "}
					<When iso={seen.claimed_at} />
				</p>
				{seen.waits_for && (
					<p>
						<strong>기다리는 까닭:</strong> {WAITS_FOR[seen.waits_for][1]}
					</p>
				)}
				{seen.refusal_reason && (
					<p>
						<strong>받지 않은 까닭:</strong>{" "}
						{REFUSAL_LABEL[seen.refusal_reason]}
					</p>
				)}
				{seen.roster_office && (
					<p>
						명부의 사무소 {seen.roster_office.registration_number}: 같은 건물이고
						대표 이름이 같습니다.{" "}
						{seen.roster_office.units_compared
							? "호수도 어긋나지 않습니다."
							: "호수는 한쪽에 없어 비교하지 못했습니다."}
					</p>
				)}
				{seen.representatives.length > 0 && (
					<Representatives claim={seen} />
				)}
			</div>
			{seen.confirmed && <Confirmed of={seen.confirmed} />}
			<Papers client={client} claimId={claimId} />
			{seen.state === "waiting" && <Decide client={client} claim={seen} />}
			<Decisions claim={seen} />
		</div>
	);
}

/** Who represents the business now, and what the tax office said of each. */
function Representatives({ claim }: { claim: StaffClaim }) {
	return (
		<table className="w-full text-left">
			<thead className="text-slate-500">
				<tr>
					<th className={TH}>앞에 있는 대표</th>
					<th className={TH}>국세청에 다시 물은 답</th>
					<th className={TH}>물은 때</th>
				</tr>
			</thead>
			<tbody>
				{claim.representatives.map((one) => {
					const [tone, label] = REPRESENTS[one.still_represents];
					return (
						<tr key={one.member_id} className="border-t border-slate-100">
							<td className={TD}>
								<MemberLink of={one} />
							</td>
							<td className={TD}>
								<Badge tone={tone}>{label}</Badge>
								{one.still_represents === "cannot_ask" && (
									<span className="ml-1 text-slate-500">
										확인된 이름이 없어 물을 수 없음 (옛 공짱에서 옴)
									</span>
								)}
							</td>
							<td className={TD}>
								<When iso={one.asked_at} />
							</td>
						</tr>
					);
				})}
			</tbody>
		</table>
	);
}

/** The claimed values, confirmed by the tax office except where it says so; each paper below is compared with these. */
function Confirmed({ of }: { of: NonNullable<StaffClaim["confirmed"]> }) {
	const values: [string, string | null][] = [
		["상호", of.trade_name],
		["개업일", of.opened_on],
		["업태", of.sector],
		["종목", of.item],
		["법인등록번호", of.corporate_registration_number],
	];
	return (
		<div className={CARD}>
			<h3 className="font-semibold">신청의 값</h3>
			<dl className="grid grid-cols-[8rem_1fr] gap-x-3 gap-y-1">
				{values.map(([name, value]) => (
					<div key={name} className="contents">
						<dt className="text-slate-500">{name}</dt>
						<dd>
							{value ?? <span className="text-slate-500">확인한 값 없음</span>}
						</dd>
					</div>
				))}
			</dl>
			{of.unconfirmed.length > 0 && (
				<p className="text-amber-700">
					국세청이 확인하지 않은 칸:{" "}
					{of.unconfirmed.map((field) => FIELD_LABEL[field]).join(", ")}. 등록증
					사진에서 확인하세요.
				</p>
			)}
		</div>
	);
}

/** The papers of a claim, each opened in this place as the 서류 screen shows it. */
function Papers({
	client,
	claimId,
}: {
	client: DawneerClient;
	claimId: string;
}) {
	const [opened, setOpened] = useState<string | null>(null);
	const papers = useQuery({
		queryKey: ["staff-documents", "claim", claimId],
		queryFn: () => client.staffDocuments({ claim_id: claimId }),
		refetchOnReconnect: false,
		gcTime: 0,
	});
	return (
		<div className="space-y-3">
			<div className={CARD}>
				<h3 className="font-semibold">낸 서류</h3>
				{papers.isPending && <p className="text-slate-500">불러오는 중…</p>}
				{papers.isError && (
					<p role="alert" className="text-red-700">
						{staffRefusal(papers.error)}
					</p>
				)}
				{papers.data?.items.length === 0 && (
					<p className="text-slate-500">
						서류 없이 직접 적은 신청이거나, 서류를 이미 지웠습니다.
					</p>
				)}
				<ul className="space-y-2">
					{papers.data?.items.map((row) => {
						const [tone, label] = STATE[row.state];
						const shown = opened === row.document_id;
						return (
							<li
								key={row.document_id}
								className="flex flex-wrap items-center gap-2"
							>
								<button
									type="button"
									aria-expanded={shown}
									onClick={() => setOpened(shown ? null : row.document_id)}
									className={PLAIN}
								>
									{PAPER_LABEL[row.kind]} {shown ? "닫기" : "열기"}
								</button>
								<Badge tone={tone}>{label}</Badge>
								{row.masking === "waiting" && (
									<Badge tone="bad">번호를 먼저 가려야 함</Badge>
								)}
							</li>
						);
					})}
				</ul>
			</div>
			{opened && (
				<DocumentView key={opened} client={client} documentId={opened} />
			)}
		</div>
	);
}

/** What staff may do with a claim that waits. Ending the earlier representatives stands beside keeping them only when
 * the tax office denied every one; otherwise asking it again comes first, and ending them needs a reason. */
function Decide({
	client,
	claim,
}: {
	client: DawneerClient;
	claim: StaffClaim;
}) {
	const queries = useQueryClient();
	const [endReason, setEndReason] = useState<EndReason | "">("");
	const [refusal, setRefusal] = useState<
		StaffClaim["refusal_choices"][number] | null
	>(null);
	const key = ["staff-claim", claim.claim_id];
	const reread = (error: Error) => {
		// What was seen is no longer how it stands: it is read again under the refusal.
		if (error instanceof ApiError && error.status === 409)
			void queries.invalidateQueries({ queryKey: key });
	};
	const ask = useMutation({
		mutationFn: () => client.staffAskRepresentatives(claim.claim_id),
		onSuccess: (now) => queries.setQueryData(key, now),
		onError: reread,
	});
	const decide = useMutation({
		mutationFn: (decision: StaffDecision) =>
			client.staffDecideClaim(claim.claim_id, decision),
		onSuccess: (now) => {
			queries.setQueryData(key, now);
			void queries.invalidateQueries({ queryKey: ["staff-claims"] });
		},
		onError: reread,
	});
	const failed = decide.error ?? ask.error;
	const busy = decide.isPending || ask.isPending;
	const blocked = busy || claim.masking_waits;
	const earlier = claim.representatives.length;
	const may = ending(claim.representatives);
	const { fingerprint } = claim;
	const name = claim.name ?? "이 조직";
	const now: [string, string][] = [
		["신청", name],
		["앞에 있는 대표", earlier > 0 ? `${earlier}명` : "없음"],
	];
	const joins = `신청한 회원이 ${name}의 대표가 되고 알림을 받습니다.`;
	const approve = (note: string, end: boolean) =>
		decide.mutate({
			decision: "approve",
			end_earlier_representatives: end,
			end_reason: end && endReason ? endReason : null,
			note,
			fingerprint,
		});
	const endEarlier = (
		<ConfirmAction
			label="앞 대표를 끝내고 받기"
			title={`${name}: 앞 대표를 끝내고 받기`}
			now={now}
			effects={[
				joins,
				`앞에 있는 대표 ${earlier}명의 소속이 바로 끝나고, 끝났다는 알림을 받습니다.`,
				"끝난 대표의 소속은 그 회원의 화면에서 되돌릴 수 있습니다.",
			]}
			memo={MEMO}
			className={PLAIN}
			disabled={blocked}
			incomplete={may === "needs_reason" && !endReason}
			onConfirm={(note) => approve(note, true)}
		>
			{may === "needs_reason" && (
				<label className="block">
					<span className="text-slate-500">앞 대표를 끝내는 까닭 (필수)</span>
					<select
						className="mt-1 block w-full rounded border border-slate-300 p-1.5"
						value={endReason}
						onChange={(event) => setEndReason(event.target.value as EndReason)}
					>
						<option value="" disabled>
							고르세요
						</option>
						{Object.entries(END_REASON_LABEL).map(([id, label]) => (
							<option key={id} value={id}>
								{label}
							</option>
						))}
					</select>
				</label>
			)}
		</ConfirmAction>
	);
	return (
		<div className={CARD}>
			<h3 className="font-semibold">결정</h3>
			{claim.masking_waits && (
				<p className="text-amber-700">
					주민등록번호를 아직 다 가리지 않은 서류가 있습니다. 위에서 그 서류를
					열어 먼저 가려 주세요.
				</p>
			)}
			<div className="flex flex-wrap gap-2">
				{may === "needs_reason" && (
					<button
						type="button"
						disabled={busy}
						onClick={() => ask.mutate()}
						className={STRONG}
					>
						{ask.isPending ? "묻는 중…" : "국세청에 다시 묻기"}
					</button>
				)}
				<ConfirmAction
					label={
						earlier === 0
							? "받기"
							: `${earlier === 1 ? "둘 다" : "모두"} 대표로 받기`
					}
					title={`${name} 신청 받기`}
					now={now}
					effects={
						earlier > 0
							? [joins, `앞에 있는 대표 ${earlier}명도 그대로 대표입니다.`]
							: [joins]
					}
					memo={MEMO}
					className={may === "needs_reason" ? PLAIN : STRONG}
					disabled={blocked}
					onConfirm={(note) => approve(note, false)}
				/>
				{may === "denied" && endEarlier}
				<ConfirmAction
					label="거절"
					title={`${name} 신청 거절`}
					now={now}
					effects={[
						"이 신청이 끝나고, 회원이 알림을 받습니다. 회원은 다시 신청할 수 있습니다.",
						"고른 까닭의 이름과 메모는 회원에게 나가지 않고, 아래 다음 할 일만 나갑니다.",
						"앞에 있는 대표는 그대로입니다.",
					]}
					memo={MEMO}
					className="rounded border border-red-300 px-3 py-1.5 text-red-700 disabled:opacity-40"
					disabled={blocked}
					incomplete={!refusal}
					onConfirm={(note) =>
						refusal &&
						decide.mutate({
							decision: "refuse",
							reason: refusal.reason,
							note,
							fingerprint,
						})
					}
				>
					<label className="block">
						<span className="text-slate-500">까닭 (필수)</span>
						<select
							className="mt-1 block w-full rounded border border-slate-300 p-1.5"
							value={refusal?.reason ?? ""}
							onChange={(event) =>
								setRefusal(
									claim.refusal_choices.find(
										(choice) => choice.reason === event.target.value,
									) ?? null,
								)
							}
						>
							<option value="" disabled>
								고르세요
							</option>
							{claim.refusal_choices.map((choice) => (
								<option key={choice.reason} value={choice.reason}>
									{REFUSAL_LABEL[choice.reason]}
								</option>
							))}
						</select>
						{refusal && (
							<span className="mt-1 block">
								회원에게는 {NEXT_STEP_LABEL[refusal.next_step]}
							</span>
						)}
					</label>
				</ConfirmAction>
			</div>
			{may === "needs_reason" && (
				<div className="space-y-2 border-t border-slate-100 pt-3">
					<p className="text-slate-500">
						국세청이 앞 대표를 아니라고 하지 않았습니다. 서류로 확인했을 때만 까닭을
						적고 끝내세요.
					</p>
					{endEarlier}
				</div>
			)}
			{failed && (
				<p role="alert" className="text-red-700">
					{staffRefusal(failed)}
				</p>
			)}
		</div>
	);
}

/** Every move of a claim, the oldest first. */
function Decisions({ claim }: { claim: StaffClaim }) {
	return (
		<div className={CARD}>
			<h3 className="font-semibold">지나온 결정</h3>
			<ol className="space-y-2">
				{claim.decisions.map((move) => {
					const [tone, label] = CLAIM_STATE[move.state];
					return (
						<li key={`${move.decided_at}-${move.state}`}>
							<Badge tone={tone}>{label}</Badge> <When iso={move.decided_at} />{" "}
							{move.decided_by_staff_id
								? `직원 ${move.decided_by_staff_id}`
								: "저절로"}
							{move.waits_for && ` · ${WAITS_FOR[move.waits_for][0]}`}
							{move.refusal_reason && ` · ${REFUSAL_LABEL[move.refusal_reason]}`}
							{move.note && (
								<p className="whitespace-pre-line text-slate-600">
									{move.note}
								</p>
							)}
						</li>
					);
				})}
			</ol>
			{claim.decisions.length === 0 && (
				<p className="text-slate-500">아직 없습니다.</p>
			)}
		</div>
	);
}
