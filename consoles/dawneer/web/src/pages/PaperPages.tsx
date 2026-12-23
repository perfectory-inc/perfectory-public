import type { ReactNode } from "react";

import type { StaffBusinessDocument } from "../api/client";

/** A member's paper as its pages in order, the last six digits of each resident registration number painted over; `over`
 * draws on a page (from 1). Each link opens its page for five minutes. */
export function PaperPages({
	name,
	paper,
	over,
}: {
	name: string;
	paper: Pick<StaffBusinessDocument, "masking" | "pages">;
	over?: (page: number) => ReactNode;
}) {
	if (paper.masking === "running")
		return (
			<p className="text-slate-500">
				주민등록번호를 가리는 중 — 잠시 뒤 다시 여세요.
			</p>
		);
	if (paper.pages.length === 0)
		return <p className="text-amber-700">열리지 않는 파일입니다.</p>;
	return (
		<div className="flex flex-col gap-2">
			{paper.masking === "waiting" && (
				<p className="text-amber-700">
					기계가 주민등록번호를 다 가렸는지 확신하지 못한 서류입니다.
				</p>
			)}
			{paper.pages.map((url, at) => (
				<a
					key={url}
					href={url}
					target="_blank"
					rel="noreferrer"
					className="relative block max-w-xl"
				>
					<img
						src={url}
						alt={`${name} ${at + 1}쪽`}
						loading="lazy"
						className="block w-full"
					/>
					{over?.(at + 1)}
				</a>
			))}
		</div>
	);
}
