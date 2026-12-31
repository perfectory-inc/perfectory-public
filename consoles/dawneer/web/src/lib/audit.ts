// The audit chain screen's pure parts: the filters as a query, the words shown for
// the chain's own words, and what changed between before and after.

import type { AuditEvent } from "../api/client";
import { shortId } from "./documents";
import type { StaffNameOf } from "./staffNames";

/** What the screen filters by. `actor` is a staff account id, or `me` for the signed-in account. */
export interface AuditFilter {
  actor?: string | undefined;
  actorExternal?: string | undefined;
  objectType?: string | undefined;
  objectId?: string | undefined;
  source?: string | undefined;
  action?: string | undefined;
  result?: string | undefined;
  changeId?: string;
  /** `YYYY-MM-DD`, KST: from the start of that day. */
  from?: string | undefined;
  /** `YYYY-MM-DD`, KST: up to the end of that day. */
  to?: string | undefined;
}

/** A KST calendar day's start as an RFC 3339 instant. */
function kstDayStart(day: string, plusDays = 0): string | null {
  const match = day.match(/^(\d{4})-(\d{2})-(\d{2})$/);
  if (!match) return null;
  const utc = Date.UTC(Number(match[1]), Number(match[2]) - 1, Number(match[3]) + plusDays) - 9 * 3600 * 1000;
  return new Date(utc).toISOString();
}

/** The API query of a filter; empty fields are left out. */
export function auditQuery(filter: AuditFilter, extra: Record<string, string> = {}): URLSearchParams {
  const query = new URLSearchParams();
  const set = (name: string, value: string | undefined) => {
    const trimmed = value?.trim();
    if (trimmed) query.set(name, trimmed);
  };
  set("actor", filter.actor);
  set("actor_external", filter.actorExternal);
  set("object_type", filter.objectType);
  set("object_id", filter.objectId);
  set("source", filter.source);
  set("action", filter.action);
  set("result", filter.result);
  set("change_id", filter.changeId);
  set("from", filter.from ? (kstDayStart(filter.from) ?? undefined) : undefined);
  set("to", filter.to ? (kstDayStart(filter.to, 1) ?? undefined) : undefined);
  for (const [name, value] of Object.entries(extra)) query.set(name, value);
  return query;
}

/** The chain's sources, as the screen names them. */
export const SOURCE_LABELS: Record<string, string> = {
  dawneer: "더니어",
  audit: "감사 기록",
  aws: "AWS 설정",
  github: "코드 변경",
  merge_queue: "코드 합치기",
  deploy: "배포",
  host_command: "서버 명령",
  repo_settings: "코드 저장소 설정",
  identity: "로그인·권한",
  member: "회원",
  listing: "매물",
  erasure: "탈퇴 뒤 지우기",
  member_import: "옛 공짱 회원 옮기기",
  standing: "매일 하는 영업 확인",
};

export const RESULT_LABELS: Record<string, string> = {
  requested: "요청함",
  succeeded: "성공",
  failed: "실패",
  refused: "거절됨",
  expired: "기한 지남",
};

export const ACTOR_KIND_LABELS: Record<string, string> = {
  staff: "직원",
  service: "서비스",
  system: "시스템",
  unlinked: "모르는 계정",
};

