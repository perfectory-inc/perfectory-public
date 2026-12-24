import type { ReactNode } from "react";
import { cls } from "../cls";
import type { BadgeColor } from "./Badge";
import { Icon, type IconName } from "./Icon";
import { Text } from "./Text";

export type AlertProps = {
  /** 회색은 안내, 파랑은 알려 줄 것, 노랑은 조심할 것, 빨강은 고칠 것. */
  color?: Exclude<BadgeColor, "green">;
  icon?: IconName;
  title?: string;
  children: ReactNode;
};

/** 화면 안에 늘 놓여 있는 한마디. */
export function Alert({ color = "grey", icon, title, children }: AlertProps) {
  return (
    <div className={cls("alert", { color })}>
      {icon ? <Icon name={icon} /> : null}
      <div className="alert__words">
        {title ? (
          <Text as="p" typography="body-small" strong>
            {title}
          </Text>
        ) : null}
        <Text as="p" typography="body-small" color={title ? "secondary" : "primary"}>
          {children}
        </Text>
      </div>
    </div>
  );
}
