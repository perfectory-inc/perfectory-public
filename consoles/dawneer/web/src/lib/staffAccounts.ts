import type { InviteStaffResponse, InviteSteps } from "@perfectory/platform/staff-accounts";
import { refusal } from "./refusal";

const STEP: Record<keyof InviteSteps, string> = {
  account: "계정",
  console_access: "더니어 접속",
  roles: "권한",
};

/** Each part of an invitation and whether it is done, or null when all are. Who has no password yet needs the link too. */
export function undone({
  account,
  steps,
  invite_link,
}: Pick<InviteStaffResponse, "account" | "steps" | "invite_link">): [part: string, done: boolean][] | null {
  const parts = (Object.keys(STEP) as (keyof InviteSteps)[]).map((step): [string, boolean] => [STEP[step], steps[step] === "done"]);
  if (parts.some(([, done]) => !done)) return parts;
  return account.state === "active" || invite_link ? null : [...parts, ["초대 링크", false]];
}

const REASON: Record<string, string> = {
  changed: "그 사이에 다른 관리자가 이 직원을 바꿨습니다. 창을 닫고 다시 확인하세요.",
  last_admin: "마지막 관리자입니다. 다른 관리자를 먼저 더하세요.",
  already_active: "이미 일하는 직원입니다. 창을 닫고 표에서 권한을 바꾸세요.",
  not_active: "지금 일하는 직원이 아닙니다. 창을 닫고 「다시 초대하기」를 쓰세요.",
};

/** Why an act on a staff account was refused. `unanswered` is what may have happened when the sign-in server did not answer. */
export const accountRefusal = (
  error: Error,
  { unanswered = "잠시 뒤 다시 하세요." } = {},
): string =>
  refusal(error, {
    ...REASON,
    400: "적은 것이 맞지 않습니다. 고쳐서 다시 하세요.",
    403: "관리자만 할 수 있습니다.",
    404: "없는 직원입니다.",
    409: "그 사이에 바뀌었습니다. 창을 닫고 다시 확인하세요.",
    422: "적은 것이 맞지 않습니다. 고쳐서 다시 하세요.",
    "5xx": `로그인 서버가 답하지 않았습니다. ${unanswered}`,
  });

/** The staff service takes a reason of one line; staff may write it on several. */
export const oneLined = <Change extends { reason: string }>(change: Change): Change => ({
  ...change,
  reason: change.reason.trim().replace(/\s+/g, " "),
});
