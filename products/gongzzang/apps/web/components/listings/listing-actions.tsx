"use client";

/**
 * What a member does with a listing besides editing it: a draft goes to review, a published listing is closed. The
 * platform's lifecycle decides which applies (its transitions `submit` and `close`); a rejection is edited into a
 * draft first. After a transition the owner's reads are fetched again.
 */

import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from "@gongzzang/ui";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { isHTTPError } from "ky";
import { useTranslations } from "next-intl";
import { useState } from "react";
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
  const [confirming, setConfirming] = useState(false);
  if (!action) return null;
  if (action === "submit") {
    return (
      <Button
        type="button"
        variant="primary"
        size="sm"
        disabled={act.isPending}
        onClick={() => act.mutate("submit")}
      >
        {t("submit")}
      </Button>
    );
  }
  // A close takes the listing off the public list at once: asked once more.
  return (
    <Dialog open={confirming} onOpenChange={setConfirming}>
      <Button
        type="button"
        variant="secondary"
        size="sm"
        disabled={act.isPending}
        onClick={() => setConfirming(true)}
      >
        {t("close")}
      </Button>
      <DialogContent closeLabel={t("confirmClose.cancel")}>
        <DialogTitle className="text-lg font-semibold">{t("confirmClose.title")}</DialogTitle>
        <DialogDescription className="text-sm text-[var(--color-muted)]">
          {t("confirmClose.description")}
        </DialogDescription>
        <div className="flex justify-end gap-2">
          <DialogClose asChild>
            <Button type="button" variant="ghost" size="sm">
              {t("confirmClose.cancel")}
            </Button>
          </DialogClose>
          <Button
            type="button"
            variant="destructive"
            size="sm"
            disabled={act.isPending}
            onClick={() => {
              setConfirming(false);
              act.mutate("close");
            }}
          >
            {t("confirmClose.confirm")}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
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
        <p className="text-sm text-red-600">
          {t(listing.status === "rejected" ? "rejectionReason" : "previousRejectionReason", {
            reason: rejectionReason,
          })}
        </p>
      ) : null}
    </div>
  );
}
