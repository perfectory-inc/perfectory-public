/** @jsxImportSource @perfectory/ui */
import { Stack, Text, TextButton } from "@perfectory/ui";

import type { DealListingCard } from "@perfectory/platform/member";
import type { SessionInfo } from "../api/session";
import { cardSize, cardTitle, NOT_SHOWN } from "../lib/deals";

/** A listing as staff may know it: its page on the member site, its price and size, and where the brokerage edits one it holds. */
export function ListingName({ id, card, me, edits }: { id: string; card: DealListingCard | null; me: SessionInfo; edits?: boolean }) {
  if (!card) return <Text color="tertiary">{NOT_SHOWN}</Text>;
  return (
    <Stack gap="4" align="start">
      <TextButton href={`${me.gongzzang}/listings/${id}`} newWindow>
        {cardTitle(card)}
      </TextButton>
      <Text typography="caption" color="tertiary">
        {cardSize(card)}
      </Text>
      {edits && (
        <Text typography="caption">
          <TextButton href={`${me.gongzzang}/listings/${id}/edit`} newWindow>
            공짱에서 고치기
          </TextButton>
        </Text>
      )}
    </Stack>
  );
}
