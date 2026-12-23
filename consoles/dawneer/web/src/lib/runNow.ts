// The rule a run-now reason meets. The platform checks the same and decides who may;
// this only spares a round trip.

import sido from "./sido-lanes.json";

/** How many runs one request of the lane starts: one a 시도 for the lanes cut into 시도, else one. */
export function runsOf(laneId: string): number {
  return sido.lanes.includes(laneId) ? sido.runs : 1;
}

export const MAX_REASON_CHARS = 300;

/** Why the reason would be refused, or null when it would be taken. */
export function runNowProblem(reason: string): string | null {
  if (!reason.trim()) return "이유를 적어 주세요.";
  if ([...reason].length > MAX_REASON_CHARS) return `이유는 ${MAX_REASON_CHARS}자까지입니다.`;
  if (/[\u0000-\u001f\u007f]/.test(reason)) return "이유는 한 줄로 적어 주세요.";
  return null;
}
