import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import type {
	DawneerClient,
	StaffBrokerageMembership,
	StaffBrokeragePlacement,
} from "../api/client";
import { ApiError } from "../api/client";
import { ConfirmAction } from "../components/ConfirmAction";
import { BusinessRequests, Certificates, Documents } from "./BusinessRequests";
import { MemberBusinesses } from "./MemberBusinesses";
import { WaitingPapers } from "./WaitingPapers";

const ROLE_LABEL: Record<StaffBrokerageMembership["role"], string> = {
	representative: "대표 공인중개사",
	broker: "소속 공인중개사",
	assistant: "중개보조원",
};
const PLACED_ROLES: StaffBrokeragePlacement["role"][] = [
	"representative",
	"broker",
	"assistant",
];
const VERIFIED_LABEL: Record<string, string> = {
	registry: "명부",
	vworld_live: "브이월드 조회",
	invite: "대표의 초대 코드",
	"gongzzang-import": "옛 공짱에서 옮김",
	staff: "직원 확인",
};

function message(error: unknown): string {
	if (error instanceof ApiError) {
		if (error.status === 403)
			return `권한이 없습니다(사무소 확인 역할 필요): ${error.message}`;
		if (error.status === 404)
			return "회원을 찾지 못했습니다(탈퇴했거나 없는 회원).";
		if (error.status === 422) return `입력을 확인해 주세요: ${error.message}`;
		return error.message;
	}
	return error instanceof Error ? error.message : String(error);
}

/**
 * Staff put a member in a brokerage office, or take them out, on the documents they checked: for an office NICE
 * cannot verify, or one the roster lists late. Each change is a new membership version with the staff member and the
 * memo, and an audit event naming who and which office (the memo stays out of the audit, which is never erased).
 */
