// Words for the 서류 screens: a member's uploaded document, what was read from it and what it was compared with.
import { ApiError, type FieldRead, type StaffDocumentRow } from "../api/client";
import type { Tone } from "./operations";

type Compared = FieldRead["compared"][number];

export const KIND_LABEL: Record<StaffDocumentRow["kind"], string> = {
	business_certificate: "사업자등록증",
	title_deed: "등기부",
	power_of_attorney: "위임장",
	seal_certificate: "인감증명서",
	other: "옛 공짱 서류",
};

export const STATE: Record<StaffDocumentRow["state"], [Tone, string]> = {
	waiting: ["idle", "기다림"],
	reading: ["idle", "읽는 중"],
	read: ["ok", "읽음"],
	partly_read: ["warn", "일부 못 읽음"],
	failed: ["bad", "읽지 못함"],
};

export const REASON_LABEL: Record<
	NonNullable<StaffDocumentRow["reason"]>,
	string
> = {
	not_opened: "파일이 열리지 않음",
	no_text: "글자가 없음",
	refused: "읽는 기계가 받지 않음",
	no_answer: "한 시간 동안 답이 없음",
};

export const MASKING_WAIT_LABEL: Record<
	NonNullable<StaffDocumentRow["masking_waits_for"]>,
	string
> = {
	unread: "기계가 읽지 못함",
	still_shown: "가린 뒤에도 번호가 읽힘",
	unsure: "번호를 못 찾았거나 개인·법인 구분이 안 됨",
};

export const FIELD_LABEL: Record<FieldRead["field"], string> = {
	registration_number: "등록번호",
	trade_name: "상호",
	representative: "대표자",
	opened_on: "개업일",
	address: "소재지",
	sector: "업태",
	item: "종목",
	corporate_registration_number: "법인등록번호",
	owner: "소유자",
	principal: "맡긴 사람",
	agent: "맡은 사람",
	written_on: "쓴 날",
	name: "이름",
	issued_on: "발급일",
	resident_number_front: "주민등록번호 앞자리",
};

export const WITH_LABEL: Record<Compared["with"], string> = {
	claim: "신청한 사업자(국세청 확인)",
	listing_place: "매물의 장소",
	lister: "올린 회원의 실명",
	representative: "대표 이름(국세청 확인)",
	principal: "위임장에서 맡긴 사람",
	issued_within: "발급한 지 3개월 안",
};

export const WHY_LABEL: Record<NonNullable<Compared["why"]>, string> = {
	being_placed: "주소로 장소를 찾는 중",
	not_placed: "주소로 장소를 찾지 못함",
	listing_not_placed: "매물의 장소가 아직 없음",
	not_verified: "본인인증이 없음",
	not_confirmed: "국세청 확인이 없음",
	no_power_of_attorney: "위임장이 없음",
};

/** A comparison's pill. How old a paper is has no "same". */
export function resultPill(compared: Compared): [Tone, string] {
	const within = compared.with === "issued_within";
	if (compared.result === "same") return ["ok", within ? "맞음" : "같음"];
	if (compared.result === "different") return ["bad", within ? "지남" : "다름"];
	return ["idle", "알 수 없음"];
}

/** Why a document is not wholly read; the names of the fields, never what was read. */
export function whyUnread(
	row: Pick<StaffDocumentRow, "reason" | "unread_fields">,
): string {
	if (row.reason) return REASON_LABEL[row.reason];
	if (row.unread_fields.length === 0) return "";
	return `못 읽은 칸: ${row.unread_fields.map((field) => FIELD_LABEL[field]).join(", ")}`;
}

export const time = (iso: string) => new Date(iso).toLocaleString("ko-KR");

/** An id short enough for a table; the two ends tell ids made in the same minute apart. */
export const shortId = (id: string) => `${id.slice(0, 4)}…${id.slice(-4)}`;

const FILTERS = [
	"show",
	"kind",
	"state",
	"claim_id",
	"listing_id",
	"from",
	"to",
	"page_token",
] as const;
export type DocumentFilter = {
	[name in (typeof FILTERS)[number]]?: string | undefined;
};

/** The list's filter in its address (`#/documents?…`), so a link opens it and the browser's 뒤로 returns to it. */
export function documentFilter(query: string): DocumentFilter {
	const params = new URLSearchParams(query);
	return Object.fromEntries(
		FILTERS.flatMap((name) => {
			const value = params.get(name);
			return value ? [[name, value]] : [];
		}),
	);
}

/** The filter as a query, without the parts that are empty. */
export function documentQuery(filter: DocumentFilter): string {
	const params = new URLSearchParams();
	for (const name of FILTERS) {
		const value = filter[name];
		if (value) params.set(name, value);
	}
	return params.toString();
}

export function documentRefusal(error: unknown): string {
	if (!(error instanceof ApiError))
		return error instanceof Error ? error.message : String(error);
	if (error.status === 403)
		return "서류를 볼 역할(BrokerVerifier)이 없습니다.";
	if (error.status === 404) return "없는 서류이거나 지웠습니다.";
	// The service says who holds the document, or that today's readings are used up.
	if (error.status === 409 || error.status === 429) return error.message;
	return `서류를 열지 못했습니다(${error.status}): ${error.message}`;
}
