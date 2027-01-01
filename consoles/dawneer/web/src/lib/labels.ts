// Korean words for the steward API's codes. The codes are the contract; these are only how the
// screen says them.
import { formatDay, formatNumber, formatPnu } from "@perfectory/korean";

import type {
  LineageDecisionOutcome,
  LineageReasonCode,
  LineageReviewItem,
  LineageReviewKind,
  LineageReviewStatus,
} from "@perfectory/platform/lineage-review";
import { noRight, refusal } from "./refusal";

export const STATUS_LABEL: Record<LineageReviewStatus, string> = {
  needs_review: "소유 불일치",
  pending: "짝 없음",
  sample: "표본 검사",
  steward: "사람 확인",
  split: "여러 곳으로 나뉨",
  awaiting_data: "자료를 기다림",
};

export const KIND_LABEL: Record<LineageReviewKind, string> = {
  parcel: "필지 계보",
  legal_dong: "법정동 짝",
  place_reference: "자리를 못 찾은 자료",
};

// The resolver's `pnu_unresolved_reason` codes; an unknown code reads as itself.
const PLACE_REFERENCE_REASON_LABEL: Record<string, string> = {
  jibun_masked: "지번이 가려져서 옴",
  no_address: "주소 없음",
  no_jibun: "지번 없음",
  no_source_code: "자료에 지역 코드 없음",
  parcel_absent: "지적도에 없는 필지",
  unknown: "모름",
  road_ambiguous: "도로명 주소가 여러 필지",
  road_not_found: "도로명 주소 못 찾음",
};

export function placeReferenceReasonLabel(reason: string): string {
  return PLACE_REFERENCE_REASON_LABEL[reason] ?? reason;
}

// The Silver tables whose rows a resolver places on a parcel.
export const PLACE_SOURCE_LABEL: Record<string, string> = {
  "silver.airport": "공항",
  "silver.commercial_district": "상가",
  "silver.court_auction_item": "법원경매 물건",
  "silver.court_auction_sale_result": "법원경매 매각 결과",
  "silver.elevator_installation": "승강기",
  "silver.employment_insurance_workplace": "고용·산재보험 사업장",
  "silver.knowledge_industry_center": "지식산업센터",
  "silver.onbid_real_estate_item": "공매 물건",
  "silver.port": "항만",
  "silver.railway_station": "철도역",
  "silver.real_transaction": "실거래가",
  "silver.registered_factory": "등록 공장",
  "silver.school_location": "초·중·고등학교",
  "silver.standard_land_price": "표준지 공시지가",
  "silver.subway_station": "지하철역",
  "silver.university": "대학교",
};

export function placeSourceLabel(source: string): string {
  return PLACE_SOURCE_LABEL[source] ?? source;
}

/** A 법정동 decision is a pair, so its outcomes read differently. */
export const LEGAL_DONG_OUTCOME_LABEL: Record<LineageDecisionOutcome, string> = {
  link: "짝으로 정하기",
  not_a_link: "후보 중 짝 없음",
  unsure: "모르겠음",
  escalate: "조정자에게 넘김",
};

// The pairing run's codes (`legal_dong_code_change_pairs.review_handoff`).
const LEGAL_DONG_RULE_LABEL: Record<string, string> = {
  ambiguous_name_match: "이름이 맞는 새 코드가 여럿입니다",
  no_candidate: "이름이 맞는 새 코드가 없습니다",
};

const LEVEL_LABEL: Record<string, string> = {
  sido: "시도",
  sigungu: "시군구",
  eupmyeondong: "읍면동",
  ri: "리",
};

const OFFICIAL_HISTORY_LABEL: Record<string, string> = {
  read: "보았지만 정해지지 않음",
  not_collected: "아직 받지 못함",
};

export function legalDongRuleLabel(rule: string): string {
  return LEGAL_DONG_RULE_LABEL[rule] ?? rule;
}

export function levelLabel(level: string): string {
  return LEVEL_LABEL[level] ?? level;
}

export function officialHistoryLabel(status: string): string {
  return OFFICIAL_HISTORY_LABEL[status] ?? status;
}

/** What the pairing run saw when it compared the old code's lots with each new code's, in words. */
export function lotsSeen(seen: string): string {
  const best = seen.match(/^best (\d+) share ([\d.]+)( \(tied\))?/);
  if (best) return `지번의 ${Math.round(Number(best[2]) * 100)}%가 ${best[1]}에 있습니다.${best[3] ? " 같은 만큼인 코드가 더 있습니다." : ""}`;
  if (seen.startsWith("no 지번")) return "같은 지번이 있는 새 코드가 없습니다.";
  if (seen.startsWith("no parcels before")) return "옛 코드에 필지가 없었습니다.";
  return "아직 견주지 못했습니다.";
}

