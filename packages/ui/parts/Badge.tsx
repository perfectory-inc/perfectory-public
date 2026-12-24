import type { ReactNode } from "react";
import { cls } from "../cls";

export type BadgeColor = "grey" | "blue" | "green" | "red" | "yellow";

/** 짧은 꼬리표. 색만으로 뜻을 전하지 않는다: 글이 먼저다. */
export function Badge({
  color = "grey",
  title,
  children,
}: {
  color?: BadgeColor;
  title?: string;
  children: ReactNode;
}) {
  return (
    <span className={cls("badge", { color })} title={title}>
      {children}
    </span>
  );
}
