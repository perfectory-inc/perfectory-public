import { IconButton, Stack, Text } from "@perfectory/ui";
import type { ReactNode } from "react";
import "./list-and-one.css";

/** 넓으면 목록이 남은 채 오른쪽에 고른 하나(`One`)가 열리고, 좁으면 한 장씩 보인다. */
export function ListAndOne({ list, one }: { list: ReactNode; one: ReactNode }) {
  if (!one) return list;
  return (
    <div className="list-and-one">
      <div className="list-and-one__list">{list}</div>
      <div className="list-and-one__one">{one}</div>
    </div>
  );
}

/** 목록에서 고른 하나. 목록이 옆에 있으면 오른쪽 끝의 X 로 닫고, 없으면 왼쪽의 화살표로 돌아간다. */
export function One({ title, href, children }: { title: string | undefined; href: string; children: ReactNode }) {
  const leave = () => {
    window.location.hash = href;
  };
  return (
    <section>
      <div className="one__head">
        <span className="one__back">
          <IconButton icon="back" label="목록으로" onPress={leave} />
        </span>
        <div className="one__title">
          <Text as="h1" typography="title-small">
            {title}
          </Text>
        </div>
        <span className="one__close">
          <IconButton icon="close" label="닫기" onPress={leave} />
        </span>
      </div>
      <Stack gap="16">{children}</Stack>
    </section>
  );
}
