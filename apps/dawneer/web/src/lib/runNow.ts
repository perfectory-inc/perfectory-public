// The rule a run-now reason meets. The platform checks the same and decides who may;
// this only spares a round trip.

import sido from "./sido-lanes.json";
import { noRight, refusal } from "./refusal";

/** How many runs one request of the lane starts: one a 시도 for the lanes that build each 시도 in a run of its own, else one. */
export function runsOf(laneId: string): number {
  return sido.lanes.includes(laneId) ? sido.runs : 1;
}

const MAX_REASON_CHARS = 300;

/** What is wrong with the reason, or undefined when it would be taken. */
export function runNowProblem(reason: string): string | undefined {
  if (!reason.trim()) return "왜 돌리는지 적어 주세요.";
  if ([...reason.trim()].length > MAX_REASON_CHARS) return `${MAX_REASON_CHARS}자까지 적을 수 있습니다. 줄여 주세요.`;
  return undefined;
}

/** What a refused or failed request means to staff. */
export const runNowRefusal = (error: Error): string =>
  refusal(error, {
    403: noRight("이 작업을 돌릴"),
    404: "없는 작업입니다. 화면을 새로 고쳐 주세요.",
    422: "받아들일 수 없는 이유입니다. 한 줄로 다시 적어 주세요.",
    "5xx": "적지 못했습니다. 아무것도 돌지 않습니다. 잠시 뒤 다시 하세요.",
  });
