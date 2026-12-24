import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { type ReactNode, useState } from "react";

import type {
	DawneerClient,
	NewSuspension,
	StaffMembership,
	StaffMemberships,
	StaffPlacement,
} from "../api/client";
import { ConfirmAction } from "../components/ConfirmAction";
import { Badge, When } from "../components/OperationsTables";
import {
	ENDED_LABEL,
	KIND_LABEL,
	ROLE_LABEL,
	RULE_LABEL,
	registrationNumber,
	STANDING,
	staffRefusal,
	VERIFIED_LABEL,
} from "../lib/claims";
import { DocumentCard, MemberLink } from "./DocumentCard";
import { MemberTabs } from "./MemberTabs";

const CARD = "space-y-3 rounded-lg bg-white p-4 text-sm shadow-sm";
const INPUT = "mt-1 block w-full rounded border border-slate-300 p-1.5";
const TD = "py-2 pr-3 align-top";
const MEMO = "메모 (필수, 확인한 서류와 이유. 개인정보는 적지 마세요)";

/** A member found by e-mail or phone: their places in offices and businesses, which staff end, put back and add on the
 * documents they checked, and their suspension. */
export function MemberPage({
	client,
	opened,
}: {
	client: DawneerClient;
	/** The member a link names. */
	opened: string | null;
}) {
	const [contact, setContact] = useState("");
	const lookup = useMutation({
		mutationFn: () => client.staffLookupMember(contact.trim()),
		onSuccess: (found) => {
			const [only, ...others] = found;
			if (only && others.length === 0)
				window.location.hash = `/members/${only.member_id}`;
		},
	});
	return (
		<section className="space-y-4">
			<MemberTabs current="members" />
			<form
				className="flex flex-wrap items-end gap-2 rounded-lg bg-white p-4 text-sm shadow-sm"
				onSubmit={(event) => {
					event.preventDefault();
					lookup.mutate();
				}}
			>
				<label className="block">
					<span className="text-slate-500">회원의 이메일이나 휴대폰 번호</span>
					<input
						className="mt-1 block w-72 rounded border border-slate-300 p-1.5"
						maxLength={320}
						value={contact}
						onChange={(event) => setContact(event.target.value)}
					/>
				</label>
				<button
					type="submit"
					disabled={!contact.trim() || lookup.isPending}
					className="rounded bg-slate-900 px-4 py-1.5 text-white disabled:opacity-40"
				>
					회원 찾기
				</button>
				{lookup.isError && (
					<p role="alert" className="text-red-700">
						{staffRefusal(lookup.error)}
					</p>
				)}
				{lookup.data?.length === 0 && (
					<p className="text-slate-500">그 이메일이나 번호를 쓰는 회원이 없습니다.</p>
				)}
				{lookup.data && lookup.data.length > 1 && (
					<ul className="flex flex-wrap gap-2">
						{lookup.data.map((found) => (
							<li key={found.member_id}>
								<MemberLink of={found} />
							</li>
						))}
					</ul>
				)}
			</form>
			{opened && <OneMember key={opened} client={client} memberId={opened} />}
		</section>
	);
}

