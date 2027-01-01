/** @jsxImportSource @perfectory/ui */
"use client";

import { replaceClaimPapers } from "@perfectory/platform/member";
import { Button, Form, Panel, PanelSection } from "@perfectory/ui";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { PaperRefused } from "@/lib/api/refusal";
import { businessChanged } from "@/lib/data/business";
import { useSend } from "@/lib/send";
import { useWayOut } from "../me/way-out";
import { type AgentPaper, AgentPaperField, useMonthsOf } from "./agent-paper";
import { NotSent, paperIdOf, Statement } from "./person-step";

/** 맞지 않았던 서류 하나만 다시: 보내면 바로 직원에게 돌아가요. */
export function ReplacePaper({
  claimId,
  kind,
}: {
  readonly claimId: string;
  readonly kind: AgentPaper;
}): React.ReactElement {
  const t = useTranslations("business");
  const said = useTranslations("organization.paper");
  const queryClient = useQueryClient();
  const wayOut = useWayOut();
  const months = useMonthsOf(kind);
  const [file, setFile] = useState<File>();
  const [stated, setStated] = useState(false);
  const replace = useSend({
    shows: "after",
    leaves: true,
    tells: "apart",
    send: async (paper: File, headers) =>
      replaceClaimPapers({
        path: { claim_id: claimId },
        body: { [`${kind}_id`]: await paperIdOf(kind, paper) },
        headers,
      }),
    done: () => businessChanged(queryClient),
  });
  return (
    <Form onSubmit={() => file && replace.send(file)}>
      <Panel
        title={t("title")}
        {...wayOut}
        note={
          replace.error &&
          !(replace.error instanceof PaperRefused) && (
            <NotSent of={replace.error} failed={said("notSent")} />
          )
        }
        footer={
          <Button block size="l" type="submit" loading={replace.busy}>
            {t("answer.sendPaper")}
          </Button>
        }
      >
        <PanelSection
          look="question"
          title={t(`answer.replace_${kind}.title`)}
          description={t(`answer.replace_${kind}.what`, { months })}
          asset={{ icon: "document", color: "red" }}
        >
          <AgentPaperField kind={kind} file={file} error={replace.error} onPick={setFile} />
          <Statement stated={stated} onChange={setStated} />
        </PanelSection>
      </Panel>
    </Form>
  );
}
