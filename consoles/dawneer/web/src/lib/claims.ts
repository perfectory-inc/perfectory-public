// Words for a claim to an office or a business, and for the places members hold in them.
import { formatBusinessNo } from "@perfectory/korean";

import {
	ApiError,
	type NewSuspension,
	type StaffClaim,
	type StaffClaimRow,
	type StaffMembership,
} from "../api/client";
import type { Tone } from "./documents";

type Choice = StaffClaim["refusal_choices"][number];
type Represents = StaffClaim["representatives"][number]["still_represents"];
type Kind = StaffClaimRow["kind"];

export const CLAIM_STATE: Record<StaffClaimRow["state"], [Tone, string]> = {
	waiting: ["warn", "직원 확인"],
	checking: ["idle", "저절로 확인 중"],
	joined: ["ok", "인증됨"],
	refused: ["bad", "거절됨"],
};

/** Why a claim waits for staff: a few words for the list, and what happened for the claim itself. */
export const WAITS_FOR: Record<
	NonNullable<StaffClaimRow["waits_for"]>,
	[label: string, why: string]
> = {
	other_representative: [
		"다른 대표가 있음",
		"이 회사에 이미 다른 대표가 있습니다. 앞 대표에 대한 국세청의 답을 보고 정하세요.",
	],
	co_representative: [
		"공동대표 확인",
		"국세청은 등록증의 다른 대표 이름으로 맞다고 했습니다. 인증을 낸 회원의 이름도 등록증의 대표자 칸에 있는지 보세요.",
	],
	delegated: [
		"대표를 대신하는 직원",
		"대표가 아닌 직원이 위임장과 대표의 인감증명서를 냈습니다. 이름과 도장이 서로 맞는지 보세요.",
	],
	address_unchecked: [
		"주소를 찾지 못함",
		"주소로 건물을 찾지 못했는데, 상호나 명부가 중개사무소일 수 있다고 합니다.",
	],
	named_in_building: [
		"같은 건물 중개사무소의 대표",
		"같은 건물에 있는 중개사무소의 명부 대표가 인증을 낸 회원과 이름이 같습니다.",
	],
	head_office: [
		"지점 번호로 들어옴",
		"지점의 번호로 이미 있는 회사에 들어오려 하는데, 국세청이 이 회원을 본점의 대표로 확인해 주지 않았습니다. 지점 책임자일 수 있으니 회사의 매물을 다뤄도 되는 사람인지 서류로 보세요.",
	],
	unconfirmed: [
		"등록증을 읽지 못함",
		"번호·개업일·대표자는 국세청이 맞다고 했지만, 나머지 칸은 등록증에서 읽지 못했습니다. 사진에서 그 칸들이 맞는지 보세요.",
	],
	tax_office_silent: [
		"국세청이 답하지 않음",
		"국세청이 하루 넘게 답하지 않았습니다. 계속 묻고 있어, 답이 먼저 오면 저절로 정해집니다. 등록증 사진으로 모든 칸을 확인할 수 있을 때만 인증하세요.",
	],
};

export const REFUSAL_LABEL: Record<Choice["reason"], string> = {
	certificate_unreadable: "등록증이 흐려 읽을 수 없음",
	another_certificate: "다른 사업자의 등록증임",
	power_of_attorney_wrong: "위임장이 맞지 않음",
	seal_certificate_wrong: "인감증명서가 맞지 않음",
	broker_office: "중개사무소임",
	values_differ: "국세청이나 명부의 값과 다름",
	representatives_not_shown: "등록증에 공동대표의 이름이 다 없음",
	not_representative: "명부의 대표가 아님",
	not_open: "휴업·업무정지·폐업",
	head_office_number: "본점 번호로 합쳐진 번호임",
	name_differs: "대표자 이름이 본인인증한 이름과 다름",
	in_other_kind: "다른 갈래의 소속이 있음",
	other_representative: "다른 대표가 맞음",
	suspected_fraud: "남의 이름이나 서류로 보임",
	withdrawn: "회원이 스스로 거둠",
	other: "그 밖",
};

/** What the member is told to do, by the next step the service answers them with. */
export const NEXT_STEP_LABEL: Record<Choice["next_step"], string> = {
	retake_certificate: "등록증을 다시 찍어 올려 달라고 합니다.",
	use_its_certificate: "이 사업자의 등록증을 올려 달라고 합니다.",
	replace_power_of_attorney: "위임장만 다시 올려 달라고 합니다.",
	replace_seal_certificate: "인감증명서만 다시 올려 달라고 합니다.",
	claim_brokerage: "중개사무소로 인증해 달라고 합니다.",
	check_values: "적은 값을 등록증과 맞춰 봐 달라고 합니다.",
	show_all_representatives:
		"대표 이름이 모두 나온 등록증을 올려 달라고 합니다.",
	ask_for_invite: "사무소의 대표에게 초대 링크를 받으라고 합니다.",
	wait_until_open: "영업을 다시 시작한 뒤에 인증해 달라고 합니다.",
	claim_head_office: "본점 사업자번호로 인증해 달라고 합니다.",
	verify_again: "이름을 맞춰 보고, 바꿨으면 본인인증을 다시 하라고 합니다.",
	leave_first: "지금 있는 소속에서 먼저 나가라고 합니다.",
	contact_us: "이유는 말하지 않고 고객센터로 문의해 달라고만 합니다.",
};

