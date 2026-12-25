import type { ReactNode } from "react";
import { Text } from "./Text";

export type DividerProps =
  | {
      /** 가로선 가운데의 낱말: 「또는 이메일로」. */
      children: string;
      items?: never;
    }
  | {
      /** 짧은 사실들. 사이마다 세로선이 있고, 빈 자리는 선도 없다. */
      items: ReactNode[];
      children?: never;
    };

/** 글과 글을 가르는 가는 선. `items` 의 글자는 둘러싼 글을 따른다. */
export function Divider({ children, items }: DividerProps) {
  if (items) {
    return (
      <span className="divided">
        <span className="divided__in">
          {items.filter(Boolean).map((item, at) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: 글뿐이고 순서가 곧 자리다.
            <span key={at} className="divided__item">
              <span className="divided__line" />
              {item}
            </span>
          ))}
        </span>
      </span>
    );
  }
  return (
    <div className="divider">
      <span className="divider__line" />
      <Text typography="caption" color="tertiary">
        {children}
      </Text>
      <span className="divider__line" />
    </div>
  );
}
