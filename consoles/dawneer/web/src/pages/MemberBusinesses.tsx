import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import type { DawneerClient } from "../api/client";
import { ConfirmAction } from "../components/ConfirmAction";

const VERIFIED_LABEL: Record<string, string> = {
	nts: "국세청 조회",
	"gongzzang-import": "옛 공짱에서 옮김",
	staff: "직원 확인",
};

/** 123-45-67890. */
function businessNo(no: string): string {
	return no.length === 10
		? `${no.slice(0, 3)}-${no.slice(3, 5)}-${no.slice(5)}`
		: no;
}

/**
 * Staff put a member in a business as its 대표, or take them out, on the documents they checked (직거래), for when the
 * tax office cannot be asked. The same rule as an office: a new membership version with the staff member and the memo,
 * and an audit event naming who and which business, never the memo.
 */
export function MemberBusinesses({
	client,
	memberId,
	onNotice,
	describe,
}: {
	client: DawneerClient;
	memberId: string;
	onNotice: (notice: string | null) => void;
	describe: (error: unknown) => string;
}) {
	const queries = useQueryClient();
	const [no, setNo] = useState("");
	const [evidence, setEvidence] = useState("");
	const [removal, setRemoval] = useState("");
	const businesses = useQuery({
		queryKey: ["staff-businesses", memberId],
		queryFn: () => client.staffMemberBusinesses(memberId),
	});
	const refresh = () =>
		void queries.invalidateQueries({
			queryKey: ["staff-businesses", memberId],
		});
	const place = useMutation({
		mutationFn: () =>
			client.staffPlaceMemberInBusiness(memberId, {
				business_no: no.replace(/[^0-9]/g, ""),
				evidence: evidence.trim(),
			}),
		onSuccess: () => {
			onNotice("사업자 대표로 넣었습니다.");
			setEvidence("");
			refresh();
		},
		onError: (e) => onNotice(describe(e)),
	});
	const remove = useMutation({
		mutationFn: (businessId: string) =>
			client.staffRemoveMemberFromBusiness(
				memberId,
				businessId,
				removal.trim(),
			),
		onSuccess: () => {
			onNotice("사업자 대표에서 뺐습니다.");
			setRemoval("");
			refresh();
		},
		onError: (e) => onNotice(describe(e)),
	});
	const busy = place.isPending || remove.isPending;
	const placeable =
		no.replace(/[^0-9]/g, "").length === 10 && evidence.trim() !== "";

	return (
		<div className="space-y-4 border-t border-slate-100 pt-4">
			<h3 className="font-semibold">사업자 (직거래)</h3>
			{businesses.isPending && <p className="text-slate-500">불러오는 중…</p>}
			{businesses.isError && (
				<p className="text-red-700">{describe(businesses.error)}</p>
			)}
			{businesses.data &&
				(businesses.data.length === 0 ? (
					<p className="text-sm text-slate-500">
						대표로 있는 사업자가 없습니다.
					</p>
				) : (
					<ul className="space-y-1 text-sm">
						{businesses.data.map((b) => (
							<li
								key={b.business_id}
								className="flex items-center justify-between"
							>
								<span>
									<span className="font-mono">{businessNo(b.business_no)}</span>{" "}
									· {VERIFIED_LABEL[b.verified_by] ?? b.verified_by}
								</span>
								<ConfirmAction
									label="빼기"
									question={`이 회원을 사업자 ${businessNo(b.business_no)} 의 대표에서 뺄까요? 그 사업자의 일을 바로 못 하게 됩니다.`}
									disabled={busy || !removal.trim()}
									onConfirm={() => {
										onNotice(null);
										remove.mutate(b.business_id);
									}}
									className="rounded border border-red-300 px-2 py-0.5 text-red-700 disabled:opacity-40"
								/>
							</li>
						))}
					</ul>
				))}
			<label className="block text-sm">
				<span className="text-slate-500">
					사업자에서 뺄 때 근거 (필수, 폐업·대표 교체 등 확인한 것 — 개인정보는
					적지 마세요)
				</span>
				<textarea
					className="mt-1 w-full rounded border border-slate-300 p-2"
					rows={2}
					maxLength={2000}
					value={removal}
					onChange={(e) => setRemoval(e.target.value)}
				/>
			</label>
			<label className="block text-sm">
				<span className="text-slate-500">사업자등록번호 (10자리)</span>
				<input
					className="mt-1 block rounded border border-slate-300 p-1.5 font-mono"
					inputMode="numeric"
					maxLength={12}
					value={no}
					onChange={(e) => setNo(e.target.value)}
				/>
			</label>
			<label className="block text-sm">
				<span className="text-slate-500">
					근거 (필수, 사업자등록증·대표 신분 확인 메모 — 개인정보는 적지 마세요)
				</span>
				<textarea
					className="mt-1 w-full rounded border border-slate-300 p-2"
					rows={3}
					maxLength={2000}
					value={evidence}
					onChange={(e) => setEvidence(e.target.value)}
				/>
			</label>
			<button
				type="button"
				disabled={busy || !placeable}
				onClick={() => {
					onNotice(null);
					place.mutate();
				}}
				className="rounded bg-slate-900 px-4 py-1.5 text-sm text-white disabled:opacity-40"
			>
				사업자 대표로 넣기
			</button>
		</div>
	);
}