export const ACTION_LABELS: Record<string, string> = {
  "operator_action.pause": "작업 멈춤",
  "operator_action.resume": "작업 다시 켬",
  "operator_action.run_now": "작업 바로 실행",
  "operator_action.stop": "실행 중인 작업 중단",
  "operator_action.set_window": "작업 시간 정함",
  "operator_action.clear_window": "작업 시간 풂",
  "operator_action.promote_edition": "새 판을 내보냄",
  "operator_action.approve_cutover": "새 판으로 바꾸기 승인",
  "operator_action.force_full": "처음부터 다시 만들기",
  "dawneer.staff_read": "열어 봄",
  "dawneer.staff_list": "목록 봄",
  "map_edit.upsert": "지도 고침",
  "map_edit.delete": "지도에서 지움",
  "audit.exported": "감사 기록 내려받음",
  "audit.import_gap": "가져온 기록에 빈 곳 있음",
  "github.pull_request_merged": "코드 변경 합침",
  "aws.change": "AWS 설정 바꿈",
  "staff.invite": "직원 초대",
  "staff.roles": "직원 권한 바꿈",
  "staff.name": "직원 이름 고침",
  "staff.password_link": "비밀번호 다시 정하는 링크 만듦",
  "staff.deactivate": "직원 내보냄",
  "staff.right_given": "전에 준 직원 권한",
  "staff.data_role_given": "데이터 권한 줌",
  "staff.subject_relinked": "로그인 번호 다시 이음",
  "staff.compared": "직원 권한과 기록을 견줌",
  "staff.baseline": "직원 권한을 처음 적음",
  "staff.settled": "끝나지 않은 권한 바꾸기를 확인함",
  "staff.gone": "로그인 서버에 없는 직원",
  "member.read": "내 정보 봄",
  "member.create": "가입",
  "member.consent": "약관 동의 바꿈",
  "customer.read": "동의한 손님 연락처를 받아 감",
  "staff.sign_in": "직원 로그인",
  "staff.sign_out": "직원 로그아웃",
  "staff.sign_out_idle": "쓰지 않아 로그아웃됨",
  "staff.read": "열어 봄",
  "staff.list": "목록 봄",
  "staff.saw_many": "한 직원이 많은 회원의 정보를 봄",
  "staff.member_read": "회원 정보 봄",
  "staff.business_requests_read": "사업자 인증 목록 봄",
  "member.withdraw": "탈퇴",
  "member.rejoin": "다시 가입",
  "brokerage.claim": "사무소 인증 냄",
  "brokerage.claim_refused": "사무소 인증 거절됨",
  "brokerage.request": "사무소 확인 요청",
  "brokerage.requests_read": "사무소 확인 요청 목록 봄",
  "brokerage.approve": "사무소 인증함",
  "brokerage.refuse": "사무소 인증 거절",
  "brokerage.join": "사무소에 들어감",
  "brokerage.invite_made": "사무소 초대 만듦",
  "brokerage.members_read": "사무소 사람 목록 봄",
  "brokerage.role_set": "사무소 역할 바꿈",
  "brokerage.remove": "사무소에서 뺌",
  "terms.draft": "약관 초안 씀",
  "terms.revise": "약관 초안 고침",
  "terms.approve": "약관 승인",
  "terms.withdraw": "약관 초안 철회함",
  "member.link": "로그인 방법 이음",
  "member.verify": "본인 확인",
  "member.sign_in_set": "로그인 이메일·비밀번호 정함",
  "member.staff_suspend": "회원 정지",
  "member.staff_restore": "회원 정지 풂",
  "claim.made": "인증 냄",
  "claim.refused": "인증 거절됨",
  "claim.decided": "인증 결정",
  "claim.asked_again": "국세청에 다시 물음",
  "membership.join": "소속에 들어감",
  "membership.role_set": "소속 역할 바꿈",
  "membership.end": "소속 끝남",
  "membership.listed": "소속 사람이 중개사 명부에 오름",
  "organization.invite_made": "초대 만듦",
  "organization.members_read": "소속 사람 목록 봄",
  "document.upload": "서류 올림",
  "staff.deal_request_read": "의뢰 열어 봄",
  "staff.deal_contact": "의뢰한 회원의 연락처 봄",
  "staff.deal_requests_release": "맡은 의뢰 돌려놓음",
  "staff.seller_contact": "매도자의 연락처 봄",
  "staff.seller_contact_refused": "하루 한도를 넘어 매도자의 연락처를 못 봄",
  "staff.conversation_list": "대화 목록 봄",
  "staff.conversation_read": "대화의 글 봄",
  "staff.conversation_report_read": "신고된 글 봄",
  "staff.conversation_report_decide": "대화 신고 결정",
  "staff.claim_view": "인증 열어 봄",
  "staff.member_lookup": "회원 찾음",
  "staff.documents_read": "서류 목록 봄",
  "staff.document_view": "서류 열어 봄",
  "staff.document_read_again": "서류 다시 읽힘",
  "staff.document_mask": "서류의 번호 가림",
  "inquiry.list": "문의 목록 봄",
  "inquiry.read": "문의 열어 봄",
  "inquiry.done": "문의 끝냄 표시",
  "listing.create": "매물 만듦",
  "listing.edit": "매물 고침",
  "listing.submit": "매물 검토 맡김",
  "listing.publish": "매물 공개",
  "listing.reject": "매물 돌려보냄",
  "listing.approve": "매물 검토 통과",
  "listing.withdraw": "매물 검토 맡긴 것 되돌림",
  "listing.discard": "매물 고치던 것 버림",
  "listing.close": "매물 내림",
  "listing.take_down": "신고로 매물 내림",
  "listing.restore": "내린 매물 되돌림",
  "listing.restore_draft": "매물 고치던 것 되살림",
  "listing.staff_read": "매물 쪽을 열어 봄",
  "listing.staff_list": "매물 쪽 목록 봄",
  "listing.review_read": "검토할 매물 봄",
  "listing.wind_up": "영업이 끝나 매물 내림",
  "listing.place": "매물 자리 찾음",
  "listing_report.file": "매물 신고",
  "listing_report.decide": "신고 결정",
  "listing_report.undo": "신고 결정 거둠",
  "listing_report.review_read": "신고 봄",
  "member.leave": "탈퇴한 회원의 매물 감춤",
  "member.return": "돌아온 회원의 매물 되살림",
  "member.erase": "회원 정보 지움",
  "listing.erase": "매물 지움",
  "listing.hand_over": "매물 넘김",
  "listing.entrust": "중개 계약 적고 매물 맡음",
  "listing.release": "맡은 매물 돌려줌",
  "listing.co_broker": "공동중개 동의 바꿈",
  "listing.still_offered": "아직 내놓고 있다고 답함",
  "member.import": "옛 회원 옮김",
  "deploy.succeeded": "배포함",
  "deploy.failed": "배포 실패",
  "deploy.refused": "배포 거절됨",
  "host_command.cutover": "새 판으로 바꿈",
  "host_command.bake": "지도 만듦",
  "host_command.equality": "앞뒤 자료가 같은지 견줌",
  "host_command.latency": "응답 시간 잼",
  "host_command.publish": "자료 내보냄",
  "host_command.monitor_sample": "상태 살핌",
  "host_command.rollback_rehearsal": "되돌리기 연습",
  "host_command.gold_rebuild": "서비스 자료 다시 만듦",
  "host_command.kind_sizes": "자료 크기 잼",
  "host_command.rebuild": "다시 만듦",
  "host_command.rehearse": "미리 해 봄",
  "host_command.build": "만듦",
  "host_command.run": "실행함",
  "host_command.migrate_versions": "자료의 판 옮김",
  "host_command.other": "그 밖의 명령",
};

