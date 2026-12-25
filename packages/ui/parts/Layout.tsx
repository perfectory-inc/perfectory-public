import type { ReactNode } from "react";
import { cls } from "../cls";

type Gap = "4" | "8" | "12" | "16" | "24" | "32";
type Tag = "div" | "section" | "article" | "header" | "ul" | "li";

export type StackProps = {
  gap?: Gap;
  /** 옆으로 놓는다. */
  row?: boolean;
  wrap?: boolean;
  align?: "start" | "center" | "end";
  /** 양 끝으로 벌린다. */
  between?: boolean;
  /** 옆으로 놓인 가운데 남은 폭을 다 쓴다: 사진이나 배지 옆의 글. */
  grow?: boolean;
  /** 화면을 내려도 위에 붙어 있는다. */
  sticky?: boolean;
  as?: Tag;
  children: ReactNode;
};

/** 위에서 아래로, `row` 면 왼쪽에서 오른쪽으로 놓는다. */
export function Stack({
  gap,
  row,
  wrap,
  align,
  between,
  grow,
  sticky,
  as: Tag = "div",
  children,
}: StackProps) {
  return (
    <Tag className={cls("stack", { gap, row, wrap, align, between, grow, sticky })}>{children}</Tag>
  );
}

/** 칸 하나가 `min` 보다 좁아지면 아래로 내려간다. */
export function Grid({ min, children }: { min: "240" | "480"; children: ReactNode }) {
  return <div className={cls("auto-grid", { min })}>{children}</div>;
}

/** 흰 바탕의 묶음. */
export function Card({
  gap = "12",
  as: Tag = "section",
  children,
}: {
  gap?: Gap;
  as?: Tag;
  children: ReactNode;
}) {
  return <Tag className={`${cls("card")} ${cls("stack", { gap })}`}>{children}</Tag>;
}
