import { useMutation, useQueryClient } from "@tanstack/react-query";
import { type PointerEvent, type ReactNode, useState } from "react";

import type {
	DawneerClient,
	PaperBox,
	StaffBusinessDocument,
} from "../api/client";
import { dragged, type Point } from "../lib/paperBox";

const PAPER_LABEL: Record<string, string> = {
	business_certificate: "사업자등록증",
	title_deed: "등기부",
	power_of_attorney: "위임장",
	seal_certificate: "인감증명서",
};

/** What a kind of paper is called; the old Gongzzang's kinds as they came. */
export const paperLabel = (kind: string) => PAPER_LABEL[kind] ?? kind;

/** Where a box is on its page. */
export const placed = (box: Omit<PaperBox, "page">) => ({
	left: `${box.left * 100}%`,
	top: `${box.top * 100}%`,
	width: `${box.width * 100}%`,
	height: `${box.height * 100}%`,
});

/** One page to draw boxes on by dragging. */
function Canvas({
	url,
	name,
	page,
	boxes,
	onDraw,
}: {
	url: string;
	name: string;
	page: number;
	boxes: PaperBox[];
	onDraw: (box: PaperBox) => void;
}) {
	const [drag, setDrag] = useState<{ from: Point; to: Point } | null>(null);
	const at = (event: PointerEvent<HTMLDivElement>): Point => {
		const frame = event.currentTarget.getBoundingClientRect();
		return {
			x: (event.clientX - frame.left) / frame.width,
			y: (event.clientY - frame.top) / frame.height,
		};
	};
	const drawing = drag && dragged(page, drag.from, drag.to);
	return (
		<div
			className="relative max-w-3xl cursor-crosshair touch-none select-none"
			onPointerDown={(event) => {
				event.currentTarget.setPointerCapture(event.pointerId);
				setDrag({ from: at(event), to: at(event) });
			}}
			onPointerMove={(event) => drag && setDrag({ ...drag, to: at(event) })}
			onPointerUp={() => {
				if (drawing) onDraw(drawing);
				setDrag(null);
			}}
			onPointerCancel={() => setDrag(null)}
		>
			<img src={url} alt={name} draggable={false} className="block w-full" />
			{[...boxes, ...(drawing ? [drawing] : [])].map((box, index) => (
				<span
					key={index}
					aria-hidden="true"
					className="pointer-events-none absolute bg-black/70"
					style={placed(box)}
				/>
			))}
		</div>
	);
}

/** A member's paper one page at a time, the last six digits of each resident registration number painted over; `over`
 * draws on a page (from 1). Each link opens its page for five minutes. Staff paint over what the machine left: only the
 * painted pages are kept, and `onPainted` reads the paper again. */
export function PaperPages({
	client,
	paperId,
	name,
	paper,
	over,
	onPainted,
	describe,
}: {
	client: DawneerClient;
	paperId: string;
	name: string;
	paper: Pick<StaffBusinessDocument, "masking" | "pages">;
	over?: (page: number) => ReactNode;
	onPainted: () => void;
	describe: (error: unknown) => string;
}) {
	const queries = useQueryClient();
	const [boxes, setBoxes] = useState<PaperBox[] | null>(null);
	const [turned, setPage] = useState(1);
	const paint = useMutation({
		mutationFn: (drawn: PaperBox[]) => client.staffMaskPaper(paperId, drawn),
		onSuccess: () => {
			setBoxes(null);
			void queries.invalidateQueries({ queryKey: ["staff-documents"] });
			void queries.invalidateQueries({ queryKey: ["staff-business-requests"] });
			onPainted();
		},
	});
	if (paper.masking === "running")
		return (
			<p className="text-slate-500">
				주민등록번호를 가리는 중 — 잠시 뒤 다시 여세요.
			</p>
		);
	const count = paper.pages.length;
	const page = Math.min(turned, count);
	const url = paper.pages[page - 1];
	if (!url)
		return <p className="text-amber-700">열리지 않는 파일입니다.</p>;
	const waiting = paper.masking === "waiting";
	return (
		<div className="flex flex-col gap-2">
			{waiting && (
				<p className="text-amber-700">
					기계가 주민등록번호를 다 가렸는지 확신하지 못한 서류입니다. 직접
					가려야 이 서류로 결정할 수 있습니다.
				</p>
			)}
			{boxes ? (
				<Canvas
					key={url}
					url={url}
					name={`${name} ${page}쪽`}
					page={page}
					boxes={boxes.filter((box) => box.page === page)}
					onDraw={(box) => setBoxes([...boxes, box])}
				/>
			) : (
				<a
					href={url}
					target="_blank"
					rel="noreferrer"
					className="relative block max-w-3xl"
				>
					<img src={url} alt={`${name} ${page}쪽`} className="block w-full" />
					{over?.(page)}
				</a>
			)}
			{count > 1 && (
				<div className="flex items-center gap-2">
					<button
						type="button"
						disabled={page === 1}
						onClick={() => setPage(page - 1)}
						className="rounded border border-slate-300 px-3 py-1 disabled:opacity-40"
					>
						‹ 앞 쪽
					</button>
					<span aria-live="polite">
						{page} / {count}쪽
					</span>
					<button
						type="button"
						disabled={page === count}
						onClick={() => setPage(page + 1)}
						className="rounded border border-slate-300 px-3 py-1 disabled:opacity-40"
					>
						다음 쪽 ›
					</button>
				</div>
			)}
			{boxes ? (
				<div className="flex flex-wrap items-center gap-2">
					<span className="text-slate-600">
						{count > 1 && `${count}쪽을 모두 넘겨 보며 `}주민등록번호의 뒤 6자리마다
						끌어서 상자를 그리세요. 저장하면 가리기
						전 그림은 지워집니다.
					</span>
					<button
						type="button"
						disabled={paint.isPending || (boxes.length === 0 && !waiting)}
						onClick={() => paint.mutate(boxes)}
						className="rounded bg-slate-900 px-2 py-0.5 text-white disabled:opacity-40"
					>
						{boxes.length === 0
							? "가릴 번호 없음"
							: `${boxes.length}곳 가려서 저장`}
					</button>
					<button
						type="button"
						disabled={paint.isPending || boxes.length === 0}
						onClick={() => setBoxes(boxes.slice(0, -1))}
						className="rounded border border-slate-300 px-2 py-0.5 disabled:opacity-40"
					>
						마지막 상자 지우기
					</button>
					<button
						type="button"
						disabled={paint.isPending}
						onClick={() => setBoxes(null)}
						className="underline disabled:opacity-40"
					>
						그만두기
					</button>
				</div>
			) : (
				<button
					type="button"
					onClick={() => setBoxes([])}
					className="self-start underline"
				>
					번호 가리기
				</button>
			)}
			{paint.isError && (
				<p role="alert" className="text-red-700">
					{describe(paint.error)}
				</p>
			)}
		</div>
	);
}