/** What the tax office said when it was asked whether an earlier representative still is one. */
export const REPRESENTS: Record<Represents, [Tone, string]> = {
	yes: ["ok", "여전히 대표"],
	no: ["bad", "대표가 아님"],
	not_at_head_office: ["warn", "지점에서만 대표"],
	no_answer: ["idle", "답 없음"],
	cannot_ask: ["idle", "물을 수 없음"],
};

export const END_REASON_LABEL = {
	not_on_certificate: "등록증에 앞 대표가 없음",
	confirmed: "앞 대표가 물러났다고 확인함",
	other: "그 밖",
} as const;
export type EndReason = keyof typeof END_REASON_LABEL;

/** How an approval may end the earlier representatives: there are none, the tax office denied every one, or staff must
 * say why (it did not answer, could not be asked, or says one still is). */
export function ending(
	representatives: Pick<
		StaffClaim["representatives"][number],
		"still_represents"
	>[],
): "none" | "denied" | "needs_reason" {
	if (representatives.length === 0) return "none";
	return representatives.every((one) => one.still_represents === "no")
		? "denied"
		: "needs_reason";
}

export const KIND_LABEL: Record<Kind, string> = {
	brokerage: "중개사무소",
	business: "사업자",
};

/** What the tax office last said of a workplace. */
export const WORKPLACE_STANDING: Record<
	StaffMembership["organization"]["workplaces"][number]["standing"],
	[Tone, string]
> = {
	open: ["ok", "영업 중"],
	paused: ["warn", "휴업"],
	closed: ["bad", "폐업"],
	merged: ["idle", "본점 번호로 합쳐짐"],
};

/** An organization's numbers: an office's one, or one of each workplace of a business. */
export function organizationNumbers({
	registration_number,
	workplaces,
}: Pick<
	StaffMembership["organization"],
	"registration_number" | "workplaces"
>): string {
	return (
		registration_number ??
		workplaces
			.map((one) => formatBusinessNo(one.registration_number))
			.join(", ")
	);
}

/** 123-45-67890; an office's number as the roster writes it. */
export function registrationNumber(kind: Kind, number: string): string {
	return kind === "business" ? formatBusinessNo(number) : number;
}

export const ROLE_LABEL: Record<StaffMembership["role"], string> = {
	representative: "대표",
	broker: "소속 공인중개사",
	assistant: "중개보조원",
};

export const VERIFIED_LABEL: Record<
	StaffMembership["verified_through"],
	string
> = {
	roster: "중개사 명부",
	nts: "국세청 확인",
	invite: "대표의 초대 코드",
	staff: "직원 확인",
	import: "옛 공짱에서 옮김",
};

export const ENDED_LABEL: Record<
	NonNullable<StaffMembership["ended_reason"]>,
	string
> = {
	removed: "대표나 직원이 내보냄",
	resigned: "스스로 나감",
	replaced: "새 대표가 확인돼 끝남",
	member_left: "회원이 탈퇴함",
	organization_closed: "폐업함",
};

/** Why a member is suspended. */
export const RULE_LABEL: Record<NewSuspension["rule"], string> = {
	false_listing: "허위·과장 매물, 남의 매물 복제",
	impersonation: "남의 이름을 쓰거나 인증을 속이려 함",
	scraping: "자동화된 수단으로 정보를 대량 수집",
	disruption: "서비스 운영 방해",
	personal_data: "다른 이용자의 개인정보 수집·공개",
	fraud: "사기로 의심되는 행동",
	abuse: "욕설이나 괴롭힘",
};

export const STANDING: Record<
	StaffMembership["organization"]["standing"],
	[Tone, string]
> = {
	open: ["ok", "영업 중"],
	paused: ["warn", "멈춤"],
	closed: ["bad", "폐업"],
};

/** A refusal of the member service's staff routes, `act` what the refused role may not do; its own words say which
 * claim or member it is about. */
export function staffRefusal(
	error: unknown,
	act = "회원과 인증을 볼",
): string {
	if (!(error instanceof ApiError))
		return error instanceof Error ? error.message : String(error);
	if (error.status === 403)
		return `${act} 권한이 없습니다. 관리자에게 권한을 받아 주세요.`;
	return error.message;
}
