"use client";

import { Checkbox } from "@gongzzang/ui";
import { useTranslations } from "next-intl";
import { useId, useRef, useState } from "react";

import { PaperUpload } from "@/components/organizations/paper-upload";

/** 남이 맡겼다고 말하는 서류. */
export type AgentPaper = "power_of_attorney" | "seal_certificate";

/** 남이 맡긴 일을 할 때 내는 서류들: 진짜이고 권한이 있다고 확인해야 올릴 수 있어요. 먼저 올리려 하면 확인하는 칸으로 가요. */
export function AgentPapers({
  papers,
  listingId,
  uploaded,
  onUploaded,
}: {
  readonly papers: readonly { kind: AgentPaper; label: string; hint?: string }[];
  readonly listingId?: string;
  readonly uploaded: (kind: AgentPaper) => boolean;
  readonly onUploaded: (kind: AgentPaper, documentId: string) => void;
}): React.ReactElement {
  const t = useTranslations("organization.paper");
  const [stated, setStated] = useState(false);
  const [asked, setAsked] = useState(false);
  const statement = useRef<HTMLInputElement>(null);
  const first = useId();
  return (
    <div className="flex flex-col gap-2">
      <Checkbox
        ref={statement}
        checked={stated}
        onChange={(event) => setStated(event.target.checked)}
        {...(asked && !stated && { "aria-invalid": true, "aria-describedby": first })}
      >
        {t("statement")}
      </Checkbox>
      {asked && !stated && (
        <p id={first} role="alert" className="text-sm text-error">
          {t("stateFirst")}
        </p>
      )}
      {papers.map(({ kind, label, hint }) => (
        <PaperUpload
          key={kind}
          kind={kind}
          label={label}
          {...(hint && { hint })}
          {...(listingId && { listingId })}
          stated={stated}
          onUnstated={() => {
            setAsked(true);
            statement.current?.focus();
          }}
          uploaded={uploaded(kind)}
          onUploaded={(documentId) => onUploaded(kind, documentId)}
        />
      ))}
    </div>
  );
}
