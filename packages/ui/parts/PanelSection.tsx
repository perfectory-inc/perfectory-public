import type { ReactNode } from "react";
import { cls } from "../cls";
import { Asset, type AssetProps } from "./Asset";
import { Text } from "./Text";

export type PanelSectionProps = { id?: string; children?: ReactNode } & (
  | {
      title?: string;
      /** 제목 오른쪽 끝의 짧은 글이나 단추. */
      side?: ReactNode;
      look?: never;
    }
  | {
      /** 이 판이 묻거나 알리는 것 하나. 제목이 크고, 아래의 칸들과 넉넉히 떨어진다. */
      look: "question";
      title: string;
      description?: ReactNode;
      asset?: AssetProps;
    }
);

/** 판의 흰 몸통을 나누는 묶음. 앞 묶음과는 회색 띠로 갈린다. */
export function PanelSection(props: PanelSectionProps) {
  const { id, title, children } = props;
  if (props.look) {
    const { asset, description } = props;
    return (
      <section id={id} className={cls("panel-section", { look: "question" })}>
        {asset ? <Asset {...asset} /> : null}
        <div className="panel-section__question">
          <Text as="h3" typography="title">
            {title}
          </Text>
          {description ? (
            <Text as="p" typography="body-small" color="tertiary">
              {description}
            </Text>
          ) : null}
        </div>
        {children}
      </section>
    );
  }
  return (
    <section id={id} className="panel-section">
      {title ? (
        <div className="panel-section__head">
          <h3 className="panel-section__title">{title}</h3>
          {props.side}
        </div>
      ) : null}
      {children}
    </section>
  );
}