const OBJECT_LABELS: Record<string, string> = {
  audit: "감사 기록",
  audit_source: "가져오는 기록",
  aws_resource: "AWS 자원",
  claim: "사업자 인증",
  commit: "배포한 코드",
  conversation: "대화",
  document: "서류",
  draft: "약관 초안",
  gold_unit: "내보내는 자료",
  inquiry: "문의",
  job: "작업",
  lane: "작업",
  listing: "매물",
  listing_report: "신고",
  map_feature: "지도의 도형",
  member: "회원",
  organization: "회사나 사무소",
  pull_request: "코드 변경",
  release: "배포",
  report: "신고",
  request: "의뢰",
  route: "주소",
  silver_lane: "작업",
  staff: "직원",
  staff_data_role: "직원",
  staff_subject: "직원",
  user: "직원",
};

/** The member service names every object `member`; the action says what its id is. */
const MEMBER_OBJECT_LABELS: [RegExp, string][] = [
  [/^terms\./, "약관 초안"],
  [/^organization\./, "회사나 사무소"],
  [/^customer\./, "받는 회사"],
  [/^inquiry\./, "문의"],
  [/^staff\.sign_/, "직원"],
  [/^staff\.(deal|seller)_/, "의뢰"],
  [/^staff\.conversation_report_/, "대화 신고"],
  [/^staff\.conversation_/, "대화"],
];

