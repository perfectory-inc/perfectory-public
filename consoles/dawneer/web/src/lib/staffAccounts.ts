import { ApiError, type InviteSteps } from "../api/client";

const STEP: Record<keyof InviteSteps, string> = {
  account: "계정",
  console_access: "더니어에 접속할 권한",
  roles: "고른 권한",
};

/** What an invitation left undone, or null when every step is done. */
export function undone(steps: InviteSteps): { title: string; rest: string } | null {
  const names = (how: "done" | "failed") =>
    (Object.keys(STEP) as (keyof InviteSteps)[]).filter((step) => steps[step] === how).map((step) => STEP[step]);
  const failed = names("failed");
  if (failed.length === 0) return null;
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

/** Why an act on a staff account was refused. `unanswered` is what may have happened when the sign-in server did not answer. */
export function accountRefusal(error: Error, unanswered = "잠시 뒤 다시 하세요."): string {
  if (!(error instanceof ApiError)) return "서버에 닿지 못했습니다. 잠시 뒤 다시 하세요.";
  if (error.status === 403) return "관리자만 할 수 있습니다.";
  if (error.status === 404) return "없는 직원입니다.";
  if (error.status === 409) return REASON[error.reason ?? ""] ?? "그 사이에 바뀌었습니다. 창을 닫고 다시 확인하세요.";
  if (error.status === 400 || error.status === 422) return "이름이나 이메일이 맞지 않습니다. 고쳐서 다시 하세요.";
  return `로그인 서버가 답하지 않았습니다. ${unanswered}`;
}
