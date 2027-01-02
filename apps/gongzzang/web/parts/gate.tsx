import type { ReactNode } from "react";

/** 지도 없이 혼자 서는 화면. 이름을 누르면 첫 화면으로 가요. */
export function Gate({
  brand,
  home,
  wide = false,
  foot,
  children,
}: {
  brand: string;
  home: string;
  /** 읽는 글의 폭. */
  wide?: boolean;
  foot: ReactNode;
  children: ReactNode;
}): React.ReactElement {
  return (
    <div className="gate">
      {/* 오류 화면에서도 쓰니 통째로 새로 열어요. */}
      <header>
        <a href={home} className="gate__brand">
          {brand}
        </a>
      </header>
      <main className={wide ? "gate__card gate__card--wide" : "gate__card"}>{children}</main>
      <div className="gate__foot">{foot}</div>
    </div>
  );
}
