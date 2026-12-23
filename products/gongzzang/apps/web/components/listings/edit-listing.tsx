"use client";

/**
 * A listing's edit: its newest version as its owner reads it (photos with short-lived signed addresses), in the form.
 * The form is keyed by the version, so a saved edit starts from the version it made.
 */

import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";

import { ListingActions, ListingStatus } from "@/components/listings/listing-actions";
import { ListingForm } from "@/components/listings/listing-form";
import { fetchNewestListing, newestListingKey } from "@/lib/listings/mutations";

export function EditListing({ id }: { id: string }): React.ReactElement {
  const t = useTranslations("listingForm.editPage");
  const newest = useQuery({
    queryKey: newestListingKey(id),
    queryFn: () => fetchNewestListing(id),
  });

  if (newest.isPending) return <p className="text-sm">{t("loading")}</p>;
  if (newest.isLoadingError) return <p className="text-sm text-red-600">{t("loadError")}</p>;
  return (
    <>
      <div className="mb-4 flex items-start justify-between gap-4">
        <ListingStatus
          listing={newest.data.listing}
          rejectionReason={newest.data.rejection_reason}
        />
        <ListingActions listing={newest.data.listing} />
      </div>
      <ListingForm key={newest.data.listing.version} held={newest.data} />
    </>
  );
}
