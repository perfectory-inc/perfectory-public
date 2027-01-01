import { Button, Text, useKeepFocus } from "@perfectory/ui";
import Link from "next/link";
import { type ReactNode, useRef } from "react";
import "./frame.css";

/** 메뉴가 화면보다 길면 지금 것이 보이게 민다. `scrollIntoView` 로 밀면 첫 Tab 이 그 메뉴 다음에서 시작한다. */
const intoView = (link: HTMLAnchorElement | null) => {
  const menu = link?.parentElement;
  if (menu) menu.scrollLeft = link.offsetLeft - menu.offsetLeft - (menu.clientWidth - link.offsetWidth) / 2;
};

/** 모든 화면을 감싸는 틀: 위에 메뉴와 직원 이름, 아래에 화면. */
export function Frame({
  menu,
  who,
  onSignOut,
  children,
}: {
  menu: { href: string; label: string; current: boolean }[];
  who: string;
  onSignOut: () => void;
  children: ReactNode;
}) {
  const page = useRef<HTMLElement>(null);
  useKeepFocus();
  return (
    <>
      <button type="button" className="frame__skip" onClick={() => page.current?.focus()}>
        메뉴 건너뛰기
      </button>
      <header className="frame__bar">
        <div className="frame__row">
          <Link href="/" prefetch={false} className="frame__home">
            더니어
          </Link>
          <nav className="frame__menu" aria-label="메뉴">
            {/* Nothing is fetched ahead: each page is made on the server for its request, and every screen would ask for all of them. */}
            {menu.map(({ href, label, current }) => (
              <Link key={href} href={href} prefetch={false} aria-current={current ? "page" : undefined} ref={current ? intoView : null} className="frame__link">
                {label}
              </Link>
            ))}
          </nav>
          <div className="frame__who">
            <Text typography="body-small" color="secondary">
              {who}
            </Text>
            <Button size="s" color="neutral" variant="weak" onPress={onSignOut}>
              로그아웃
            </Button>
          </div>
        </div>
      </header>
      <main ref={page} tabIndex={-1} className="frame__body">{children}</main>
    </>
  );
}
