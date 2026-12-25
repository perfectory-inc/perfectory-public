"use client";

import type { ReactNode } from "react";
import { Button } from "react-aria-components/Button";
import { Link } from "react-aria-components/Link";
import { cls } from "../cls";

export type PressCardProps = {
  /** 누르면 무엇이 열리는지 한 줄로. 화면 읽는 기기가 읽는다. */
  label: string;
  /** 지금 옆에 열려 있다. */
  current?: boolean;
  /** 바탕과 둘레 없이 흰 판 안에 놓는 줄. */
  flat?: boolean;
  /** 흰 판 위에서 고르는 길: 둘레 선이 보인다. */
  lined?: boolean;
  /** 오른쪽 위에 따로 눌리는 단추 하나: 관심. */
  side?: ReactNode;
  /** 카드 맨 아래에 따로 눌리는 단추: 「고칠 곳 보기」. */
  foot?: ReactNode;
  /** 마우스가 올라왔는지: 지도에서 같은 것을 도드라지게 한다. */
  onHoverChange?: (over: boolean) => void;
  children: ReactNode;
} & ({ href: string } | { onPress: () => void });

/** 통째로 눌리는 카드. 주소가 있는 것을 열면 `href` 를 준다. */
export function PressCard({
  label,
  current = false,
  flat,
  lined,
  side,
  foot,
  onHoverChange,
  children,
  ...act
}: PressCardProps) {
  const hit = {
    "aria-label": label,
    ...(current ? { "aria-current": true as const } : {}),
    ...(onHoverChange ? { onHoverChange } : {}),
    className: (state: object) => `${cls("pressable")} ${cls("press-card__hit", {}, state)}`,
  };
  return (
    <div className={cls("press-card", { current, flat, lined })}>
      {"href" in act ? (
        <Link {...hit} href={act.href} />
      ) : (
        <Button {...hit} onPress={act.onPress} />
      )}
      <div className="press-card__content">{children}</div>
      {foot ? <div className="press-card__foot">{foot}</div> : null}
      {side ? <div className={cls("press-card__side", { flat })}>{side}</div> : null}
    </div>
  );
}
