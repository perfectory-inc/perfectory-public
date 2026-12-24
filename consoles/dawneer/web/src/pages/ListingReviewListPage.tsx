/** @jsxImportSource @perfectory/ui */
import { formatPnu, formatTime } from "@perfectory/korean";
import { Card, Result, Stack, Table, Text, TextButton } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";

import type { DawneerClient } from "../api/client";
import { ASSET_TYPE_LABEL, listingRefusal, listingTitle } from "../lib/listingReview";
import { Failed } from "../parts/Failed";
import { PageButtons } from "../parts/PageButtons";

/** Listings waiting for a reviewer, oldest submission first, page by page. */
export function ListingReviewListPage({ client }: { client: DawneerClient }) {
  const [cursors, setCursors] = useState<string[]>([]);
  const cursor = cursors.at(-1);
  const page = useQuery({
    queryKey: ["review-listings", cursor ?? ""],
    queryFn: () => client.reviewListings(cursor),
  });
  const next = page.data?.next_cursor;

  return (
    <Stack as="section" gap="16">
      <Stack gap="4">
        <Text as="h1" typography="title">
          매물 검토
        </Text>
        <Text as="p" typography="body-small" color="tertiary">
          직거래로 낸 매물을 오래 기다린 것부터 봅니다.
        </Text>
      </Stack>
      <Card gap="16">
        {page.isError ? (
          <Failed title="매물을 불러오지 못했습니다" why={listingRefusal(page.error)} query={page} />
        ) : page.data?.listings.length === 0 ? (
          <Result title="검토를 기다리는 매물이 없습니다" />
        ) : (
          <Table
            label="매물 검토"
            rows={page.data?.listings}
            rowKey={(listing) => listing.listing_id}
            columns={[
              {
                title: "매물",
                rowHeader: true,
                nowrap: true,
                cell: (listing) => (
                  <TextButton href={`#/listings/${listing.listing_id}`}>{listingTitle(listing)}</TextButton>
                ),
              },
              { title: "대표 자산", nowrap: true, cell: (listing) => ASSET_TYPE_LABEL[listing.asset_type] },
              { title: "필지", nowrap: true, cell: (listing) => listing.primary_pnu && formatPnu(listing.primary_pnu) },
              { title: "낸 때", nowrap: true, cell: (listing) => formatTime(listing.updated_at) },
            ]}
          />
        )}
        <PageButtons
          previous={cursors.length > 0 && (() => setCursors(cursors.slice(0, -1)))}
          next={Boolean(next) && (() => next && setCursors([...cursors, next]))}
        />
      </Card>
    </Stack>
  );
}
