/** @jsxImportSource @perfectory/ui */
"use client";

import { Checkbox, PanelSection, Stack, Text, TextButton } from "@perfectory/ui";
import { type Read, useWhole } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import { type MyListing, myListingsQuery } from "@/lib/listings/mutations";
import { kindOf } from "@/lib/listings/platform";
import { useDealPrice } from "@/lib/listings/price";
import { lotOf } from "@/lib/listings/said";
import type { InCharge } from "./in-charge";

export const isOf = (member: string) => (each: MyListing) => each.state.owner_member_id === member;

/** `of` 의 매물 가운데 `fits` 인 것 모두. 다 보고 고르게 끝까지 읽어요. 어디의 것인지 없으면 묻지 않아요. */
export const useEveryListing = (
  of: string | null,
  fits: (held: MyListing) => boolean,
): Read<readonly MyListing[]> =>
  useWhole(of === null ? null : myListingsQuery("office")).map((pages = []) =>
    pages
      .flatMap(({ items }) => items)
      .filter((held) => held.state.organization_id === of && fits(held)),
  );

/** 매물 하나를 한 줄로: 무엇·어디와 값. */
export function useLine() {
  const words = useTranslations("listings.values");
  const wait = useTranslations("find.card");
  const priceOf = useDealPrice();
  return ({ listing, address }: MyListing) => ({
    what: words(kindOf(listing)),
    where: address ? lotOf(address) : wait("addressWait"),
    price: priceOf(listing),
  });
}

/** 매물 여럿을 맡은 사람마다 묶어 골라요. */
export function Pick({
  title,
  lack,
  none,
  people,
  listings,
  ids,
  onIds,
}: {
  readonly title: string;
  /** 고르지 않고 눌렀을 때의 말. */
  readonly lack: string | false;
  /** 고를 매물이 없을 때의 말. */
  readonly none: string;
  readonly people: readonly InCharge[];
  readonly listings: readonly MyListing[];
  readonly ids: ReadonlySet<string>;
  readonly onIds: (ids: ReadonlySet<string>) => void;
}): React.ReactElement {
  return (
    <PanelSection look="question" title={title}>
      {lack && (
        <Text as="p" typography="body-small" color="danger" role="alert">
          {lack}
        </Text>
      )}
      {people.map((person) => (
        <Theirs
          key={person.member_id}
          person={person}
          listings={listings.filter(isOf(person.member_id))}
          ids={ids}
          onIds={onIds}
        />
      ))}
      {listings.length === 0 && (
        <Text as="p" typography="body-small" color="tertiary">
          {none}
        </Text>
      )}
    </PanelSection>
  );
}

/** 한 사람이 맡은 매물들을 골라요. */
function Theirs({
  person,
  listings,
  ids,
  onIds,
}: {
  readonly person: InCharge;
  readonly listings: readonly MyListing[];
  readonly ids: ReadonlySet<string>;
  readonly onIds: (ids: ReadonlySet<string>) => void;
}) {
  const t = useTranslations("sell.pick");
  const lineOf = useLine();
  if (listings.length === 0) return null;
  const every = listings.every(({ listing }) => ids.has(listing.listing_id));
  const turn = (on: boolean, each: readonly MyListing[]) => {
    const next = new Set(ids);
    for (const { listing } of each) {
      if (on) next.add(listing.listing_id);
      else next.delete(listing.listing_id);
    }
    onIds(next);
  };
  return (
    <Stack gap="12">
      <Stack row between align="center">
        <Text typography="body-small" strong>
          {t("theirs", { name: person.called, count: listings.length })}
        </Text>
        <TextButton size="body-small" onPress={() => turn(!every, listings)}>
          {t(every ? "none" : "every")}
        </TextButton>
      </Stack>
      {listings.map((held) => {
        const { what, where, price } = lineOf(held);
        return (
          <Checkbox
            key={held.listing.listing_id}
            label={`${what} ${where} · ${price}`}
            checked={ids.has(held.listing.listing_id)}
            onChange={(on) => turn(on, [held])}
          />
        );
      })}
    </Stack>
  );
}