function OneMember({
	client,
	memberId,
}: {
	client: DawneerClient;
	memberId: string;
}) {
	const queries = useQueryClient();
	const [done, setDone] = useState<string | null>(null);
	const key = ["staff-memberships", memberId];
	const places = useQuery({
		queryKey: key,
		queryFn: () => client.staffMemberships(memberId),
		// Every read is one audit event.
		refetchOnReconnect: false,
		gcTime: 0,
	});
	const settled = {
		onMutate: () => setDone(null),
		onSettled: () => void queries.invalidateQueries({ queryKey: key }),
	};
	const place = useMutation({
		...settled,
		mutationFn: (placement: StaffPlacement) =>
			client.staffPlaceMember(memberId, placement),
		onSuccess: () => setDone("소속으로 넣었습니다."),
	});
	const end = useMutation({
		...settled,
		mutationFn: (ended: { organizationId: string; note: string }) =>
			client.staffEndMembership(memberId, ended.organizationId, ended.note),
		onSuccess: () => setDone("소속을 끝냈습니다."),
	});
	const busy = place.isPending || end.isPending;
	const failed = place.error ?? end.error;
	return (
		<>
			<div className={CARD}>
				<h2 className="font-semibold">
					{places.data ? (places.data.member_name ?? "이름 모름") : "회원"}{" "}
					<span className="font-mono text-xs font-normal text-slate-500">
						{memberId}
					</span>
				</h2>
				{places.isPending && <p className="text-slate-500">불러오는 중…</p>}
				{places.isError && (
					<p role="alert" className="text-red-700">
						{staffRefusal(places.error)}
					</p>
				)}
				{places.data && (
					<Suspended
						client={client}
						memberId={memberId}
						of={places.data}
						settled={settled.onSettled}
					/>
				)}
				{places.data?.memberships.length === 0 && (
					<p className="text-slate-500">소속된 곳이 없습니다.</p>
				)}
				{places.data && places.data.memberships.length > 0 && (
					<table className="w-full text-left">
						<thead className="text-slate-500">
							<tr>
								<th className={`${TD} font-medium`}>곳</th>
								<th className={`${TD} font-medium`}>역할</th>
								<th className={`${TD} font-medium`}>확인</th>
								<th className={`${TD} font-medium`}>들어온 때</th>
								<th className={`${TD} font-medium`}>끝난 때</th>
								<th className={TD} />
							</tr>
						</thead>
						<tbody>
							{places.data.memberships.map((one) => (
								<Place
									key={`${one.organization.organization_id}-${one.joined_at}`}
									of={one}
									busy={busy}
									onEnd={(note) =>
										end.mutate({
											organizationId: one.organization.organization_id,
											note,
										})
									}
									onReturn={(note) =>
										place.mutate({
											kind: one.organization.kind,
											sigungu_code: one.organization.sigungu_code,
											registration_number: one.organization.registration_number,
											role: one.role,
											note,
										})
									}
								/>
							))}
						</tbody>
					</table>
				)}
				{done && <p role="status">{done}</p>}
				{failed && !busy && !done && (
					<p role="alert" className="text-red-700">
						{staffRefusal(failed)}
					</p>
				)}
			</div>
			<NewPlace busy={busy} onPlace={(placement) => place.mutate(placement)} />
			<MemberDocuments client={client} memberId={memberId} />
		</>
	);
}

/** Whether the member is suspended, with the acts that suspend them, change it and lift it. */
function Suspended({
	client,
	memberId,
	of: { member_name, suspension },
	settled,
}: {
	client: DawneerClient;
	memberId: string;
	of: StaffMemberships;
	settled: () => void;
}) {
	const [rule, setRule] = useState<NewSuspension["rule"] | "">("");
	const [day, setDay] = useState("");
	const [endless, setEndless] = useState(false);
	const suspend = useMutation({
		mutationFn: (suspension: NewSuspension) =>
			client.staffSuspendMember(memberId, suspension),
		onSettled: settled,
	});
	const lift = useMutation({
		mutationFn: (note: string) => client.staffEndSuspension(memberId, note),
		onSettled: settled,
	});
	const busy = suspend.isPending || lift.isPending;
	const last = suspend.submittedAt > lift.submittedAt ? suspend : lift;
	const stands = suspension ? (
		<>
			{suspension.until ? (
				<>
					<When iso={suspension.until} /> 까지
				</>
			) : (
				"끝나는 날 없음"
			)}
			{suspension.rule && ` · ${RULE_LABEL[suspension.rule]}`}
		</>
	) : (
		"정지되지 않음"
	);
	const now: [string, ReactNode][] = [
		["회원", member_name ?? "이름 모름"],
		["정지", stands],
	];
	return (
		<div className="flex flex-wrap items-center gap-2">
			{suspension ? (
				<>
					<Badge tone="bad">정지됨</Badge> <span>{stands}</span>
				</>
			) : (
				<Badge tone="ok">쓸 수 있음</Badge>
			)}
			<ConfirmAction
				label={suspension ? "정지 바꾸기" : "정지"}
				title={suspension ? "회원 정지 바꾸기" : "회원 정지"}
				now={now}
				effects={[
					"다음 요청부터 새로 하는 일이 모두 막힙니다. 로그인해 내 정보를 보고, 문의하고, 탈퇴하는 것은 됩니다.",
					"회원에게 어긴 항과 끝나는 날이 보입니다. 메모는 보이지 않습니다.",
					"끝나는 날이 지나면 저절로 풀립니다.",
				]}
				memo="메모 (필수, 무엇을 보고 정했는지. 개인정보는 적지 마세요)"
				disabled={busy}
				incomplete={!rule || !(day || endless)}
				onConfirm={(note) =>
					rule &&
					suspend.mutate({
						rule,
						// The whole of that day here.
						until: endless
							? null
							: new Date(`${day}T23:59:59+09:00`).toISOString(),
						note,
					})
				}
				className="rounded border border-red-300 px-2 py-0.5 text-red-700 disabled:opacity-40"
			>
				<label className="block">
					<span className="text-slate-500">어긴 항 (필수)</span>
					<select
						className={INPUT}
						value={rule}
						onChange={(event) =>
							setRule(event.target.value as NewSuspension["rule"])
						}
					>
						<option value="" disabled>
							고르세요
						</option>
						{Object.entries(RULE_LABEL).map(([id, label]) => (
							<option key={id} value={id}>
								{label}
							</option>
						))}
					</select>
				</label>
				<label className="block">
					<span className="text-slate-500">
						끝나는 날 (필수, 그날까지 정지됩니다)
					</span>
					<input
						type="date"
						className={INPUT}
						disabled={endless}
						value={day}
						onChange={(event) => setDay(event.target.value)}
					/>
				</label>
				<label className="flex items-center gap-2">
					<input
						type="checkbox"
						checked={endless}
						onChange={(event) => setEndless(event.target.checked)}
					/>
					끝나는 날 없이 정지
				</label>
			</ConfirmAction>
			{suspension && (
				<ConfirmAction
					label="정지 풀기"
					title="회원 정지 풀기"
					now={now}
					effects={["회원이 바로 전처럼 쓸 수 있습니다."]}
					memo="메모 (필수, 푸는 이유. 개인정보는 적지 마세요)"
					disabled={busy}
					onConfirm={(note) => lift.mutate(note)}
					className="rounded border border-slate-300 px-2 py-0.5 disabled:opacity-40"
				/>
			)}
			{last.isError && !busy && (
				<p role="alert" className="text-red-700">
					{staffRefusal(last.error, "회원을 정지할 역할(Admin, Operator)")}
				</p>
			)}
		</div>
	);
}