/** Where a look had no one object, what the writers put in place of its id. */
const NO_ONE_OBJECT: Record<string, string> = {
  conversations: "대화 여러 건",
  documents: "서류 여러 건",
  inquiries: "문의 여러 건",
  phone: "전화번호로 찾은 회원",
  review: "여러 건",
};

const APPLIED_VIA_LABELS: Record<string, string> = {
  pull_request: "코드 변경",
  approval: "승인",
  host_command: "서버 명령",
  deploy: "배포",
  api: "화면이나 서비스",
};

/** How far an importer has read its source, and whether staff must look: `cursor_states` of the contract. */
export const IMPORT_STATE: Record<string, ["green" | "yellow" | "red", string]> = {
  running: ["green", "이어지고 있음"],
  waiting_for_credential: ["yellow", "열쇠가 없어 멈춤"],
  gap: ["red", "빈 곳이 있음"],
};

const named = (labels: Record<string, string>, code: string) => labels[code] ?? code;

export const actionText = (action: string) => named(ACTION_LABELS, action);
export const sourceText = (source: string) => named(SOURCE_LABELS, source);
export const resultText = (result: string) => named(RESULT_LABELS, result);

/** What was changed: its kind, and its id short enough for a row. */
export function objectText(type: string, id: string, action = ""): string {
  const none = NO_ONE_OBJECT[id];
  const kind = (type === "member" && MEMBER_OBJECT_LABELS.find(([of]) => of.test(action))?.[1]) || named(OBJECT_LABELS, type);
  if (none) return type === "member" ? none : `${kind} ${none}`;
  return `${kind} ${isUuid(id) ? shortId(id) : id}`;
}

export const appliedViaText = (kind: string, ref: string | null | undefined) =>
  [named(APPLIED_VIA_LABELS, kind), ref].filter(Boolean).join(" ");

const isUuid = (id: string) => /^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/.test(id);

type Actor = Pick<AuditEvent, "actor_kind" | "actor_staff_id" | "actor_subject" | "actor_external">;

/** The staff member who acted: the number they sign in as, or the account an event of before names alone. */
export function staffOf(event: Actor): string | null {
  // The member service wrote `staff:<number>` before.
  const [, number] = /^staff:(.+)$/.exec(event.actor_subject ?? "") ?? [];
  if (number) return number;
  return event.actor_kind === "staff" ? (event.actor_subject ?? event.actor_staff_id ?? null) : null;
}

/** Who acted: a staff member by their name, a member by their short id, else the source's own id. */
export function actorText(event: Actor, staffName: StaffNameOf): string {
  const staff = staffOf(event);
  if (staff) return staffName(staff);
  const [, member] = /^member:(.+)$/.exec(event.actor_subject ?? "") ?? [];
  if (member) return `회원 ${shortId(member)}`;
  // A system's external name is its own process, which says nothing to staff.
  if (event.actor_external && event.actor_kind !== "system") return event.actor_external;
  return named(ACTOR_KIND_LABELS, event.actor_kind);
}

/** One key that differs between before and after. */
export interface ChangedKey {
  key: string;
  before: string | null;
  after: string | null;
}

function shown(value: unknown): string | null {
  if (value === undefined || value === null) return null;
  return typeof value === "string" ? value : JSON.stringify(value);
}

/** Every key whose value differs between `before` and `after`, in key order. */
export function changedKeys(
  before: Record<string, unknown> | null | undefined,
  after: Record<string, unknown> | null | undefined,
): ChangedKey[] {
  const keys = new Set([...Object.keys(before ?? {}), ...Object.keys(after ?? {})]);
  return [...keys]
    .sort()
    .map((key) => ({ key, before: shown(before?.[key]), after: shown(after?.[key]) }))
    .filter((change) => change.before !== change.after);
}

/** Where an applied-via reference opens, when the screen can link it. */
export function appliedViaHref(kind: string | null | undefined, ref: string | null | undefined): string | null {
  if (!kind || !ref) return null;
  if (kind === "pull_request" && /^\d+$/.test(ref)) {
    return `https://github.com/perfectory-inc/perfectory-public/pull/${ref}`;
  }
  if (kind === "deploy" && /^[0-9a-f]{7,40}$/.test(ref)) {
    return `https://github.com/perfectory-inc/perfectory-public/commit/${ref}`;
  }
  return null;
}
