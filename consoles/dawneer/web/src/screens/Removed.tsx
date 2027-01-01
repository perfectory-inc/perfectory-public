/** @jsxImportSource @perfectory/ui */
import { formatTime } from "@perfectory/korean";
import { InfoList, Stack } from "@perfectory/ui";

import type { ListingCase } from "@perfectory/platform/listing";
import { ConfirmAction } from "../components/ConfirmAction";
import { reasonText, removedText, restrictsUntil, staffOnly } from "../lib/listingReport";
import { listingRefusal, listingTitle } from "../lib/listingReview";
import type { Act } from "../lib/send";

/** That staff took the listing down, as its lister reads why, and the act that brings it back; nothing of any other. */
export function Removed({ view, onRestore }: { view: ListingCase; onRestore: (reason: string) => Act }) {
  const removed = view.listing?.state?.removed;
  if (!view.listing || !removed) return null;
  const why: [string, string][] = [
    ["내린 이유", removedText(removed)],
    ["내린 때", formatTime(removed.removed_at)],
  ];
  const held = view.reports.flatMap(({ report_id, reason, decision }) => {
    const until = restrictsUntil(decision);
    return until ? [{ report_id, text: `${reasonText(reason)} 신고: ${formatTime(until)}까지` }] : [];
  });
  const restore = view.actions.find(({ action }) => action === "restore");
  return (
    <Stack gap="16">
      <InfoList rows={why} />
      {restore && (
        <Stack row>
          <ConfirmAction
            label="내린 매물 되돌리기"
            confirm="되돌리기"
            title="내린 매물을 되돌릴까요?"
            now={[
              ["매물", listingTitle(view.listing.listing)],
              ...why,
              held.length > 0 && [
                "함께 풀리는 제한",
                <Stack key="held" as="ul" gap="4">
                  {held.map(({ report_id, text }) => (
                    <li key={report_id}>{text}</li>
                  ))}
                </Stack>,
              ],
            ]}
            seen={view.fingerprint}
            disabled={restore.refused !== null}
            effects={[
              "매물이 내리기 전 모습으로 돌아옵니다. 그때 공개 중이었으면 검토 없이 바로 다시 보이고, 올린 회원에게 알림이 갑니다.",
              "그사이 중개 계약이 끝나 파는 곳이 바뀌었으면 검토를 거친 뒤에 보입니다.",
              ...(held.length > 0 ? [`이 매물의 신고로 건 올리기 제한 ${held.length}개도 함께 풀립니다.`] : []),
            ]}
            memo={staffOnly("되돌리는 이유")}
            memoMax={2000}
            onConfirm={onRestore}
            refusal={listingRefusal}
          />
        </Stack>
      )}
    </Stack>
  );
}
