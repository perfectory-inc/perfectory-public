import { cls } from "../cls";
import { Icon, type IconName } from "./Icon";

export type AssetProps = {
  icon: IconName;
  /** 잘된 일은 파랑, 고칠 일은 빨강, 기다릴 일은 회색. */
  color?: "blue" | "red" | "grey";
};

/** 동그란 바탕의 그림. 일이 어떻게 됐는지 글보다 먼저 보인다. */
export function Asset({ icon, color = "blue" }: AssetProps) {
  return (
    <span className={cls("asset", { color })}>
      <Icon name={icon} size={24} />
    </span>
  );
}
