"use client";

import type { ReactNode } from "react";
import { Button } from "react-aria-components/Button";
import { Link } from "react-aria-components/Link";
import { cls } from "../cls";

export type TextButtonProps = {
  /** 안 주면 둘러싼 글의 크기. */
  size?: "body-small" | "caption";
  color?: "brand" | "neutral";
  underline?: boolean;
  /** 뒤로 가는 것은 왼쪽 화살표. */
  back?: boolean;
  title?: string;
  children: ReactNode;
} & ({ href: string; newWindow?: boolean } | { onPress: () => void; disabled?: boolean });

/** 바탕 없이 글만 있는 버튼. `href` 를 주면 가는 길이다. */
export function TextButton({
  size,
  color = "brand",
  underline,
  back,
  children,
  ...act
}: TextButtonProps) {
  const className = (state: object) =>
    `${cls("pressable")} ${cls("text-button", { size, color, underline }, state)}`;
  const body = (
    <>
      {back ? <span aria-hidden="true">←</span> : null}
      {children}
    </>
  );
  if ("href" in act) {
    const { newWindow, ...link } = act;
    return (
      <Link
        {...link}
        {...(newWindow ? { target: "_blank", rel: "noreferrer" } : {})}
        className={className}
      >
        {body}
      </Link>
    );
  }
  const { disabled = false, onPress } = act;
  return (
    <Button onPress={onPress} isDisabled={disabled} className={className}>
      {body}
    </Button>
  );
}
