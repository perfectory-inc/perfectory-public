/** @jsxImportSource @perfectory/ui */
"use client";

import type { ConversationMessage } from "@perfectory/platform/member";
import {
  Button,
  List,
  ListRow,
  Panel,
  PanelSection,
  Result,
  SearchField,
  Skeleton,
  Stack,
  Text,
} from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { foundQuery } from "@/lib/data/talks";
import talksTalkWords from "@/lib/i18n/messages/talks-talk.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { useLastWhen } from "./who";

const useTranslations = translationsFrom(talksTalkWords);

/** 긴 글은 찾은 말의 둘레만. */
function around(text: string, q: string): string {
  const at = Math.max(0, text.toLowerCase().indexOf(q.toLowerCase()) - 20);
  const part = text.slice(at, at + 80);
  return `${at > 0 ? "…" : ""}${part}${at + 80 < text.length ? "…" : ""}`;
}

/** 대화 하나에서 말로 글을 찾아요. 고르면 그 글이 있는 자리로 가요. */
export function FindIn({
  id,
  name,
  onBack,
  onGo,
  going,
  ...way
}: {
  readonly id: string;
  /** 상대. */
  readonly name: string;
  readonly onBack: () => void;
  readonly onClose?: () => void;
  readonly onGo: (number: number) => void;
  /** 고른 글까지 지난 글을 읽는 중이에요. */
  readonly going: boolean;
}): React.ReactElement {
  const t = useTranslations("talks");
  const whenOf = useLastWhen();
  const [q, setQ] = useState("");
  const read = useQuery({ ...foundQuery(id, q), enabled: q !== "" });
  const found = read.data?.messages ?? [];
  const row = (said: ConversationMessage) => (
    <ListRow
      key={said.number}
      title={around(said.text, q)}
      note={said.author?.name ?? (said.mine ? t("me") : name)}
      side={whenOf(said.sent_at, read.dataUpdatedAt)}
      onPress={() => going || onGo(said.number)}
    />
  );
  return (
    <Panel title={t("findIn.title")} onBack={onBack} {...way}>
      <PanelSection>
        <Stack gap="16">
          <SearchField wide label={t("findIn.label")} value={q} onSearch={setQ} />
          {(going || (q !== "" && read.isPending)) && <Skeleton size="block" />}
          {read.isError && (
            <Result
              failed
              title={t("findIn.failed")}
              action={
                <Button size="s" color="neutral" variant="weak" onPress={() => void read.refetch()}>
                  {t("findIn.again")}
                </Button>
              }
            />
          )}
          {read.data && found.length === 0 && (
            <Result title={t("findIn.none")} description={t("findIn.noneWhat")} />
          )}
          {!going && found.length > 0 && <List>{found.map(row)}</List>}
          {!going && read.data?.more && (
            <Text as="p" typography="caption" color="tertiary">
              {t("findIn.more", { count: found.length })}
            </Text>
          )}
        </Stack>
      </PanelSection>
    </Panel>
  );
}
