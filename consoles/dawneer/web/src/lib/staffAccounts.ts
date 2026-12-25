import { ApiError, type InviteSteps, type StaffInvited } from "../api/client";

const STEP: Record<keyof InviteSteps, string> = {
  account: "계정",
  console_access: "더니어에 접속할 권한",
  roles: "고른 권한",
};

/** What an invitation left undone, or null when all is done. Who has no password yet needs the link too. */
export function undone({
  account,
  steps,
  invite_link,
}: Pick<StaffInvited, "account" | "steps" | "invite_link">): { title: string; rest: string } | null {
  const names = (how: "done" | "failed") =>
    (Object.keys(STEP) as (keyof InviteSteps)[]).filter((step) => steps[step] === how).map((step) => STEP[step]);
  const failed = names("failed");
  if (failed.length === 0)
    return account.state === "active" || invite_link
      ? null
      : { title: "초대 링크를 만들지 못했습니다", rest: "계정과 권한은 됐습니다. 다시 누르면 링크를 만듭니다." };
  const done = names("done");
  return {
    title: steps.account === "failed" ? "계정을 만들지 못했습니다" : `${failed.join("과 ")}을 주지 못했습니다`,
    rest: `${done.length > 0 ? `${done.join("과 ")}은 됐습니다. ` : ""}다시 누르면 안 된 것만 합니다.`,
  };
}

const REASON: Record<string, string> = {
  changed: "그 사이에 다른 관리자가 이 직원을 바꿨습니다. 창을 닫고 다시 확인하세요.",
  last_admin: "마지막 관리자입니다. 다른 관리자를 먼저 더하세요.",
  already_active: "이미 일하는 직원입니다. 창을 닫고 표에서 권한을 바꾸세요.",
  not_active: "지금 일하는 직원이 아닙니다. 창을 닫고 「다시 초대하기」를 쓰세요.",
};

export const LINK_FORBIDDEN =
  "데이터를 고치는 권한도 있는 직원입니다. 그 권한을 주고 뺄 수 있는 관리자만 이 직원의 링크를 만들 수 있습니다.";

/** Why an act on a staff account was refused. `unanswered` is what may have happened when the sign-in server did not answer. */
export function accountRefusal(
  error: Error,
  { unanswered = "잠시 뒤 다시 하세요.", forbidden = "관리자만 할 수 있습니다." } = {},
): string {
  if (!(error instanceof ApiError)) return "서버에 닿지 못했습니다. 잠시 뒤 다시 하세요.";
  if (error.status === 403) return forbidden;
  if (error.status === 404) return "없는 직원입니다.";
  if (error.status === 409) return REASON[error.reason ?? ""] ?? "그 사이에 바뀌었습니다. 창을 닫고 다시 확인하세요.";
  if (error.status === 400 || error.status === 422) return "적은 것이 맞지 않습니다. 고쳐서 다시 하세요.";
  return `로그인 서버가 답하지 않았습니다. ${unanswered}`;
}
