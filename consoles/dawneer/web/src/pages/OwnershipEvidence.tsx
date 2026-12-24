import { useMutation } from "@tanstack/react-query";

import type { DawneerClient } from "../api/client";
import { documentRefusal } from "../lib/documents";
import { DocumentCard } from "./DocumentCard";

/** A direct listing's ownership documents, asked for only when staff open them: each look is audited, and opening the
 * title deed here is what lets the listing be published. */
export function OwnershipEvidence({
	client,
	listingId,
}: {
	client: DawneerClient;
	listingId: string;
}) {
	const documents = useMutation({
		mutationFn: () => client.staffListingOwnership(listingId),
	});
	return (
		<div className="space-y-4 text-sm">
			<div className="space-y-3 rounded-lg bg-white p-4 shadow-sm">
				<h2 className="font-semibold">소유 확인 (등기부)</h2>
				<p className="text-slate-600">
					게시하기 전에 이 매물에 올린 등기부를 열어 확인하세요.
				</p>
				<button
					type="button"
					disabled={documents.isPending}
					onClick={() => documents.mutate()}
					className="underline disabled:opacity-40"
				>
					{documents.data ? "다시 보기" : "올린 서류 보기"}
				</button>
				{documents.isError && (
					<p role="alert" className="text-red-700">
						서류를 열지 못했습니다: {documentRefusal(documents.error)}
					</p>
				)}
				{documents.data?.length === 0 && (
					<p className="text-amber-700">올린 등기부가 없습니다.</p>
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