export function OfficeMembersPage({ client }: { client: DawneerClient }) {
	const queries = useQueryClient();
	const [phone, setPhone] = useState("");
	const [members, setMembers] = useState<string[] | null>(null);
	const [memberId, setMemberId] = useState<string | null>(null);
	const [form, setForm] = useState<StaffBrokeragePlacement>({
		sigungu_code: "",
		registration_no: "",
		role: "broker",
		evidence: "",
	});
	const [notice, setNotice] = useState<string | null>(null);

	const lookup = useMutation({
		mutationFn: () => client.staffLookupMember(phone.trim()),
		onSuccess: (found) => {
			const ids = found.map((m) => m.member_id);
			setMembers(ids);
			setMemberId(ids.length === 1 ? (ids[0] ?? null) : null);
		},
		onError: (e) => setNotice(message(e)),
	});
	const brokerages = useQuery({
		queryKey: ["staff-brokerages", memberId],
		queryFn: () => client.staffMemberBrokerages(memberId as string),
		enabled: memberId !== null,
	});
	const refresh = () =>
		void queries.invalidateQueries({
			queryKey: ["staff-brokerages", memberId],
		});
	const place = useMutation({
		mutationFn: () =>
			client.staffPlaceMember(memberId as string, {
				...form,
				sigungu_code: form.sigungu_code.trim(),
				registration_no: form.registration_no.trim(),
				evidence: form.evidence.trim(),
			}),
		onSuccess: () => {
			setNotice("소속으로 넣었습니다.");
			setForm({ ...form, evidence: "" });
			refresh();
		},
		onError: (e) => setNotice(message(e)),
	});
	const remove = useMutation({
		mutationFn: ({
			brokerageId,
			evidence,
		}: {
			brokerageId: string;
			evidence: string;
		}) => client.staffRemoveMember(memberId as string, brokerageId, evidence),
		onSuccess: () => {
			setNotice("소속에서 뺐습니다.");
		},
		onError: (e) =>
			setNotice(
				e instanceof ApiError && e.status === 404
					? "지금 소속이 아닙니다. 이미 빠졌을 수 있습니다."
					: message(e),
			),
		onSettled: refresh,
	});
	const busy = place.isPending || remove.isPending;
	const open = (id: string) => {
		setMembers([id]);
		setMemberId(id);
	};
	const placeable =
		/^[0-9]{5}$/.test(form.sigungu_code.trim()) &&
		form.registration_no.trim() !== "" &&
		form.evidence.trim() !== "";

	return (
		<section className="space-y-6">
			<div>
				<h1 className="text-xl font-semibold">중개사무소·사업자 소속</h1>
				<p className="mt-1 text-sm text-slate-500">
					본인인증으로 확인되지 않거나 명부에 늦게 오르는 사무소의 회원을,
					서류를 확인한 직원이 소속으로 넣고 뺍니다. 국세청 조회가 안 되는
					사업자 대표(직거래)도 같은 방식으로 넣고 뺍니다. 근거 메모는 소속
					기록에 남고, 감사 기록에는 누가 어느 사무소·사업자의 몇 번째 판에
					메모를 남겼는지만 남습니다.
				</p>
			</div>

			<WaitingPapers client={client} onOpenMember={open} describe={message} />
			<BusinessRequests
				client={client}
				onNotice={setNotice}
				onOpenMember={open}
				describe={message}
			/>

			<form
				className="flex items-end gap-2 rounded-lg bg-white p-4 shadow-sm"
				onSubmit={(e) => {
					e.preventDefault();
					setNotice(null);
					lookup.mutate();
				}}
			>
				<label className="block text-sm">
					<span className="text-slate-500">서류의 휴대전화 번호</span>
					<input
						className="mt-1 block rounded border border-slate-300 p-1.5"
						value={phone}
						onChange={(e) => setPhone(e.target.value)}
					/>
				</label>
				<button
					type="submit"
					disabled={!phone.trim() || lookup.isPending}
					className="rounded bg-slate-900 px-4 py-1.5 text-sm text-white disabled:opacity-40"
				>
					회원 찾기
				</button>
			</form>

			{members && members.length === 0 && (
				<p className="text-slate-500">그 번호의 회원이 없습니다.</p>
			)}
			{members && members.length > 1 && (
				<div className="flex gap-2 text-sm">
					{members.map((id) => (
						<button
							key={id}
							type="button"
							onClick={() => setMemberId(id)}
							className={`rounded border px-2 py-1 font-mono ${id === memberId ? "border-slate-900" : "border-slate-300"}`}
						>
							{id}
						</button>
					))}
				</div>
			)}

			{memberId && (
				<div className="space-y-4 rounded-lg bg-white p-4 shadow-sm">
					<h2 className="font-semibold">
						회원 <span className="font-mono text-sm">{memberId}</span>
					</h2>
					<div key={memberId} className="flex flex-wrap gap-3 text-sm">
						<Certificates
							client={client}
							memberId={memberId}
							describe={message}
						/>
						<Documents
							client={client}
							memberId={memberId}
							named={[]}
							describe={message}
						/>
					</div>
					{brokerages.isPending && (
						<p className="text-slate-500">불러오는 중…</p>
					)}
					{brokerages.isError && (
						<p className="text-red-700">{message(brokerages.error)}</p>
					)}
					{brokerages.data &&
						(brokerages.data.length === 0 ? (
							<p className="text-sm text-slate-500">
								소속된 사무소가 없습니다.
							</p>
						) : (
							<table className="w-full text-sm">
								<thead className="text-left text-slate-500">
									<tr>
										<th className="py-1">시군구·등록번호</th>
										<th className="py-1">역할</th>
										<th className="py-1">상태</th>
										<th className="py-1">확인</th>
										<th className="py-1" />
									</tr>
								</thead>
								<tbody>
									{brokerages.data.map((b) => (
										<tr
											key={b.brokerage_id}
											className="border-t border-slate-100"
										>
											<td className="py-1 font-mono">
												{b.sigungu_code} · {b.registration_no}
											</td>
											<td className="py-1">{ROLE_LABEL[b.role]}</td>
											<td className="py-1">
												{b.active ? "소속" : "승인 대기"}
											</td>
											<td className="py-1">
												{(b.verified_by && VERIFIED_LABEL[b.verified_by]) ??
													"—"}
											</td>
											<td className="py-1 text-right">
												<ConfirmAction
													label="빼기"
													title="사무소 소속에서 빼기"
													now={[
														["회원", memberId],
														[
															"사무소",
															`${b.sigungu_code} · ${b.registration_no}`,
														],
														["역할", ROLE_LABEL[b.role]],
													]}
													effects={[
														"이 사무소의 매물과 문의를 다루는 일을 바로 못 하게 됩니다.",
														"이 회원이 올린 매물은 내려가지 않고 사무소에 남습니다.",
														"회원에게 알림은 가지 않습니다. 되돌리려면 아래에서 서류를 확인하고 다시 넣습니다.",
													]}
													memo="근거 (필수, 확인한 서류와 이유 — 개인정보는 적지 마세요)"
													disabled={busy || !b.active}
													onConfirm={(evidence) => {
														setNotice(null);
														remove.mutate({
															brokerageId: b.brokerage_id,
															evidence,
														});
													}}
													className="rounded border border-red-300 px-2 py-0.5 text-red-700 disabled:opacity-40"
												/>
											</td>
										</tr>
									))}
								</tbody>
							</table>
						))}

					<h3 className="font-semibold">사무소에 넣기</h3>
					<div className="grid grid-cols-3 gap-2 text-sm">
						<label className="block">
							<span className="text-slate-500">시군구 코드 (5자리)</span>
							<input
								className="mt-1 block w-full rounded border border-slate-300 p-1.5 font-mono"
								inputMode="numeric"
								maxLength={5}
								value={form.sigungu_code}
								onChange={(e) =>
									setForm({ ...form, sigungu_code: e.target.value })
								}
							/>
						</label>
						<label className="block">
							<span className="text-slate-500">등록번호</span>
							<input
								className="mt-1 block w-full rounded border border-slate-300 p-1.5 font-mono"
								maxLength={64}
								value={form.registration_no}
								onChange={(e) =>
									setForm({ ...form, registration_no: e.target.value })
								}
							/>
						</label>
						<label className="block">
							<span className="text-slate-500">역할</span>
							<select
								className="mt-1 block w-full rounded border border-slate-300 p-1.5"
								value={form.role}
								onChange={(e) =>
									setForm({
										...form,
										role: e.target.value as StaffBrokeragePlacement["role"],
									})
								}
							>
								{PLACED_ROLES.map((role) => (
									<option key={role} value={role}>
										{ROLE_LABEL[role]}
									</option>
								))}
							</select>
						</label>
					</div>
					<label className="block text-sm">
						<span className="text-slate-500">
							근거 (필수, 확인한 서류 메모 — 개인정보는 적지 마세요)
						</span>
						<textarea
							className="mt-1 w-full rounded border border-slate-300 p-2"
							rows={3}
							maxLength={2000}
							value={form.evidence}
							onChange={(e) => setForm({ ...form, evidence: e.target.value })}
						/>
					</label>
					<button
						type="button"
						disabled={busy || !placeable}
						onClick={() => {
							setNotice(null);
							place.mutate();
						}}
						className="rounded bg-slate-900 px-4 py-1.5 text-sm text-white disabled:opacity-40"
					>
						소속으로 넣기
					</button>
					<MemberBusinesses
						client={client}
						memberId={memberId}
						onNotice={setNotice}
						describe={message}
					/>
				</div>
			)}
			{notice && <p className="text-sm">{notice}</p>}
		</section>
	);
}
