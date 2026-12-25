"use client";

import type { ReactNode } from "react";
import { Button } from "react-aria-components/Button";
import { Disclosure, DisclosurePanel } from "react-aria-components/Disclosure";
import { Heading } from "react-aria-components/Heading";
import { cls } from "../cls";
import { Icon } from "./Icon";
import { Text } from "./Text";

export type AccordionProps = {
  items: {
    id: string;
    title: string;
    /** 접혀 있을 때 보이는 요점 한 줄. */
    summary: string;
    children: ReactNode;
    /** 처음부터 펼쳐 둔다. */
    open?: boolean;
  }[];
  /** 둘러싼 제목 바로 아래의 단계. */
  level?: 3 | 4;
};

/** 접힌 줄들. 제목과 요점이 보이고, 누르면 그 아래로 펼쳐진다. 여럿을 함께 펼칠 수 있다. */
export function Accordion({ items, level = 4 }: AccordionProps) {
  return (
    <div>
      {items.map(({ id, title, summary, children, open = false }, at) => (
        <Disclosure
          key={id}
          defaultExpanded={open}
          className={cls("accordion__item", { last: at === items.length - 1 })}
        >
          {({ isExpanded }) => (
            <>
              <Heading level={level} className="accordion__heading">
                <Button
                  slot="trigger"
                  className={(state) =>
                    `${cls("pressable", { size: "wide" })} ${cls("accordion__head", {}, state)}`
                  }
                >
                  <span className="accordion__words">
                    <Text typography="body-small" strong>
                      {title}
                    </Text>
                    <Text typography="caption" color="tertiary">
                      {summary}
                    </Text>
                  </span>
                  <span className={cls("accordion__mark", { open: isExpanded })}>
                    <Icon name="down" size={16} />
                  </span>
                </Button>
              </Heading>
              <DisclosurePanel className="accordion__panel">
                <div className="accordion__body">{children}</div>
              </DisclosurePanel>
            </>
          )}
        </Disclosure>
      ))}
    </div>
  );
}
