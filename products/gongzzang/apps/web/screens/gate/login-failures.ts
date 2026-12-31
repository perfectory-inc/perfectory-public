/** 로그인을 끝내지 못한 이유(`/login?error=`). `wrong` 은 비밀번호 칸 밑에서 말해요. */
export const LOGIN_FAILURES = [
  "wrong",
  "locked",
  "resting",
  "resting_today",
  "gone",
  "refused",
  "not_open",
  "idp",
  "unavailable",
  "internal",
] as const;
export type LoginFailure = (typeof LOGIN_FAILURES)[number];
