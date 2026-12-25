"use client";

/**
 * What a member does with a listing besides editing it: an office's change goes out at once (the broker answers for
 * it), a direct one goes to review with its title deed (and each other owner's power of attorney and seal certificate)
 * for staff to check ownership. A change can be called back from review or given up, and a listing that is out is
 * closed, for a reason. After a step the owner's reads are fetched again.
 */

import {
  Button,
  Checkbox,
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
  RadioChip,
  RadioChips,
} from "@gongzzang/ui";
import { PlatformError } from "@perfectory/platform";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { useId, useState } from "react";
import { toast } from "sonner";

import { type AgentPaper, AgentPapers } from "@/components/organizations/agent-papers";
import { PaperUpload } from "@/components/organizations/paper-upload";
import { refusalDetail } from "@/lib/api/refusal";
import {
  actOnListing,
  type CloseReason,
  type ListingState,
  type MemberAction,
  MY_LISTINGS_KEY,
  type MyListing,
  newestListingKey,
} from "@/lib/listings/mutations";

/** What a change does next. */
function nextOf({ listing, state }: MyListing): "publish" | "submit" | null {
  if (state.revision !== "draft") return null;
  return listing.transaction_method === "brokerage" ? "publish" : "submit";
}

/** How a change is taken back, in its words: from its review, or given up — `revert` when a version before it stays. */
function undoOf({ publication, revision }: ListingState): "withdraw" | "discard" | "revert" | null {
  if (revision === "none") return null;
  if (revision === "in_review") return "withdraw";
  return publication === "unpublished" ? "discard" : "revert";
}

const CLOSE_REASONS = ["sold", "withdrawn"] as const satisfies readonly CloseReason[];

export function ListingActions({
  of,
  submitting = false,
}: {
  of: MyListing;
  /** Its review request starts open. */
  submitting?: boolean;
}): React.ReactElement | null {
  const t = useTranslations("listingForm.actions");
  const queryClient = useQueryClient();
  const { listing, state } = of;
  const next = nextOf(of);
  const undo = undoOf(state);
  const act = useMutation({
    mutationFn: (to: MemberAction) => actOnListing(listing, to),
    onSuccess(_, { step }) {
      toast.success(t(`${step === "discard" && undo === "revert" ? "revert" : step}Done`));
    },
    onError(error) {
      if (error instanceof PlatformError && error.status === 412) toast.error(t("moved"));
      else toast.error(refusalDetail(error, t("error")));
    },
    onSettled() {
      void queryClient.invalidateQueries({ queryKey: MY_LISTINGS_KEY });
      void queryClient.invalidateQueries({ queryKey: newestListingKey(listing.listing_id) });
    },
  });
  if (!undo && state.publication !== "published") return null;
  return (
    <div className="flex flex-wrap gap-2">
      {next === "submit" ? (
        <SubmitWithDeed
          listingId={listing.listing_id}
          asked={submitting}
          busy={act.isPending}
          onSubmit={() => act.mutate({ step: "submit" })}
        />
      ) : null}
      {next === "publish" ? (
        <Button
          type="button"
          variant="primary"
          size="sm"
          disabled={act.isPending}
          onClick={() => act.mutate({ step: "publish" })}
        >
          {t("publish")}
        </Button>
      ) : null}
      {undo && (
        <Confirmed
          words={undo}
          busy={act.isPending}
          onConfirm={() => act.mutate({ step: undo === "withdraw" ? "withdraw" : "discard" })}
        />
      )}
      {state.publication === "published" && (
        <CloseListing
          busy={act.isPending}
          onClose={(reason) => act.mutate({ step: "close", reason })}
        />
      )}
    </div>
  );
}

/** A listing that is out taken down, once its owner says why. */
function CloseListing({
  busy,
  onClose,
}: {
  busy: boolean;
  onClose: (reason: CloseReason) => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.actions.confirm");
  const name = useId();
  const [reason, setReason] = useState<CloseReason>();
  return (
    <Confirmed
      words="close"
      busy={busy}
      ready={!!reason}
      onConfirm={() => reason && onClose(reason)}
    >
      <RadioChips legend={t("close.reason")}>
        {CLOSE_REASONS.map((value) => (
          <RadioChip
            key={value}
            name={name}
            checked={reason === value}
            onChange={() => setReason(value)}
          >
            {t(`close.reasons.${value}`)}
          </RadioChip>
        ))}
      </RadioChips>
    </Confirmed>
  );
}

/** A step that takes something back, asked once more: it takes effect at once. */
function Confirmed({
  words,
  busy,
  ready = true,
  onConfirm,
  children,
}: {
  words: "close" | "withdraw" | "discard" | "revert";
  busy: boolean;
  ready?: boolean;
  onConfirm: () => void;
  children?: React.ReactNode;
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
      <DialogContent closeLabel={t("confirm.cancel")}>
        <DialogTitle className="text-lg font-semibold">{t(`confirm.${words}.title`)}</DialogTitle>
        <DialogDescription className="text-sm text-muted">
          {t(`confirm.${words}.description`)}
        </DialogDescription>
        {children}
        <div className="flex justify-end gap-2">
          <DialogClose asChild>
            <Button type="button" variant="ghost" size="sm">
              {t("confirm.cancel")}
            </Button>
          </DialogClose>
          <Button
            type="button"
            variant="destructive"
            size="sm"
            disabled={busy || !ready}
            onClick={() => {
              setConfirming(false);
              onConfirm();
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

/** Where a listing stands, in one of the kinds a member's list has (`statusValues`). */
export type Standing = "draft" | "rejected" | "in_review" | "published" | "paused" | "closed";

export function standingOf({ publication, revision, hidden }: ListingState): Standing {
  if (publication === "published") return hidden ? "paused" : "published";
  // One closed and being changed is where its change is: its owner is putting it out again.
  return revision === "none" ? "closed" : revision;
}

/** What else is to be said of where it stands: why it is not seen or over, what waits beside it, why review sent it back. */
export function StandingNotes({ state }: { state: ListingState }): React.ReactElement | null {
  const t = useTranslations("listingForm.editPage");
  const { publication, revision, hidden, closed_reason, rejection_reason } = state;
  const notes = [
    hidden && t(`hidden.${hidden}`),
    closed_reason && revision === "none" && t(`closedReason.${closed_reason}`),
    publication === "published" && revision !== "none" && t(`beside.${revision}`),
  ].filter((note) => typeof note === "string");
  return (
    <>
      {notes.map((note) => (
        <p key={note} className="text-sm text-muted">
          {note}
        </p>
      ))}
      {rejection_reason && (
        <p className="text-sm text-error">
          {t(revision === "rejected" ? "rejectionReason" : "previousRejectionReason", {
            reason: rejection_reason,
          })}
        </p>
      )}
    </>
  );
}

/** Where a listing stands, and what is to be said of it. */
export function ListingStatus({ state }: { state: ListingState }): React.ReactElement {
  const t = useTranslations("listingForm.editPage.statusValues");
  return (
    <div className="space-y-1">
      <p className="font-medium text-ink text-sm">{t(standingOf(state))}</p>
      <StandingNotes state={state} />
    </div>
  );
}
