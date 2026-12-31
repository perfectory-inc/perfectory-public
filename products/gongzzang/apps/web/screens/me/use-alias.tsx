/** @jsxImportSource @perfectory/ui */
"use client";

import type { Alias } from "@perfectory/platform/member";
import {
  changeAliasMutation,
  myAliasOptions,
  myAliasQueryKey,
} from "@perfectory/platform/member/query";
import {
  Button,
  Form,
  ListRow,
  type PanelProps,
  Stack,
  Text,
  TextField,
  toast,
} from "@perfectory/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import meWords from "@/lib/i18n/messages/me.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { useRefusal } from "@/lib/members/use-refusal";
import { useMembership } from "../frame/member";

const useTranslations = translationsFrom(meWords);

/** 회원 서비스가 받는 가장 긴 별명. */
const ALIAS_MAX = 20;

/**
 * 대화에서 상대에게 보이는 별명 한 줄과, 바꾸는 물음. 인증한 사업자의 사람은 모두 그 사업자의 별명 하나로 보여요.
 * `whose` 의 별명이 아니면 줄이 없어요.
 */
export function useAlias(
  whose: "mine" | "business",
  shown: boolean,
): { readonly row: React.ReactNode; readonly ask: PanelProps["ask"] } {
  const t = useTranslations("me.alias");
  const suspended = useMembership()?.state === "suspended";
  const [asking, setAsking] = useState(false);
  const { data } = useQuery({ ...myAliasOptions(), enabled: shown });
  if (!shown || !data || data.of_business !== (whose === "business")) {
    return { row: null, ask: undefined };
  }
  return {
    row: (
      <ListRow
        icon="chat"
        title={t(`title.${whose}`)}
        note={data.name ?? t("none")}
        {...(!suspended && { onPress: () => setAsking(true) })}
      />
    ),
    ask: asking
      ? {
          title: t(`ask.${whose}`),
          description: t("ask.what"),
          onClose: () => setAsking(false),
          children: <Change now={data} onDone={() => setAsking(false)} />,
        }
      : undefined,
  };
}

function Change({ now, onDone }: { readonly now: Alias; readonly onDone: () => void }) {
  const t = useTranslations("me.alias");
  const client = useQueryClient();
  const refusal = useRefusal();
  const [name, setName] = useState(now.name ?? "");
  const change = useMutation({
    ...changeAliasMutation(),
    onSuccess: (alias) => {
      client.setQueryData(myAliasQueryKey(), alias);
      toast(t("done"));
      onDone();
    },
  });
  return (
    <Form onSubmit={() => name.trim() && change.mutate({ body: { name: name.trim() } })}>
      <Stack gap="16">
        <TextField
          label={t("label")}
          help={t("help")}
          value={name}
          onChange={setName}
          maxLength={ALIAS_MAX}
          required
          size="l"
        />
        {change.isError && (
          <Text as="p" typography="body-small" color="danger" role="alert">
            {refusal(change.error, t("failed"))}
          </Text>
        )}
        <Button block size="l" type="submit" loading={change.isPending}>
          {t("save")}
        </Button>
      </Stack>
    </Form>
  );
}
