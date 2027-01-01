"use client";

import { LastResort } from "@perfectory/ui/broken";
import { reportBroken } from "@/lib/faults";
// Every page loads this file: the whole of ko.json would come with it.
import { errorPage } from "@/lib/i18n/messages/error.ko.json";

export default function GlobalError({ error }: { error: Error & { digest?: string } }) {
  const { title, description, number, retry } = errorPage;
  return (
    <LastResort
      error={error}
      report={reportBroken}
      words={{ title, what: description, number, again: retry }}
    />
  );
}
