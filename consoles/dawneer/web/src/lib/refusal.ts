import { PlatformError } from "@perfectory/platform";

/** A screen's own words for a refusal, by the API's code or by the status; `5xx` when nothing answered. */
export type Words = Record<string | number, string>;

/** What a call that did not go through means to staff: the screen's own words, the service's when it wrote them for
 * people, or what every screen says. */
export function refusal(error: Error, words: Words = {}): string {
  if (!(error instanceof PlatformError)) return "서버에 닿지 못했습니다. 잠시 뒤 다시 하세요.";
  if (error.status === 401) return "로그인이 끝났습니다. 다시 로그인하세요.";
  const said = words[error.code ?? ""] ?? words[error.status];
  if (said) return said;
  if (error.status >= 500) return words["5xx"] ?? "서버가 답하지 않았습니다. 잠시 뒤 다시 하세요.";
  if (error.status === 403) return "이 일을 할 권한이 없습니다. 관리자에게 권한을 받아 주세요.";
  const { detail, violations = [] } = (error.body ?? {}) as { detail?: string; violations?: { detail: string }[] };
  const told = [detail, ...violations.map((each) => each.detail)].filter(Boolean).join(" ");
  // Some services answer in English.
  return /[가-힣]/.test(told) ? told : "서버가 받아들이지 않았습니다. 화면을 새로 고친 뒤 다시 하세요.";
}

/** The words for a role that may not look, `act` as in "약관을 볼". */
export const noRight = (act: string): string => `${act} 권한이 없습니다. 관리자에게 권한을 받아 주세요.`;
