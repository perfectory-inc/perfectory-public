import type { ReactNode } from "react";
import { cls } from "../cls";
import type { FgName, TextName } from "../generated/names";

export type TextProps = {
  /** 글자 역할. 안 주면 둘러싼 글을 따른다. */
  typography?: TextName;
  color?: Exclude<FgName, "disabled" | "inverse">;
  strong?: boolean;
  nowrap?: boolean;
  /** 한 줄에 다 못 들어가면 끝을 줄인다. */
  oneLine?: boolean;
  /** 사람이 적은 긴 글: 줄바꿈을 그대로 둔다. */
  lines?: boolean;
  as?: "span" | "p" | "h1" | "h2" | "h3" | "strong" | "time";
  id?: string;
  title?: string;
  /** 나타난 것을 화면 읽는 기기가 바로 알려야 하는 글: 실패는 `alert`, 진행은 `status`. */
  role?: "alert" | "status";
  children: ReactNode;
};

export function Text({
  typography,
  color,
  strong,
  nowrap,
  oneLine,
  lines,
  as: Tag = "span",
  children,
  ...rest
}: TextProps) {
  return (
    <Tag
      {...rest}
      className={cls("text", { typography, color, strong, nowrap, "one-line": oneLine, lines })}
    >
      {children}
    </Tag>
  );
}
