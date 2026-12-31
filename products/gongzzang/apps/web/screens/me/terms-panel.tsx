/** @jsxImportSource @perfectory/ui */
"use client";

import type { ConsentTerms } from "@perfectory/platform/member";
import {
  Button,
  List,
  ListRow,
  Panel,
  PanelSection,
  Result,
  Skeleton,
  Stack,
  Switch,
  Text,
  TextButton,
  toast,
} from "@perfectory/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { formatDay } from "@/lib/data/business";
import { answerTerms, type MyTerms, myTermsOptions } from "@/lib/data/membership";
import meWords from "@/lib/i18n/messages/me.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { ROUTES } from "@/lib/routes";
import { TermsText } from "../gate/agree";
import { useWayOut } from "./way-out";

const useTranslations = translationsFrom(meWords);

/** 약관마다 지금의 답. 가입의 필수 약관은 탈퇴로만 끝나고, 나머지는 언제든 켜고 꺼요. */
export function TermsPanel(): React.ReactElement {
  const t = useTranslations("me.terms");
  const wayOut = useWayOut();
  const queryClient = useQueryClient();
  const [reading, setReading] = useState<ConsentTerms | null>(null);
  const terms = useQuery(myTermsOptions());
  const answer = useMutation({
    mutationFn: ({ version, given }: Pick<MyTerms, "version" | "given">) =>
      answerTerms([{ terms_id: version.terms_id, given }]),
    onSuccess: (_, { version, given }) =>
      toast(t(given ? "turnedOn" : "turnedOff", { title: version.title })),
    onSettled: () => queryClient.invalidateQueries({ queryKey: myTermsOptions().queryKey }),
  });
  /** 답이 남는 동안에는 누른 대로 보여요. */
  const given = (mine: MyTerms) =>
    answer.isPending && answer.variables.version.terms_id === mine.version.terms_id
      ? answer.variables.given
      : mine.given;
  const must = terms.data?.filter(({ leaveOnly }) => leaveOnly) ?? [];
  const free = terms.data?.filter(({ leaveOnly }) => !leaveOnly) ?? [];
  return (
    <Panel title={t("title")} {...wayOut}>
      {terms.isPending && (
        <PanelSection>
          <Skeleton size="block" />
        </PanelSection>
      )}
      {terms.isLoadingError && (
        <PanelSection>
          <Result
            failed
            title={t("loadFailed")}
            action={
              <Button
                size="s"
                color="neutral"
                variant="weak"
                loading={terms.isFetching}
                onPress={() => void terms.refetch()}
              >
                {t("reload")}
              </Button>
            }
          />
        </PanelSection>
      )}
      {must.length > 0 && (
        <PanelSection title={t("must")}>
          <List>
            {must.map(({ version }) => (
              <ListRow
                key={version.terms_id}
                icon="document"
                title={version.title}
                note={t("read", { day: formatDay(version.effective_from) })}
                onPress={() => setReading(version)}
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
              <Stack key={mine.version.terms_id} gap="8">
                <Switch
                  label={mine.version.title}
                  help={mine.version.refusal_consequence}
                  on={given(mine)}
                  onChange={(on) =>
                    answer.isPending || answer.mutate({ version: mine.version, given: on })
                  }
                />
                <TextButton
                  size="caption"
                  color="neutral"
                  underline
                  onPress={() => setReading(mine.version)}
                >
                  {t("body")}
                </TextButton>
              </Stack>
            ))}
            {answer.isError && (
              <Text as="p" typography="body-small" color="danger" role="alert">
                {t("saveFailed")}
              </Text>
            )}
          </Stack>
        </PanelSection>
      )}
      <TermsText of={reading} onClose={() => setReading(null)} />
    </Panel>
  );
}
