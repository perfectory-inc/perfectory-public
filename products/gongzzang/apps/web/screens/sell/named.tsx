/** @jsxImportSource @perfectory/ui */
"use client";

import { Stack, Text } from "@perfectory/ui";
import type { ReactNode } from "react";

/** 이름 아래의 칸들. */
export const Named = ({
  name,
  children,
}: {
  readonly name: string;
  readonly children: ReactNode;
}): React.ReactElement => (
  <Stack gap="8">
    <Text typography="body-small" strong>
      {name}
    </Text>
    {children}
  </Stack>
);
