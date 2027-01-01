import { Stack, Text, TextButton } from "@perfectory/ui";
import type { ReactNode } from "react";

/** 화면 하나: 돌아갈 곳, 제목과 그 상태, 설명, 옆에 둘 것, 그 아래의 내용. */
export function Screen({
  back,
  title,
  state,
  note,
  beside,
  children,
}: {
  back?: { href: string; label: string };
  title?: ReactNode;
  state?: ReactNode;
  note?: ReactNode;
  beside?: ReactNode;
  children: ReactNode;
}) {
  return (
    <Stack as="section" gap="16">
      {back && (
        <Text as={title ? "p" : "h1"} typography="body-small">
          <TextButton href={back.href} back color="neutral">
            {back.label}
          </TextButton>
        </Text>
      )}
      {title && (
        <Stack row between align="end" gap="16" wrap>
          <Stack gap="4">
            <Stack row wrap gap="8" align="center">
              <Text as="h1" typography="title">
                {title}
              </Text>
              {state}
            </Stack>
            {note && (
              <Text as="p" typography="body-small" color="tertiary">
                {note}
              </Text>
            )}
          </Stack>
          {beside}
        </Stack>
      )}
      {children}
    </Stack>
  );
}
