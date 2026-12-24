"use client";

/**
 * A listing's edit: its newest version as its owner reads it (photos with short-lived signed addresses), in the form.
 * The form is keyed by the version, so a saved edit starts from the version it made.
 */

import { QueryState } from "@gongzzang/ui";
import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";

import { ListingActions, ListingStatus } from "@/components/listings/listing-actions";
import { ListingForm } from "@/components/listings/listing-form";
import { fetchNewestListing, newestListingKey } from "@/lib/listings/mutations";

export function EditListing({
  id,
  submitting,
}: {
  id: string;
  /** It was just saved: its review request is open. */
  submitting: boolean;
}): React.ReactElement {
  const t = useTranslations("listingForm.editPage");
  const newest = useQuery({
    queryKey: newestListingKey(id),
    queryFn: () => fetchNewestListing(id),
  });

  return (
    <QueryState read={newest} failed={t("loadError")} empty={t("notFound")}>
      {(held) => (
        <>
          <div className="mb-4 flex items-start justify-between gap-4">
            <ListingStatus listing={held.listing} rejectionReason={held.rejection_reason} />
            <ListingActions listing={held.listing} submitting={submitting} />
          </div>
          <ListingForm key={held.listing.version} held={held} />
        </>
      )}
    </QueryState>
  );
}
