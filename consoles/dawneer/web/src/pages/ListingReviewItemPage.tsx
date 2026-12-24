import {
	useMutation,
	useQueries,
	useQuery,
	useQueryClient,
} from "@tanstack/react-query";
import { useState } from "react";

import type { DawneerClient, Listing, ReviewedListing } from "../api/client";
import { ApiError } from "../api/client";
import {
	ASSET_TYPE_LABEL,
	CATEGORY_LABEL,
	descriptionText,
	leftOutText,
	LISTING_STATUS_LABEL,
	offeredText,
	priceText,
	refusalMessage,
} from "../lib/listingReview";
import { OwnershipEvidence } from "./OwnershipEvidence";

const message = (error: unknown) =>
	error instanceof ApiError
		? refusalMessage(error.status, error.message, error.reason, error.until)
		: String((error as Error)?.message ?? error);

/** The ownership documents are the member service's, which asks for another role than the review's. */
const documentsMessage = (error: unknown) =>
	error instanceof ApiError
		? error.status === 403
			? "사무소 확인 역할(BrokerVerifier)이 없어 서류를 열 수 없습니다."
			: `서류를 열지 못했습니다(${error.status}): ${error.message}`
		: String((error as Error)?.message ?? error);

/** The parcels under the buildings that the seller keeps, each by its number and area. */
function LeftOut({
	client,
	places,
}: {
	client: DawneerClient;
	places: readonly string[];
}) {
	const reads = useQueries({
		queries: places.map((place) => ({
			queryKey: ["place-parcel", place],
			queryFn: () => client.parcelOfPlace(place),
		})),
	});
	return (
		<ul>
			{places.map((place, at) => (
				<li key={place}>
					{reads[at]?.data
						? leftOutText(reads[at].data)
						: reads[at]?.isError
							? `지번을 불러오지 못했습니다 (장소 ${place})`
							: "불러오는 중…"}
				</li>
			))}
		</ul>
	);
}

/** One listing's newest version: what the seller wrote, and publish or reject at exactly that version. */
export function ListingReviewItemPage({
	client,
	listingId,
}: {
	client: DawneerClient;
	listingId: string;
}) {
	const queries = useQueryClient();
	const listing = useQuery({
		queryKey: ["review-listing", listingId],
		queryFn: () => client.reviewListing(listingId),
	});
	const [reason, setReason] = useState("");
	const [notice, setNotice] = useState<string | null>(null);

	const settled = (next: Listing) => {
		queries.setQueryData<ReviewedListing>(
			["review-listing", listingId],
			(read) => (read ? { ...read, listing: next } : read),
		);
		void queries.invalidateQueries({ queryKey: ["review-listings"] });
		setNotice(
			`${LISTING_STATUS_LABEL[next.status]}(으)로 기록했습니다 — 판 ${next.version}.`,
		);
		setReason("");
	};
	const publish = useMutation({
		mutationFn: (version: number) => client.publishListing(listingId, version),
		onSuccess: settled,
		onError: (e) => setNotice(message(e)),
	});
	const reject = useMutation({
		mutationFn: (version: number) =>
			client.rejectListing(listingId, version, reason.trim()),
		onSuccess: settled,
		onError: (e) => setNotice(message(e)),
	});

	if (listing.isPending) return <p className="text-slate-500">불러오는 중…</p>;
	if (listing.isError)
		return <p className="text-red-700">{message(listing.error)}</p>;
	const data = listing.data.listing;
	const reviewable = data.status === "in_review";
	const busy = publish.isPending || reject.isPending;
	const description = descriptionText(data.description);

	return (
		<section className="space-y-6">
			<div>
				<a href="#/listings" className="text-sm text-blue-700 hover:underline">
					← 매물 검토
				</a>
				<h1 className="mt-2 text-xl font-semibold">
					{(data.category && CATEGORY_LABEL[data.category]) ?? "매물"} ·{" "}
					{priceText(data)}
				</h1>
				<p className="text-sm text-slate-600">
					{LISTING_STATUS_LABEL[data.status]} · 판 {data.version} ·{" "}
					{new Date(data.updated_at).toLocaleString("ko-KR")}
				</p>
			</div>

			<dl className="grid grid-cols-[10rem_1fr] gap-x-4 gap-y-2 rounded-lg bg-white p-4 text-sm shadow-sm">
				<dt className="text-slate-500">대표 자산</dt>
				<dd>{ASSET_TYPE_LABEL[data.asset_type]}</dd>
				<dt className="text-slate-500">필지(PNU)</dt>
				<dd className="font-mono">{data.primary_pnu ?? "—"}</dd>
				<dt className="text-slate-500">장소</dt>
				<dd className="font-mono">{data.place_id ?? "아직 해석되지 않음"}</dd>
				<dt className="text-slate-500">거래 방식</dt>
				<dd>{data.transaction_method === "direct" ? "직거래" : "중개"}</dd>
				<dt className="text-slate-500">사진</dt>
				<dd>{data.photos?.length ?? 0}장</dd>
				<dt className="text-slate-500">태그</dt>
				<dd>{data.tags?.length ? data.tags.join(", ") : "—"}</dd>
				<dt className="text-slate-500">설명</dt>
				<dd className="whitespace-pre-line">{description || "—"}</dd>
				<dt className="text-slate-500">내놓는 것</dt>
				<dd>{offeredText(data)}</dd>
				{data.excluded_place_ids && (
					<>
						<dt className="text-slate-500">빼고 파는 땅</dt>
						<dd>
							<LeftOut client={client} places={data.excluded_place_ids} />
						</dd>
					</>
				)}
			</dl>

			{data.transaction_method === "direct" && (
				<OwnershipEvidence
					client={client}
					listingId={listingId}
					businessId={listing.data.business_id}
					listingPlace={data.place_id}
					describe={documentsMessage}
				/>
			)}

			<div className="space-y-3 rounded-lg bg-white p-4 shadow-sm">
				<h2 className="font-semibold">결정</h2>
				{!reviewable && (
					<p className="text-sm text-amber-700">
						검토 대기 중인 판이 아니라 결정할 수 없습니다.
					</p>
				)}
				<label className="block text-sm">
					<span className="text-slate-500">
						반려 사유 (반려할 때 필수, 감사 기록에 남습니다)
					</span>
					<textarea
						className="mt-1 w-full rounded border border-slate-300 p-2"
						rows={3}
						maxLength={2000}
						value={reason}
						onChange={(e) => setReason(e.target.value)}
					/>
				</label>
				<div className="flex gap-2">
					<button
						type="button"
						disabled={!reviewable || busy}
						onClick={() => {
							setNotice(null);
							publish.mutate(data.version);
						}}
						className="rounded bg-slate-900 px-4 py-1.5 text-sm text-white disabled:opacity-40"
					>
						게시
					</button>
					<button
						type="button"
						disabled={!reviewable || busy || !reason.trim()}
						onClick={() => {
							setNotice(null);
							reject.mutate(data.version);
						}}
						className="rounded border border-red-300 px-4 py-1.5 text-sm text-red-700 disabled:opacity-40"
					>
						반려
					</button>
				</div>
				{notice && <p className="text-sm">{notice}</p>}
			</div>
		</section>
	);
}
