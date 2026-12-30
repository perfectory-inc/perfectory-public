/** @jsxImportSource @perfectory/ui */
import { Button, Dialog, List, ListRow, type MenuProps, MultilineTextField, Result, Stack, Text, TextButton } from "@perfectory/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { type ReactNode, useState } from "react";

import type { DawneerClient } from "../api/client";
import { talkRefusal, talkUnread } from "../lib/talk";
import { Failed } from "../parts/Failed";

/** The most the member service keeps for one person, and the longest of them. */
const MOST = 20;
const LONGEST = 1000;

/** What the asker often writes: the menu item that opens the list, and the window to pick from it or change it whole. */
export function useSaved(
  client: DawneerClient,
  onPick: (text: string) => void,
): { more: NonNullable<MenuProps["items"]>; dialog: ReactNode } {
  const queries = useQueryClient();
  const [open, setOpen] = useState(false);
  /** The list as it is being changed; kept when the window closes. */
  const [draft, setDraft] = useState<string[]>();
  const key = ["saved-replies"];
  const saved = useQuery({ queryKey: key, queryFn: () => client.savedReplies(), enabled: open });
  const save = useMutation({
    mutationFn: (texts: string[]) => client.changeSavedReplies(texts),
    onSuccess: (now) => {
      queries.setQueryData(key, now);
      setDraft(undefined);
    },
  });
  const texts = saved.data?.texts;
  const onClose = () => setOpen(false);

  const footer = draft ? (
    <Button block size="l" loading={save.isPending} onPress={() => save.mutate(draft.map((text) => text.trim()).filter(Boolean))}>
      저장
    </Button>
  ) : (
    texts && (
      <Button block size="l" color="neutral" variant="weak" onPress={() => setDraft(texts.length > 0 ? texts : [""])}>
        {texts.length > 0 ? "고치기" : "적기"}
      </Button>
    )
  );
  return {
    more: [{ label: "자주 쓰는 말", icon: "document", onPress: () => setOpen(true) }],
    dialog: (
      <Dialog open={open} onClose={onClose} title={draft ? "자주 쓰는 말 고치기" : "자주 쓰는 말"} footer={footer}>
        {draft ? (
          <Stack gap="16">
            <Text as="p" typography="body-small" color="tertiary">
              회원의 이름이나 전화번호는 적지 마세요. 회원이 탈퇴해도 여기 적은 것은 지워지지 않습니다.
            </Text>
            {draft.map((text, at) => (
              <Stack key={at} gap="4">
                <MultilineTextField
                  label={`${at + 1}번째 말`}
                  value={text}
                  maxLength={LONGEST}
                  onChange={(to) => setDraft(draft.with(at, to))}
                />
                <Text typography="body-small">
                  <TextButton color="neutral" onPress={() => setDraft(draft.toSpliced(at, 1))}>
                    {`${at + 1}번째 말 빼기`}
                  </TextButton>
                </Text>
              </Stack>
            ))}
            <Stack row wrap gap="8">
              {draft.length < MOST && (
                <Button size="s" color="neutral" variant="weak" onPress={() => setDraft([...draft, ""])}>
                  하나 더 적기
                </Button>
              )}
              <Button size="s" color="neutral" variant="weak" onPress={() => setDraft(undefined)}>
                고치지 않기
              </Button>
            </Stack>
            {save.isError && (
              <Text role="alert" typography="body-small" color="danger">
                {talkRefusal(save.error)}
              </Text>
            )}
          </Stack>
        ) : saved.isError && !texts ? (
          <Failed title="자주 쓰는 말을 불러오지 못했습니다" why={talkUnread(saved.error)} query={saved} />
        ) : !texts ? (
          <Result title="불러오는 중입니다" />
        ) : texts.length === 0 ? (
          <Result title="적어 둔 말이 없습니다" />
        ) : (
          <Stack gap="8">
            <Text as="p" typography="body-small" color="tertiary">
              고르면 글 칸에 들어갑니다. 바로 보내지 않습니다. 이 목록은 나만 봅니다.
            </Text>
            <List>
              {texts.map((text, at) => (
                <ListRow
                  key={at}
                  title={text}
                  side="넣기"
                  onPress={() => {
                    onPick(text);
                    onClose();
                  }}
                />
              ))}
            </List>
          </Stack>
        )}
      </Dialog>
    ),
  };
}
