"use client";

/**
 * What a member does with a listing besides editing it: a draft goes to review, a published listing is closed. The
 * platform's lifecycle decides which applies (its transitions `submit` and `close`); a rejection is edited into a
 * draft first. After a transition the owner's reads are fetched again.
 */

import { Button } from "@gongzzang/ui";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { isHTTPError } from "ky";
import { useTranslations } from "next-intl";
import { toast } from "sonner";

import { showCreateListingHttpError } from "@/components/listings/listing-form";
import {
  actOnListing,
  type MemberAction,
  MY_LISTINGS_KEY,
  newestListingKey,
} from "@/lib/listings/mutations";
import type { Listing } from "@/lib/listings/platform";

const ACTION: Partial<Record<Listing["status"], MemberAction>> = {
  draft: "submit",
  published: "close",
};

export function ListingActions({ listing }: { listing: Listing }): React.ReactElement | null {
  const t = useTranslations("listingForm.actions");
  const queryClient = useQueryClient();
  const action = ACTION[listing.status];
  const act = useMutation({
    mutationFn: (to: MemberAction) => actOnListing(listing, to),
    onSuccess(_, to) {
      toast.success(t(`${to}Done`));
    },
    async onError(error) {
      if (isHTTPError(error) && error.response.status === 412) toast.error(t("moved"));
      else await showCreateListingHttpError(error, t("error"));
    },
    onSettled() {
      void queryClient.invalidateQueries({ queryKey: MY_LISTINGS_KEY });
      void queryClient.invalidateQueries({ queryKey: newestListingKey(listing.listing_id) });
    },
  });
  if (!action) return null;
  return (
    <Button
      type="button"
      variant={action === "submit" ? "primary" : "secondary"}
      size="sm"
      disabled={act.isPending}
      onClick={() => act.mutate(action)}
    >
      {t(action)}
    </Button>
  );
}

/** A listing's status in the platform's words, with the reviewer's reason when review rejected it. */
export function ListingStatus({
  listing,
  rejectionReason,
}: {
  listing: Listing;
  rejectionReason: string | null;
}): React.ReactElement {
  const t = useTranslations("listingForm.editPage");
  return (
    <div className="space-y-1">
      <p className="text-sm text-[var(--color-muted)]">
        {t("status", { status: t(`statusValues.${listing.status}`), version: listing.version })}
      </p>
      {rejectionReason ? (
        <p className="text-sm text-red-600">{t("rejectionReason", { reason: rejectionReason })}</p>
      ) : null}
    </div>
  );
}
