/** @jsxImportSource @perfectory/ui */
"use client";

import { formatDay } from "@perfectory/korean";
import type { ConsentTerms } from "@perfectory/platform/member";
import {
  List,
  ListRow,
  Panel,
  PanelSection,
  Stack,
  Switch,
  Text,
  TextButton,
  toast,
} from "@perfectory/ui";
import { useRead } from "@perfectory/ui/read";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { notDone } from "@/lib/api/not-done";
import { answerTerms, type MyTerms, myTermsOptions } from "@/lib/data/membership";
import { ROUTES } from "@/lib/routes";
import { ReadSections } from "../frame/read-panel";
import { TermsText } from "../gate/agree";
import { useWayOut } from "./way-out";

/** 약관마다 지금의 답. 가입의 필수 약관은 탈퇴로만 끝나고, 나머지는 언제든 켜고 꺼요. */
export function TermsPanel(): React.ReactElement {
  const t = useTranslations("me.terms");
  const wayOut = useWayOut();
  const [reading, setReading] = useState<ConsentTerms | null>(null);
  return (
    <Panel title={t("title")} {...wayOut}>
      <ReadSections read={useRead(myTermsOptions())}>
        {(terms) => <Sections terms={terms} onRead={setReading} />}
      </ReadSections>
      <TermsText of={reading} onClose={() => setReading(null)} />
    </Panel>
  );
}

function Sections({
  terms,
  onRead,
}: {
  readonly terms: readonly MyTerms[];
  readonly onRead: (version: ConsentTerms) => void;
}): React.ReactElement {
  const t = useTranslations("me.terms");
  const must = terms.filter(({ leaveOnly }) => leaveOnly);
  const free = terms.filter(({ leaveOnly }) => !leaveOnly);
  return (
    <>
      {must.length > 0 && (
        <PanelSection title={t("must")}>
          <List>
            {must.map(({ version }) => (
              <ListRow
                key={version.terms_id}
                icon="document"
                title={version.title}
                note={t("read", { day: formatDay(version.effective_from) })}
                onPress={() => onRead(version)}
              />
            ))}
          </List>
          <Text as="p" typography="caption" color="tertiary">
            {t("leaveOnly")}{" "}
            <TextButton size="caption" color="neutral" underline href={ROUTES.me.leave}>
              {t("leave")}
            </TextButton>
          </Text>
        </PanelSection>
      )}
      {free.length > 0 && (
        <PanelSection title={t("free")}>
          <Stack gap="24">
            {free.map((mine) => (
              <Free key={mine.version.terms_id} mine={mine} onRead={onRead} />
            ))}
          </Stack>
        </PanelSection>
      )}
    </>
  );
}

/** 켜고 끄는 약관 하나. 저마다 제 답을 기다려요: 하나가 남는 동안에도 다른 것을 바꿀 수 있어요. */
function Free({
  mine: { version, given },
  onRead,
}: {
  readonly mine: MyTerms;
  readonly onRead: (version: ConsentTerms) => void;
}): React.ReactElement {
  const t = useTranslations("me.terms");
  const queryClient = useQueryClient();
  const { title } = version;
  const answer = useMutation({
    mutationFn: (on: boolean) => answerTerms([{ terms_id: version.terms_id, given: on }]),
    onSuccess: (_, on) => toast(t(on ? "turnedOn" : "turnedOff", { title })),
    onSettled: () => queryClient.invalidateQueries({ queryKey: myTermsOptions().queryKey }),
  });
  return (
    <Stack gap="8">
      <Switch
        label={title}
        help={version.refusal_consequence}
        // 답이 남는 동안에는 누른 대로 보여요.
        on={answer.isPending ? answer.variables : given}
        onChange={(on) => answer.isPending || answer.mutate(on)}
      />
      {answer.isError && (
        <Text as="p" typography="body-small" color="danger" role="alert">
          {notDone(answer.error, t("saveFailed"))}
        </Text>
      )}
      <TextButton size="caption" color="neutral" underline onPress={() => onRead(version)}>
        {t("body")}
      </TextButton>
    </Stack>
  );
}
