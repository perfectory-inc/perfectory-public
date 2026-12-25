/** @jsxImportSource @perfectory/ui */
import { formatTime } from "@perfectory/korean";
import { Card, InfoList, Stack, Text } from "@perfectory/ui";

import type { DawneerClient, ListingCase } from "../api/client";
import { removedText } from "../lib/listingReport";
import { useStaffNames } from "../lib/staffNames";

/** Every time staff took the listing down, oldest first, and brought it back; nothing when they never did. */
export function Removals({ client, removals }: { client: DawneerClient; removals: ListingCase["removals"] }) {
  const staffName = useStaffNames(client, removals.flatMap(({ removed_by, undone }) => [removed_by, undone?.undone_by]));
  if (removals.length === 0) return null;
  const staff = (id: string) => (
    <Text key={id} title={id}>
      {staffName(id)}
    </Text>
  );
  return (
    <Card>
      <Text as="h2" typography="body" strong>
        직원이 이 매물을 내린 기록
      </Text>
      <Stack as="ul" gap="24">
        {removals.map((removal) => {
          const { note, removed_by, removed_at, undone } = removal;
          return (
            <li key={removed_at}>
              <InfoList
                rows={[
                  ["내린 이유", removedText(removal)],
                  ["내린 때", formatTime(removed_at)],
                  removed_by !== null && ["내린 직원", staff(removed_by)],
                  note !== null && ["내릴 때 메모", note],
                  undone && ["되돌린 이유", undone.reason],
                  undone && ["되돌린 때", formatTime(undone.undone_at)],
                  undone && ["되돌린 직원", staff(undone.undone_by)],
                ]}
              />
            </li>
          );
        })}
      </Stack>
    </Card>
  );
}
