"use client";

/**
 * What a member does with a listing besides editing it: an office's draft is published at once (the broker answers for
 * it), a direct one goes to review with its title deed (and each other owner's power of attorney and seal
 * certificate) for staff to check ownership, and one in any other status but closed is closed: taken off the public list, or
 * given up before it ever was on it. The platform's lifecycle decides which applies (its transitions `publish`, `submit`
 * and `close`); a rejection is edited into a draft first. After a
 * transition the owner's reads are fetched again.
 */

import {
  Button,
  Checkbox,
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

import { listingRefusal } from "@/components/listings/listing-form";
import { type AgentPaper, AgentPapers } from "@/components/organizations/agent-papers";
import { PaperUpload } from "@/components/organizations/paper-upload";
import {
  actOnListing,
  type MemberAction,
  MY_LISTINGS_KEY,
  newestListingKey,
} from "@/lib/listings/mutations";
import type { Listing } from "@/lib/listings/platform";

/** What a draft does next. */
function nextOf(listing: Listing): "publish" | "submit" | null {
  if (listing.status !== "draft") return null;
  return listing.transaction_method === "brokerage" ? "publish" : "submit";
}

/** The words of a close: off the public list, or, for one never published, its review called off or its draft given up. */
function closeOf(listing: Listing): "close" | "withdraw" | "discard" | null {
  if (listing.status === "closed") return null;
  if (listing.published_at) return "close";
  return listing.status === "in_review" ? "withdraw" : "discard";
}

export function ListingActions({
  listing,
  submitting = false,
}: {
  listing: Listing;
  /** Its review request starts open. */
  submitting?: boolean;
}): React.ReactElement | null {
  const t = useTranslations("listingForm.actions");
  const refused = useTranslations("listingForm.refused");
  const queryClient = useQueryClient();
  const next = nextOf(listing);
  const close = closeOf(listing);
  const act = useMutation({
    mutationFn: (to: MemberAction) => actOnListing(listing, to),
    onSuccess(_, to) {
      toast.success(t(to === "close" ? `${close ?? "close"}Done` : `${to}Done`));
    },
    onError(error) {
      if (isHTTPError(error) && error.response.status === 412) toast.error(t("moved"));
      else toast.error(listingRefusal(error, t("error"), refused));
    },
    onSettled() {
      void queryClient.invalidateQueries({ queryKey: MY_LISTINGS_KEY });
      void queryClient.invalidateQueries({ queryKey: newestListingKey(listing.listing_id) });
    },
  });
  if (!close) return null;
  return (
    <div className="flex gap-2">
      {next === "submit" ? (
        <SubmitWithDeed
          listingId={listing.listing_id}
          asked={submitting}
          busy={act.isPending}
          onSubmit={() => act.mutate("submit")}
        />
      ) : null}
      {next === "publish" ? (
        <Button
          type="button"
          variant="primary"
          size="sm"
          disabled={act.isPending}
          onClick={() => act.mutate("publish")}
        >
          {t("publish")}
        </Button>
      ) : null}
      <CloseListing words={close} busy={act.isPending} onClose={() => act.mutate("close")} />
    </div>
  );
}

/** A close, asked once more: it takes effect at once. */
function CloseListing({
  words,
  busy,
  onClose,
}: {
  words: "close" | "withdraw" | "discard";
  busy: boolean;
  onClose: () => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.actions");
  const [confirming, setConfirming] = useState(false);
  return (
    <Dialog open={confirming} onOpenChange={setConfirming}>
      <Button
        type="button"
        variant="secondary"
        size="sm"
        disabled={busy}
        onClick={() => setConfirming(true)}
      >
        {t(words)}
      </Button>
      <DialogContent closeLabel={t("confirmClose.cancel")}>
        <DialogTitle className="text-lg font-semibold">
          {t(`confirmClose.${words}.title`)}
        </DialogTitle>
        <DialogDescription className="text-sm text-muted">
          {t(`confirmClose.${words}.description`)}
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
            disabled={busy}
            onClick={() => {
              setConfirming(false);
              onClose();
            }}
          >
            {t(words)}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}

/** A direct draft's review request: asks for its title deed (and two papers of each other owner) first, each put on the
 * listing. */
function SubmitWithDeed({
  listingId,
  asked,
  busy,
  onSubmit,
}: {
  listingId: string;
  asked: boolean;
  busy: boolean;
  onSubmit: () => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.actions");
  const [open, setOpen] = useState(asked);
  const [deed, setDeed] = useState(false);
  // What is up of each other owner's two papers.
  const [others, setOthers] = useState<readonly (readonly AgentPaper[])[]>([]);
  const ready = deed && others.every((up) => up.length === 2);
  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <Button
        type="button"
        variant="primary"
        size="sm"
        disabled={busy}
        onClick={() => setOpen(true)}
      >
        {t("submit")}
      </Button>
      <DialogContent closeLabel={t("confirmSubmit.cancel")}>
        <DialogTitle className="text-lg font-semibold">{t("confirmSubmit.title")}</DialogTitle>
        <DialogDescription className="text-sm text-muted">
          {t("confirmSubmit.description")}
        </DialogDescription>
        <div className="flex flex-col gap-3">
          <PaperUpload
            kind="title_deed"
            label={t("confirmSubmit.deed")}
            listingId={listingId}
            uploaded={deed}
            onUploaded={() => setDeed(true)}
          />
          <Checkbox
            checked={others.length > 0}
            onChange={(event) => setOthers(event.target.checked ? [[]] : [])}
          >
            {t("confirmSubmit.othersToggle")}
          </Checkbox>
          {others.map((up, at) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: an owner is their place in the list, and none is taken out
            <section key={at} className="flex flex-col gap-2">
              <h3 className="text-sm font-semibold text-ink">
                {t("confirmSubmit.other", { number: at + 1 })}
              </h3>
              <AgentPapers
                papers={[
                  { kind: "power_of_attorney", label: t("confirmSubmit.powerOfAttorney") },
                  { kind: "seal_certificate", label: t("confirmSubmit.sealCertificate") },
                ]}
                listingId={listingId}
                uploaded={(kind) => up.includes(kind)}
                onUploaded={(kind) =>
                  setOthers((now) =>
                    now.map((theirs, owner) =>
                      owner === at ? [...new Set([...theirs, kind])] : theirs,
                    ),
                  )
                }
              />
            </section>
          ))}
          {others.length > 0 && (
            <Button
              type="button"
              variant="link"
              size="sm"
              className="self-start px-0"
              onClick={() => setOthers((now) => [...now, []])}
            >
              {t("confirmSubmit.anotherOwner")}
            </Button>
          )}
        </div>
        <div className="flex justify-end gap-2">
          <DialogClose asChild>
            <Button type="button" variant="ghost" size="sm">
              {t("confirmSubmit.cancel")}
            </Button>
          </DialogClose>
          <Button
            type="button"
            variant="primary"
            size="sm"
            disabled={busy || !ready}
            onClick={() => {
              setOpen(false);
              onSubmit();
            }}
          >
            {t("confirmSubmit.confirm")}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}

/** Why review sent a listing back, this time or the last. */
export function RejectionReason({
  listing,
  reason,
}: {
  listing: Listing;
  reason: string | null;
}): React.ReactElement | null {
  const t = useTranslations("listingForm.editPage");
  if (!reason) return null;
  return (
    <p className="text-sm text-error">
      {t(listing.status === "rejected" ? "rejectionReason" : "previousRejectionReason", { reason })}
    </p>
  );
}

/** Where a listing stands, with the reviewer's reason when review sent it back. */
export function ListingStatus({
  listing,
  rejectionReason,
}: {
  listing: Listing;
  rejectionReason: string | null;
}): React.ReactElement {
  const t = useTranslations("listingForm.editPage.statusValues");
  return (
    <div className="space-y-1">
      <p className="font-medium text-ink text-sm">{t(listing.status)}</p>
      <RejectionReason listing={listing} reason={rejectionReason} />
    </div>
  );
}
