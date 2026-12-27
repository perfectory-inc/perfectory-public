/** @jsxImportSource @perfectory/ui */
import { formatTime, lotOfPnu } from "@perfectory/korean";
import { Card, Result, Select, Stack, Table, Text, TextButton } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";

import type { DawneerClient, ListingView } from "../api/client";
import { listingRefusal, listingStatus, listingTitle, scopeText, whereText } from "../lib/listingReview";
import { Failed } from "../parts/Failed";
import { PageButtons } from "../parts/PageButtons";

/** Listings waiting for a reviewer, or those whose parcel is gone, page by page: the longest waiting, or gone, first. */
export function ListingReviewListPage({ client }: { client: DawneerClient }) {
  const [view, setView] = useState<"land_ended">();
  const [cursors, setCursors] = useState<string[]>([]);
  const cursor = cursors.at(-1);
  const page = useQuery({
    queryKey: ["review-listings", view ?? "", cursor ?? ""],
    queryFn: () => client.staffListings({ view, page_token: cursor }),
  });
  const next = page.data?.next_page_token;

  return (
    <Stack as="section" gap="16">
      <Stack gap="4">
        <Text as="h1" typography="title">
          매물 검토
        </Text>
        <Text as="p" typography="body-small" color="tertiary">
          {view
            ? "땅이 나뉘거나 합쳐져 지번이 없어진 매물을 먼저 없어진 것부터 봅니다. 매물은 저절로 내려가지 않고, 올린 회원이 땅을 다시 골라야 합니다."
            : "직거래로 낸 매물을 오래 기다린 것부터 봅니다."}
        </Text>
      </Stack>
      <Card gap="16">
        <Stack row>
          <Select
            label="볼 매물"
            none="검토를 기다리는 매물"
            value={view}
            options={[{ value: "land_ended", label: "지번이 없어진 매물" }]}
            onChange={(next) => {
              setView(next);
              setCursors([]);
            }}
          />
        </Stack>
        {page.isError ? (
          <Failed title="매물을 불러오지 못했습니다" why={listingRefusal(page.error)} query={page} />
        ) : page.data?.items.length === 0 ? (
          <Result title={view ? "지번이 없어진 매물이 없습니다" : "검토를 기다리는 매물이 없습니다"} />
        ) : (
          <Table
            label="매물 검토"
            rows={page.data?.items}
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
              { title: "주소", nowrap: true, cell: whereText },
              ...(view
                ? [
                    {
                      title: "상태",
                      nowrap: true,
                      cell: ({ state }: ListingView) => state && listingStatus(state).map(([, word]) => word).join(" · "),
                    },
                    {
                      title: "없어진 지번",
                      wide: true,
                      // Without gone parcels, its lister named other land already, sent in or not yet.
                      cell: ({ land_ended: ended, state }: ListingView) =>
                        ended?.pnus.map(lotOfPnu).join(", ") ??
                        (state?.revision === "in_review" ? "땅을 고쳐 검토 대기" : "땅을 고치는 중"),
                    },
                    {
                      title: "없어진 것을 안 때",
                      nowrap: true,
                      cell: ({ land_ended: ended }: ListingView) => ended && formatTime(ended.at),
                    },
                  ]
                : [{ title: "낸 때", nowrap: true, cell: ({ listing }: ListingView) => formatTime(listing.updated_at) }]),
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
