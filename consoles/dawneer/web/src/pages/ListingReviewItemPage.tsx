/** @jsxImportSource @perfectory/ui */
import { formatPnu, formatTime } from "@perfectory/korean";
import { Badge, Button, Card, Grid, InfoList, Skeleton, Stack, Text, TextButton } from "@perfectory/ui";
import { useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import { ApiError, type DawneerClient, type Listing, type OwnerAgreed, type ReviewedListing } from "../api/client";
import { ConfirmAction } from "../components/ConfirmAction";
import { documentRefusal } from "../lib/documents";
import {
  descriptionText,
  leftOutText,
  LISTING_STATUS,
  listingRefusal,
  listingTitle,
  offeredText,
  PLACE_UNRESOLVED_LABEL,
  VISIBILITY,
} from "../lib/listingReview";
import { needsReason, ownersRead } from "../lib/ownership";
import { Failed } from "../parts/Failed";
import { DocumentCard } from "./DocumentCard";
import { OwnersAgreed } from "./OwnersAgreed";

/** The parcels under the buildings that the seller keeps, each by its number and area. */
function LeftOut({ client, places }: { client: DawneerClient; places: readonly string[] }) {
  const reads = useQueries({
    queries: places.map((place) => ({
      queryKey: ["place-parcel", place],
      queryFn: () => client.parcelOfPlace(place),
    })),
  });
  return (
    <Stack as="ul" gap="4">
      {places.map((place, at) => (
        <li key={place}>
          {reads[at]?.data ? (
            leftOutText(reads[at].data)
          ) : reads[at]?.isError ? (
            <Text color="danger">지번을 불러오지 못했습니다.</Text>
          ) : (
            <Skeleton />
          )}
        </li>
      ))}
    </Stack>
  );
}

/** One listing's newest version: what the seller wrote, and publish or reject at exactly that version. */
export function ListingReviewItemPage({ client, listingId }: { client: DawneerClient; listingId: string }) {
  const queries = useQueryClient();
  const view = useQuery({
    queryKey: ["review-listing", listingId],
    queryFn: () => client.reviewListing(listingId),
  });
  const [agreed, setAgreed] = useState<(OwnerAgreed | undefined)[]>();
  // Asked for only when staff open them: each look is audited, and opening the title deed here is what lets the
  // listing be published.
  const deeds = useMutation({
    mutationFn: () => client.staffListingOwnership(listingId),
    // A look at the papers again keeps what was picked.
    onSuccess: (papers) => setAgreed((now) => now ?? Array(Math.max(1, ownersRead(papers).length)).fill(undefined)),
  });
  const [outcome, setOutcome] = useState<string | null>(null);

  const back = (
    <Text typography="body-small">
      <TextButton href="#/listings" back color="neutral">
        매물 검토
      </TextButton>
    </Text>
  );
  if (view.isError)
    return (
      <Stack as="section" gap="16">
        {back}
        <Failed title="매물을 불러오지 못했습니다" why={listingRefusal(view.error)} query={view} />
      </Stack>
    );
  if (view.isPending)
    return (
      <Stack as="section" gap="16">
        {back}
        <div aria-busy="true" aria-label="매물을 불러오는 중">
          <Skeleton size="block" />
        </div>
      </Stack>
    );

  const { listing } = view.data;
  const direct = listing.transaction_method === "direct";
  const asksWhy = direct && agreed !== undefined && needsReason(deeds.data ?? [], agreed.length);
  const [color, status] = LISTING_STATUS[listing.status];
  const decide = async (decision: () => Promise<Listing>, said: string) => {
    try {
      const next = await decision();
      setOutcome(said);
      queries.setQueryData<ReviewedListing>(["review-listing", listingId], (read) => read && { ...read, listing: next });
      void queries.invalidateQueries({ queryKey: ["review-listings"] });
    } catch (error) {
      // What was seen is no longer how it stands: it is read again under the refusal.
      if (error instanceof ApiError && (error.status === 409 || error.status === 412))
        void queries.invalidateQueries({ queryKey: ["review-listing", listingId] });
      throw error;
    }
  };

  return (
    <Stack as="section" gap="16">
      {back}
      <Stack row wrap gap="8">
        <Text as="h1" typography="title">
          {listingTitle(listing)}
        </Text>
        <Badge color={color}>{status}</Badge>
        <Text typography="body-small" color="tertiary">
          {formatTime(listing.updated_at)}
        </Text>
      </Stack>
      <Grid min="480">
        <Card>
          <Text as="h2" typography="body" strong>
            매물의 내용
          </Text>
          <InfoList
            rows={[
              ["내놓는 것", offeredText(listing)],
              listing.excluded_place_ids && [
                "빼고 파는 땅",
                <LeftOut key="left-out" client={client} places={listing.excluded_place_ids} />,
              ],
              ["필지", listing.primary_pnu && formatPnu(listing.primary_pnu)],
              listing.place_unresolved_reason && [
                "지도의 자리",
                <Text key="place" color="warning">
                  {PLACE_UNRESOLVED_LABEL[listing.place_unresolved_reason]}
                </Text>,
              ],
              ["공개 범위", VISIBILITY[listing.visibility][0]],
              ["거래 방식", direct ? "직거래" : "중개"],
              ["사진", listing.photos?.length ? `${listing.photos.length}장` : ""],
              ["태그", listing.tags?.join(", ")],
              ["설명", descriptionText(listing.description)],
            ]}
          />
        </Card>
        <Stack gap="16">
          {direct && (
            <Card>
              <Text as="h2" typography="body" strong>
                소유 확인
              </Text>
              <Text as="p" typography="body-small" color="tertiary">
                공개하기 전에 이 매물에 올린 등기부를 열어 소유자가 모두 동의했는지 확인하세요. 열어야 공개할 수 있습니다. 열 때마다 누가 보았는지 기록이 남습니다.
              </Text>
              <Stack row>
                <Button size="s" color="neutral" variant="weak" loading={deeds.isPending} onPress={() => deeds.mutate()}>
                  {deeds.data ? "등기부 다시 보기" : "등기부 보기"}
                </Button>
              </Stack>
              {deeds.isError && (
                <Text as="p" typography="body-small" color="danger" role="alert">
                  등기부를 열지 못했습니다: {documentRefusal(deeds.error)}
                </Text>
              )}
              {deeds.data?.length === 0 && (
                <Text as="p" typography="body-small" color="warning" role="status">
                  올린 등기부가 없습니다.
                </Text>
              )}
            </Card>
          )}
          <Card>
            <Text as="h2" typography="body" strong>
              결정
            </Text>
            {outcome && (
              <Text as="p" typography="body-small" color="positive" role="status">
                {outcome}
              </Text>
            )}
            {listing.status === "in_review" ? (
              <Stack row wrap gap="8">
                <ConfirmAction
                  main
                  label="공개"
                  title="이 매물을 공개할까요?"
                  now={[
                    ["매물", listingTitle(listing)],
                    ["공개 범위", VISIBILITY[listing.visibility][0]],
                  ]}
                  seen={listing.version}
                  disabled={direct && !agreed}
                  effects={[VISIBILITY[listing.visibility][1], "공개한 뒤에는 이 화면에서 되돌릴 수 없습니다."]}
                  {...(asksWhy && {
                    memo: "읽은 소유자와 다르게 고른 이유",
                    memoHelp:
                      "못 읽은 등기부가 있으면 그림으로 확인했다고 적습니다. 감사 기록에 남습니다. 이름은 적지 마세요.",
                  })}
                  onConfirm={(reason) =>
                    decide(
                      () =>
                        client.publishListing(listingId, listing.version, {
                          ...(direct && agreed && { owners: agreed.filter((owner) => owner !== undefined) }),
                          ...(asksWhy && { reason }),
                        }),
                      "공개했습니다.",
                    )
                  }
                  refusal={listingRefusal}
                >
                  {direct && agreed && <OwnersAgreed documents={deeds.data ?? []} agreed={agreed} onAgreed={setAgreed} />}
                </ConfirmAction>
                <ConfirmAction
                  danger
                  label="돌려보내기"
                  title="이 매물을 돌려보낼까요?"
                  now={[["매물", listingTitle(listing)]]}
                  seen={listing.version}
                  effects={["이번에 낸 내용은 손님에게 보이지 않습니다. 앞서 공개한 내용이 있으면 그것이 계속 보입니다.", "매물을 올린 회원이 고쳐서 다시 낼 수 있습니다."]}
                  memo="돌려보내는 이유"
                  memoHelp="매물을 올린 회원이 이 글을 그대로 봅니다."
                  onConfirm={(reason) => decide(() => client.rejectListing(listingId, listing.version, reason), "돌려보냈습니다.")}
                  refusal={listingRefusal}
                />
              </Stack>
            ) : (
              !outcome && (
                <Text as="p" typography="body-small" color="tertiary">
                  지금은 검토를 기다리는 매물이 아니라서 결정할 것이 없습니다.
                </Text>
              )
            )}
          </Card>
        </Stack>
      </Grid>
      {deeds.data?.map((document) => (
        <DocumentCard key={document.document_id} client={client} document={document} onAgain={() => deeds.mutate()} />
      ))}
    </Stack>
  );
}