/** The evidence a 법정동 code waits for, in words. */
export function waitsFor(missing: string): string {
  const partial = missing.match(/^official partial: (\d+) of (\d+)/);
  return partial
    ? `공식 기록이 필지 ${formatNumber(Number(partial[2]))}개 가운데 ${formatNumber(Number(partial[1]))}개의 새 번호만 말합니다. 나머지를 기다립니다.`
    : "바뀌기 전과 뒤의 지적도, 또는 필지 번호 변동 공식 기록";
}

export const OUTCOME_LABEL: Record<LineageDecisionOutcome, string> = {
  link: "같은 땅",
  not_a_link: "원래 번호 없음",
  unsure: "모르겠음",
  escalate: "조정자에게 넘김",
};

export const REASON_LABEL: Record<LineageReasonCode, string> = {
  building_register: "건축물대장",
  ownership_record: "소유 기록",
  site_survey: "현장 확인",
  official_document: "공문서",
  cadastral_map: "지적도",
  other: "기타",
};

// The lineage contract's relations (`silver.parcel_lineage`).
const RELATION_LABEL: Record<string, string> = {
  code_change: "행정구역 코드 바뀜",
  jurisdiction_transfer: "관할 바뀜",
  registration_conversion: "등록전환",
  jibun_change: "지번 바뀜",
  parcel_number_change: "필지 번호 바뀜",
  merge: "합병",
  split: "분할",
  resurvey: "지적재조사",
  other: "기타",
};

export function relationLabel(relation: string): string {
  return RELATION_LABEL[relation] ?? relation;
}

// The methods that link two parcels (`parcel-lineage.contract.json`), and those of older rows.
const EVIDENCE_LABEL: Record<string, string> = {
  code_change_official: "행정구역 변경 공식 기록",
  code_change_by_lots: "새 동이 옛 동의 지번을 그대로 가짐",
  registration_conversion: "등록전환 기록",
  jibun_change: "지번 변경 기록",
  parcel_number_change: "필지 번호 변동 기록",
  same_lot_paired_dong: "짝지은 동의 같은 지번",
  boundary_overlap: "땅 경계가 겹침",
};

export function evidenceLabel(kind: string): string {
  return EVIDENCE_LABEL[kind] ?? kind;
}

const GRADE_LABEL: Record<string, string> = {
  official: "공식",
  inferred: "추정",
  code_derived: "코드로 맞춤",
  evidence_strong: "강한 근거",
  evidence_weak: "약한 근거",
  needs_review: "검토 필요",
  pending: "보류",
};

export function gradeLabel(grade: string): string {
  return GRADE_LABEL[grade] ?? grade;
}

/** A code-table day, `YYYYMMDD`, in words; empty when the table has none. */
export function codeTableDay(day: string): string {
  return /^\d{8}$/.test(day) ? formatDay(`${day.slice(0, 4)}-${day.slice(4, 6)}-${day.slice(6)}`) : day;
}

/** A review item's subject or candidate code as staff read it: a PNU split, a 법정동 code as is. */
export function formatCode(kind: LineageReviewKind, code: string): string {
  if (kind === "place_reference") {
    // `<source table>|<reason>|<법정동 code or ->`, as the queue writes it.
    const [source = "", reason = "", dong = "-"] = code.split("|");
    return [placeSourceLabel(source), placeReferenceReasonLabel(reason), ...(dong === "-" ? [] : [dong])].join(" · ");
  }
  return kind === "parcel" ? formatPnu(code) : code;
}

/** The name of the place an item is about: `dong`, the run's own, for a 법정동 pair, today's name of the region for a parcel. */
export function subjectName(
  item: Pick<LineageReviewItem, "kind" | "subject_code">,
  dong: string | null | undefined,
  nameOf: (code: string) => string | undefined,
): string | null | undefined {
  return item.kind === "parcel" ? nameOf(item.subject_code) : dong;
}

/** What a refused look at the review means to staff. */
export const lineageUnread = (error: Error): string => refusal(error, { 403: noRight("필지 계보를 볼"), 404: "없는 항목입니다." });

/** What a refused or failed act of the review means to staff. */
export const lineageRefusal = (error: Error): string =>
  refusal(error, {
    403: "이 일을 할 권한이 없습니다. 내가 한 결정은 내가 승인할 수 없습니다.",
    404: "없는 항목입니다.",
    409: "적지 않았습니다. 그 사이에 근거가 바뀌었거나, 다른 직원이 맡았거나, 그 옛 번호가 다른 필지의 번호로 정해졌습니다.",
    422: "받아들일 수 없는 결정입니다.",
    "5xx": "처리하지 못했습니다. 잠시 뒤 다시 하세요.",
  });
