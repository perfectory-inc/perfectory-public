import { IconButton, Stack, Text, useReturnFocus } from "@perfectory/ui";
import { useRouter } from "next/navigation";
import { type ReactNode, useLayoutEffect, useRef } from "react";
import "./list-and-one.css";

/** 넓으면 목록이 남은 채 오른쪽에 고른 하나(`One`)가 열리고, 좁으면 한 장씩 보인다. 여닫아도 목록은 하던 자리에 있다. */
export function ListAndOne({ list, one }: { list: ReactNode; one: ReactNode }) {
  return (
    <div className={one ? "list-and-one" : undefined}>
      <div className={one ? "list-and-one__list" : undefined}>{list}</div>
      {one ? <div className="list-and-one__one">{one}</div> : null}
    </div>
  );
}

/** 앞의 것을 아래까지 내려 보다가 다음 것을 열어도 처음부터 보인다. */
const intoView = (head: HTMLDivElement | null) => head?.scrollIntoView({ block: "nearest" });

/** 목록에서 고른 하나. 목록이 옆에 있으면 오른쪽 끝의 X 로 닫고, 없으면 왼쪽의 화살표로 돌아간다.
 * 열면 초점이 제목으로 와서 남은 목록을 다 지나지 않고, 닫으면 고른 줄로 돌아간다. */
export function One({ title, href, children }: { title: string | undefined; href: string; children: ReactNode }) {
  const router = useRouter();
  const box = useRef<HTMLElement>(null);
  const name = useRef<HTMLDivElement>(null);
  useReturnFocus(true, box);
  useLayoutEffect(() => {
    // 주소로 바로 열었으면 쪽의 처음에서 시작한다.
    if (document.activeElement !== document.body) name.current?.focus({ preventScroll: true });
  }, []);
  const leave = () => {
    router.push(href);
  };
  return (
    <section ref={box}>
      <div className="one__head" ref={intoView}>
        <span className="one__back">
          <IconButton icon="back" label="목록으로" onPress={leave} />
        </span>
        <div ref={name} tabIndex={-1} aria-live="polite" className="one__title">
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
