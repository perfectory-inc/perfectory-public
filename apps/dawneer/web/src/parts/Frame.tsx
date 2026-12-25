import { Button, Text } from "@perfectory/ui";
import type { ReactNode } from "react";
import "./frame.css";

/** 메뉴가 화면보다 길면 지금 것이 보이게 민다. */
const intoView = (link: HTMLAnchorElement | null) => link?.scrollIntoView({ block: "nearest", inline: "center" });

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
  return (
    <>
      <header className="frame__bar">
        <div className="frame__row">
          <a href="#/" className="frame__home">
            더니어
          </a>
          <nav className="frame__menu" aria-label="메뉴">
            {menu.map(({ href, label, current }) => (
              <a key={href} href={href} aria-current={current ? "page" : undefined} ref={current ? intoView : null} className="frame__link">
                {label}
              </a>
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
      <main className="frame__body">{children}</main>
    </>
  );
}
