"use client";

/**
 * A listing's edit: its newest version as its owner reads it (photos with short-lived signed addresses), in the form.
 * The form is keyed by the version, so a saved edit starts from the version it made.
 */

import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";

import { ListingForm } from "@/components/listings/listing-form";
import { fetchNewestListing, newestListingKey } from "@/lib/listings/mutations";

export function EditListing({ id }: { id: string }): React.ReactElement {
  const t = useTranslations("listingForm.editPage");
  const newest = useQuery({
    queryKey: newestListingKey(id),
    queryFn: () => fetchNewestListing(id),
  });

  if (newest.isPending) return <p className="text-sm">{t("loading")}</p>;
  if (newest.isError) return <p className="text-sm text-red-600">{t("loadError")}</p>;
  return (
    <>
      <p className="mb-4 text-sm text-[var(--color-muted)]">
        {t("status", {
          status: t(`statusValues.${newest.data.listing.status}`),
          version: newest.data.listing.version,
        })}
      </p>
      <ListingForm key={newest.data.listing.version} held={newest.data} />
    </>
  );
}
