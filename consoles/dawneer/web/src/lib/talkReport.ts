// What the 대화 신고 screens say about a message a member reported.
import type { ChatBubble } from "@perfectory/ui";

import {
  ApiError,
  type ConversationMessage,
  type ConversationReportCase,
  type ConversationReportReason,
  type ConversationReportVerdict,
} from "../api/client";
import { authorText, saidAt } from "./talk";

/** Why a member reported a message. */
export const REPORT_REASON: Record<ConversationReportReason, string> = {
  fraud: "사기 의심",
  abuse: "욕설",
  advertising: "광고",
  personal_data: "다른 사람의 개인정보",
  other: "다른 문제",
};

export const VERDICT: Record<ConversationReportVerdict, string> = { acted: "조치함", no_problem: "문제 없음" };

/** Who wrote a message, seen from the member who reported: `mine` is their side's, `by_me` their own. */
function writerText({ mine, by_me, author }: ConversationMessage): string {
  const side = by_me ? "신고한 회원" : mine ? "신고한 회원 쪽" : "상대";
  return author ? `${side} · ${authorText(author)}` : side;
}

/** The reported message with those around it. `photo` is where a picture of it is. */
export function reportedBubbles(
  { report, messages }: ConversationReportCase,
  photo: (id: string, size: "small" | "large") => string,
): ChatBubble[] {
  const at = saidAt();
  return messages.map((message) => {
    const { number, text, mine, sent_at, unsent, photos } = message;
    return {
      id: String(number),
      text,
      mine,
      ...at(sent_at),
      by: [number === report.number && "신고된 글", writerText(message), unsent && "쓴 사람이 지움"].filter(Boolean).join(" · "),
      photos: photos.map(({ photo_id, width, height }) => ({
        id: photo_id,
        src: photo(photo_id, "small"),
        large: photo(photo_id, "large"),
        width,
        height,
      })),
    };
  });
}

/** The reported message in a line, or why it cannot be shown. */
export function reportedText({ report, messages }: ConversationReportCase): string {
  const found = messages.find(({ number }) => number === report.number);
  if (!found) return "보관 기간이 끝났거나 쓴 회원이 탈퇴해 지워진 글입니다.";
  return [found.text, found.photos.length > 0 && `사진 ${found.photos.length}장`].filter(Boolean).join(" · ");
}

const REFUSED: Record<string, string> = {
  report_decided: "다른 직원이 이미 결정한 신고입니다.",
  no_such_report: "없는 신고입니다.",
};

export function talkReportRefusal(error: Error): string {
  const said = error instanceof ApiError && (REFUSED[error.reason ?? ""] ?? (error.status === 403 && "대화 신고를 볼 권한이 없습니다. 관리자에게 권한을 받아 주세요."));
  return said || "서버가 답하지 않았습니다. 잠시 뒤 다시 하세요.";
}
