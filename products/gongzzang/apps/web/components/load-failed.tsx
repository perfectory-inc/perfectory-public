"use client";

import { Button } from "@gongzzang/ui";
import type { UseQueryResult } from "@tanstack/react-query";
import { isHTTPError, isNetworkError } from "ky";
import { useTranslations } from "next-intl";

/** What could not be read, why in the reader's words, and the button that asks for it again. */
export function LoadFailed({
  what,
  error,
  retry,
}: {
  readonly what: string;
  readonly error: unknown;
  readonly retry: () => unknown;
}): React.ReactElement {
  const t = useTranslations("errors");
  return (
    <div
      role="alert"
      className="flex flex-wrap items-center justify-between gap-3 rounded-[var(--radius-md)] border border-[var(--color-hairline)] bg-[var(--color-canvas)] px-4 py-3 text-[length:var(--text-body-sm)]"
    >
      <div>
        <p className="font-semibold text-[var(--color-error)]">{what}</p>
        <p className="text-[var(--color-muted)]">{t(reason(error))}</p>
      </div>
      <Button type="button" variant="secondary" size="sm" onClick={() => void retry()}>
        {t("again")}
      </Button>
    </div>
  );
}

export type Read = Pick<UseQueryResult, "isLoadingError" | "error" | "refetch">;

/** The same for reads a screen shows nothing of until they answer: nothing while none of them has failed. */
export function ReadsFailed({
  what,
  reads,
}: {
  readonly what: string;
  readonly reads: readonly Read[];
}): React.ReactElement | null {
  const failed = reads.filter((read) => read.isLoadingError);
  if (!failed[0]) return null;
  return (
    <LoadFailed
      what={what}
      error={failed[0].error}
      retry={() => failed.map((read) => read.refetch())}
    />
  );
}

function reason(error: unknown): "network" | "signedOut" | "server" {
  // A `fetch` that never reached the server rejects with a TypeError.
  if (isNetworkError(error) || error instanceof TypeError) return "network";
  if (isHTTPError(error) && error.response.status === 401) return "signedOut";
  return "server";
}
