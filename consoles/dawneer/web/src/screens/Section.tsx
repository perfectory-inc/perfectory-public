/** @jsxImportSource @perfectory/ui */
import { Card, Stack, Text } from "@perfectory/ui";
import type { ReactNode } from "react";

/** One titled part of a screen about one thing. */
export function Section({ title, note, children }: { title: string; note?: string; children: ReactNode }) {
  return (
    <Card gap="12">
      <Stack gap="4">
        <Text as="h2" typography="body" strong>
          {title}
        </Text>
        {note && (
          <Text typography="caption" color="tertiary">
            {note}
          </Text>
        )}
      </Stack>
      {children}
    </Card>
  );
}
