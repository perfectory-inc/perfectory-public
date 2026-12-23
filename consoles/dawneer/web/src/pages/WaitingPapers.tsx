import { useQuery } from "@tanstack/react-query";

import type { DawneerClient, StaffWaitingPaper } from "../api/client";
import { PaperPages, paperLabel } from "./PaperPages";

const WAITS_LABEL: Record<StaffWaitingPaper["waits_for"], string> = {
	unread: "기계가 읽지 못함",
	still_shown: "가린 뒤에도 번호가 읽힘",
	unsure: "번호를 못 찾았거나 개인·법인 구분이 안 됨",
};

/** The papers whose resident registration numbers the machine left to staff, oldest first. */
export function WaitingPapers({
	client,
	onOpenMember,
	describe,
}: {
	client: DawneerClient;
	onOpenMember: (memberId: string) => void;
	describe: (error: unknown) => string;
}) {
	// Each look is audited and a page's link lasts five minutes, so it is read when opened and not again on its own.
	const papers = useQuery({
		queryKey: ["staff-waiting-papers"],
		queryFn: () => client.staffWaitingPapers(),
		refetchOnWindowFocus: false,
	});
	return (
		<div className="space-y-3 rounded-lg bg-white p-4 text-sm shadow-sm">
			<h2 className="text-base font-semibold">주민등록번호를 가릴 서류</h2>
			{papers.isPending && <p className="text-slate-500">불러오는 중…</p>}
			{papers.isError && (
				<p className="text-red-700">{describe(papers.error)}</p>
			)}
			{papers.data?.length === 0 && (
				<p className="text-slate-500">가릴 서류가 없습니다.</p>
			)}
			{papers.data?.map((paper) => (
				<details key={paper.paper_id}>
					<summary className="cursor-pointer">
						{paperLabel(paper.kind)} {paper.recorded_at.slice(0, 10)} ·{" "}
						{WAITS_LABEL[paper.waits_for]}
					</summary>
					<button
						type="button"
						onClick={() => onOpenMember(paper.member_id)}
						className="font-mono underline"
					>
						회원 {paper.member_id}
					</button>
					<PaperPages
						client={client}
						paperId={paper.paper_id}
						name={paperLabel(paper.kind)}
						paper={paper}
						onPainted={() => {}}
						describe={describe}
					/>
				</details>
			))}
		</div>
	);
}
