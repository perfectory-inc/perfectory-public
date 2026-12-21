"use client";

/**
 * A member reports someone's published listing: one of the contract's reasons and an optional memo. The platform
 * refuses the owner's own listing (403), a second report while the first waits for its decision (409) and more than
 * the day's reports (429); each refusal is said in its own words.
 */

import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
  Label,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@gongzzang/ui";
import { useMutation } from "@tanstack/react-query";
import { isHTTPError } from "ky";
import { Flag } from "lucide-react";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { toast } from "sonner";

import {
  REPORT_MEMO_MAX,
  REPORT_REASONS,
  type ReportReason,
  reportListing,
} from "@/lib/listings/report";
import { isReadOnlyPreview } from "@/lib/preview";
import { useSignedIn } from "@/lib/session/signed-in";

const REFUSAL: Partial<Record<number, "own" | "already" | "limit">> = {
  403: "own",
  409: "already",
  429: "limit",
};

/** 남의 게시된 매물을 신고하는 깃발. 로그인하지 않았거나 미리보기(로그인도 공짱 API 도 없음)면 그리지 않아요. */
export function ReportListingButton({ listingId }: { listingId: string }) {
  const signedIn = useSignedIn();
  if (isReadOnlyPreview() || !signedIn) return null;
  return <ReportDialog listingId={listingId} />;
}

function ReportDialog({ listingId }: { listingId: string }) {
  const t = useTranslations("listings.report");
  const [open, setOpen] = useState(false);
  const [reason, setReason] = useState<ReportReason | null>(null);
  const [memo, setMemo] = useState("");
  const send = useMutation({
    mutationFn: (chosen: ReportReason) =>
      reportListing(listingId, { reason: chosen, memo: memo.trim() || null }),
    onSuccess() {
      toast.success(t("done"));
      setOpen(false);
      setReason(null);
      setMemo("");
    },
    onError(error) {
      const refusal = isHTTPError(error) ? REFUSAL[error.response.status] : undefined;
      toast.error(t(refusal ? `refused.${refusal}` : "error"));
    },
  });
  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <Button
        type="button"
        variant="ghost"
        size="icon"
        aria-label={t("open")}
        title={t("open")}
        onClick={() => setOpen(true)}
      >
        <Flag className="h-5 w-5" aria-hidden="true" />
      </Button>
      <DialogContent closeLabel={t("cancel")}>
        <DialogTitle className="text-lg font-semibold">{t("title")}</DialogTitle>
        <DialogDescription className="text-sm text-[var(--color-muted)]">
          {t("description")}
        </DialogDescription>
        <div className="space-y-2">
          <Label htmlFor="report-reason">{t("reason")}</Label>
          <Select value={reason ?? undefined} onValueChange={(v) => setReason(v as ReportReason)}>
            <SelectTrigger id="report-reason">
              <SelectValue placeholder={t("reasonPlaceholder")} />
            </SelectTrigger>
            <SelectContent>
              {REPORT_REASONS.map(({ code, label }) => (
                <SelectItem key={code} value={code}>
                  {label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
        <div className="space-y-2">
          <Label htmlFor="report-memo">{t("memo")}</Label>
          <textarea
            id="report-memo"
            rows={4}
            maxLength={REPORT_MEMO_MAX}
            value={memo}
            onChange={(event) => setMemo(event.target.value)}
            className="flex w-full rounded-[var(--radius-md)] border border-[var(--color-hairline)] bg-[var(--color-canvas)] p-3.5"
          />
        </div>
        <div className="flex justify-end gap-2">
          <DialogClose asChild>
            <Button type="button" variant="ghost" size="sm">
              {t("cancel")}
            </Button>
          </DialogClose>
          <Button
            type="button"
            variant="destructive"
            size="sm"
            disabled={reason === null || send.isPending}
            onClick={() => reason && send.mutate(reason)}
          >
            {t("send")}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
