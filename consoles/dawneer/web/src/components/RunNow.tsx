// Run one AWS lane once now. The platform records the request
// with the signed-in staff member and a reason; the AWS Dagster starts it within ten minutes. Only
// staff it lets operate lanes may, and it answers 403 to anyone else.
import { useMutation } from "@tanstack/react-query";
import { useState } from "react";

import { ApiError, type DawneerClient, type RunNowRecorded } from "../api/client";
import { runNowProblem, runsOf } from "../lib/runNow";

export function runNowMessage(error: unknown): string {
  if (error instanceof ApiError) {
    if (error.status === 403) return "이 레인을 돌릴 권한이 없습니다.";
    if (error.status === 503) return `지금은 기록하지 못했습니다. 잠시 뒤 다시 해 주세요: ${error.message}`;
    return error.message;
  }
  return error instanceof Error ? error.message : String(error);
}

export function recordedMessage(recorded: RunNowRecorded): string {
  return `지금 한 번 돌리기 기록됨 (${recorded.id.slice(0, 8)}) · ${new Date(recorded.expires_at).toLocaleTimeString("ko-KR")}까지 시작`;
}

export function RunNow({ client, laneId }: { client: DawneerClient; laneId: string }) {
  const [reason, setReason] = useState("");
  const [notice, setNotice] = useState<string | null>(null);
  const problem = runNowProblem(reason);
  const runs = runsOf(laneId);
  const send = useMutation({
    mutationFn: () => {
      if (problem) throw new Error(problem);
      return client.runLaneNow(laneId, { reason });
    },
    onSuccess: (recorded) => {
      setNotice(recordedMessage(recorded));
      setReason("");
    },
    onError: (error) => setNotice(runNowMessage(error)),
  });
  return (
    <form
      className="flex min-w-56 flex-col gap-1 text-xs"
      onSubmit={(event) => {
        event.preventDefault();
        send.mutate();
      }}
    >
      <span className="text-slate-500">
        {runs > 1
          ? `시도마다 따로 돌아, 한 번 누르면 실행 ${runs}개가 10분 안에 줄을 서고 하나씩 돕니다.`
          : "한 번 누르면 실행 1개가 10분 안에 시작합니다."}{" "}
        누를 때마다 새로 돌고 그만큼 돈이 듭니다. 지금 도는 중인지는 Dagster 화면에서 먼저 봐 주세요.
      </span>
      <input
        aria-label={`${laneId} 이유`}
        className="rounded border border-slate-300 px-1 py-0.5"
        placeholder="이유 (기록에 남습니다)"
        value={reason}
        onChange={(event) => setReason(event.target.value)}
      />
      <button
        type="submit"
        disabled={send.isPending || problem !== null}
        className="rounded bg-slate-900 px-2 py-1 text-white disabled:opacity-40"
      >
        {runs > 1 ? `지금 돌리기 (실행 ${runs}개)` : "지금 한 번 돌리기"}
      </button>
      {notice ? (
        <span role="status" className="text-slate-700">
          {notice}
        </span>
      ) : null}
    </form>
  );
}