function Place({
	of: { organization, role, active, ended_at, ended_reason, ...place },
	busy,
	onEnd,
	onReturn,
}: {
	of: StaffMembership;
	busy: boolean;
	onEnd: (note: string) => void;
	onReturn: (note: string) => void;
}) {
	const number = registrationNumber(
		organization.kind,
		organization.registration_number,
	);
	const name = organization.name ?? KIND_LABEL[organization.kind];
	const [tone, standing] = STANDING[organization.standing];
	const now: [string, string][] = [
		["곳", `${name} · ${number}`],
		["역할", ROLE_LABEL[role]],
	];
	return (
		<tr className="border-t border-slate-100">
			<td className={TD}>
				{name} <Badge tone={tone}>{standing}</Badge>
				<span className="block font-mono text-slate-500">
					{KIND_LABEL[organization.kind]}
					{organization.sigungu_code && ` ${organization.sigungu_code}`} ·{" "}
					{number}
				</span>
			</td>
			<td className={TD}>{ROLE_LABEL[role]}</td>
			<td className={TD}>{VERIFIED_LABEL[place.verified_through]}</td>
			<td className={TD}>
				<When iso={place.joined_at} />
			</td>
			<td className={TD}>
				{active ? (
					<Badge tone="ok">지금 소속</Badge>
				) : (
					<>
						<When iso={ended_at} />
						{ended_reason && (
							<span className="block text-slate-500">
								{ENDED_LABEL[ended_reason]}
							</span>
						)}
					</>
				)}
			</td>
			<td className={`${TD} text-right`}>
				{active ? (
					<ConfirmAction
						label="끝내기"
						title="소속 끝내기"
						now={now}
						effects={[
							"이곳의 매물과 문의를 다루는 일을 바로 못 하게 됩니다.",
							"이 회원이 올린 매물은 내려가지 않고 이곳에 남습니다.",
							"되돌리려면 이 줄에서 되돌리기를 누릅니다.",
						]}
						memo={MEMO}
						disabled={busy}
						onConfirm={onEnd}
						className="rounded border border-red-300 px-2 py-0.5 text-red-700 disabled:opacity-40"
					/>
				) : (
					<ConfirmAction
						label="되돌리기"
						title="끝난 소속 되돌리기"
						now={now}
						effects={[
							"회원이 같은 역할로 다시 소속됩니다.",
							"그 사이 들어온 다른 대표는 그대로입니다.",
						]}
						memo={MEMO}
						disabled={busy}
						onConfirm={onReturn}
						className="rounded border border-slate-300 px-2 py-0.5 disabled:opacity-40"
					/>
				)}
			</td>
		</tr>
	);
}

