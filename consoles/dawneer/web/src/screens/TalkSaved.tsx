/** @jsxImportSource @perfectory/ui */
import { Button, Dialog, List, ListRow, type MenuProps, MultilineTextField, Result, Stack, Text, TextButton } from "@perfectory/ui";
import { TALK_LIMITS } from "@perfectory/ui/talk";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { type ReactNode, useState } from "react";

import { talkRefusal, talkUnread } from "../lib/talk";
import { staffChangeSavedReplies } from "@perfectory/platform/member";
import { staffSavedRepliesOptions } from "@perfectory/platform/member/query";
import { useRead } from "@perfectory/ui/read";
import { readNow } from "../lib/asks";
import { Shown } from "../parts/Shown";

/** What the asker often writes: the menu item that opens the list, and the window to pick from it or change it whole. */
export function useSaved(
  onPick: (text: string) => void,
): { more: NonNullable<MenuProps["items"]>; dialog: ReactNode } {
  const queries = useQueryClient();
  const [open, setOpen] = useState(false);
  /** The list as it is being changed; kept when the window closes. */
  const [draft, setDraft] = useState<string[]>();
  const asked = staffSavedRepliesOptions();
  const read = useRead(open ? asked : null);
  const save = useMutation({
    mutationFn: async (texts: string[]) => (await staffChangeSavedReplies({ body: { texts } })).data,
    onSuccess: (now) => {
      queries.setQueryData(asked.queryKey, now);
      setDraft(undefined);
    },
  });
  const texts = readNow(read)?.texts;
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
                  maxLength={TALK_LIMITS.reply}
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
              {draft.length < TALK_LIMITS.replies && (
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
        ) : (
          <Shown read={read} waiting="자주 쓰는 말을 불러오는 중" lost={{ title: "자주 쓰는 말을 불러오지 못했습니다", why: talkUnread }}>
            {() =>
              !texts?.length ? (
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
              )
            }
          </Shown>
        )}
      </Dialog>
    ),
  };
}
