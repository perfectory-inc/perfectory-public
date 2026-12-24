import { Text, TextButton } from "@perfectory/ui";
import type { ReactNode } from "react";
import "./list-and-one.css";

/** 넓으면 목록이 남은 채 오른쪽에 고른 하나가 열리고, 좁으면 한 장씩 보인다. */
export function ListAndOne({ list, one, name, href }: { list: ReactNode; one: ReactNode; name: string; href: string }) {
  if (!one) return list;
  return (
    <div className="list-and-one">
      <div className="list-and-one__list">{list}</div>
      <div className="list-and-one__one">
        <Text typography="body-small">
          <span className="list-and-one__back">
            <TextButton href={href} back color="neutral">
              {name}
            </TextButton>
          </span>
          <span className="list-and-one__close">
            <TextButton href={href} color="neutral">
              닫기
            </TextButton>
          </span>
        </Text>
        {one}
      </div>
    </div>
  );
}
