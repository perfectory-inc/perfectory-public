/** @jsxImportSource @perfectory/ui */
import { formatTime } from "@perfectory/korean";
import { Card, TextButton } from "@perfectory/ui";

import { listingRefusal, listingTitle, placeText, scopeText } from "../lib/listingReview";
import { staffListingsInfiniteOptions } from "@perfectory/platform/listing/query";
import { usePages } from "@perfectory/ui/read";
import { paged, rowsOf } from "../lib/asks";
import { Screen } from "../parts/Screen";
import { Listed } from "../parts/Shown";

/** Listings waiting for a reviewer, the longest waiting first, page by page. */
export function ListingReviewListPage() {
  const read = usePages(paged(staffListingsInfiniteOptions()));

  return (
    <Screen title="매물 검토" note="직거래로 낸 매물을 오래 기다린 것부터 봅니다.">
      <Card gap="16">
        <Listed
          read={read}
          rows={rowsOf(read)}
          lost={{ title: "매물을 불러오지 못했습니다", why: listingRefusal }}
          none="검토를 기다리는 매물이 없습니다"
          label="매물 검토"
          rowKey={({ listing }) => listing.listing_id}
          columns={[
            {
              title: "매물",
              rowHeader: true,
              nowrap: true,
                cell: ({ listing }) => (
                  <TextButton href={`/listings/${listing.listing_id}`}>{listingTitle(listing)}</TextButton>
                ),
            },
            { title: "내놓는 것", nowrap: true, cell: ({ listing }) => scopeText(listing) },
            { title: "주소", nowrap: true, cell: placeText },
            { title: "낸 때", nowrap: true, cell: ({ listing }) => formatTime(listing.updated_at) },
          ]}
        />
      </Card>
    </Screen>
  );
}