const DIGITS = /[^0-9]/g;

/** Puts the member in an office or a business that is not in the list above. */
function NewPlace({
	busy,
	onPlace,
}: {
	busy: boolean;
	onPlace: (placement: StaffPlacement) => void;
}) {
	const [kind, setKind] = useState<StaffPlacement["kind"]>("brokerage");
	const [sigungu, setSigungu] = useState("");
	const [number, setNumber] = useState("");
	const [role, setRole] = useState<StaffPlacement["role"]>("broker");
	const [note, setNote] = useState("");
	const office = kind === "brokerage";
	const written = office ? number.trim() : number.replace(DIGITS, "");
	const named = office
		? /^[0-9]{5}$/.test(sigungu.trim()) && written !== ""
		: written.length === 10;
	return (
		<form
			className={CARD}
			onSubmit={(event) => {
				event.preventDefault();
				onPlace({
					kind,
					sigungu_code: office ? sigungu.trim() : null,
					registration_number: written,
					role: office ? role : "representative",
					note: note.trim(),
				});
			}}
		>
			<h3 className="font-semibold">소속에 넣기</h3>
			<p className="text-slate-500">
				신청으로 확인되지 않는 회원을, 서류를 직접 확인하고 넣습니다.
			</p>
			<div className="grid gap-2 sm:grid-cols-4">
				<label className="block">
					<span className="text-slate-500">갈래</span>
					<select
						className={INPUT}
						value={kind}
						onChange={(event) =>
							setKind(event.target.value as StaffPlacement["kind"])
						}
					>
						{Object.entries(KIND_LABEL).map(([id, label]) => (
							<option key={id} value={id}>
								{label}
							</option>
						))}
					</select>
				</label>
				{office && (
					<label className="block">
						<span className="text-slate-500">시군구 코드 (5자리)</span>
						<input
							className={`${INPUT} font-mono`}
							inputMode="numeric"
							maxLength={5}
							value={sigungu}
							onChange={(event) => setSigungu(event.target.value)}
						/>
					</label>
				)}
				<label className="block">
					<span className="text-slate-500">
						{office ? "중개사무소 등록번호" : "사업자등록번호 (10자리)"}
					</span>
					<input
						className={`${INPUT} font-mono`}
						maxLength={64}
						value={number}
						onChange={(event) => setNumber(event.target.value)}
					/>
				</label>
				{office && (
					<label className="block">
						<span className="text-slate-500">역할</span>
						<select
							className={INPUT}
							value={role}
							onChange={(event) =>
								setRole(event.target.value as StaffPlacement["role"])
							}
						>
							{Object.entries(ROLE_LABEL).map(([id, label]) => (
								<option key={id} value={id}>
									{label}
								</option>
							))}
						</select>
					</label>
				)}
			</div>
			<label className="block">
				<span className="text-slate-500">{MEMO}</span>
				<textarea
					className={INPUT}
					rows={3}
					maxLength={2000}
					value={note}
					onChange={(event) => setNote(event.target.value)}
				/>
			</label>
			<button
				type="submit"
				disabled={busy || !named || note.trim() === ""}
				className="rounded bg-slate-900 px-4 py-1.5 text-white disabled:opacity-40"
			>
				소속으로 넣기
			</button>
		</form>
	);
}

/** The member's documents, asked for only when staff open them: each look is audited and its links last minutes. */
function MemberDocuments({
	client,
	memberId,
}: {
	client: DawneerClient;
	memberId: string;
}) {
	const documents = useMutation({
		mutationFn: () => client.staffMemberDocuments(memberId),
	});
	return (
		<div className="space-y-4 text-sm">
			<div className={CARD}>
				<h3 className="font-semibold">올린 서류</h3>
				<button
					type="button"
					disabled={documents.isPending}
					onClick={() => documents.mutate()}
					className="self-start underline disabled:opacity-40"
				>
					{documents.data ? "다시 보기" : "서류 보기"}
				</button>
				{documents.data?.length === 0 && (
					<p className="text-slate-500">올린 서류가 없습니다.</p>
				)}
				{documents.isError && (
					<p role="alert" className="text-red-700">
						{staffRefusal(documents.error)}
					</p>
				)}
			</div>
			{documents.data?.map((document) => (
				<DocumentCard
					key={document.document_id}
					client={client}
					document={document}
					onAgain={() => documents.mutate()}
				/>
			))}
		</div>
	);
}
