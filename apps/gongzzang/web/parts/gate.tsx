import type { ReactNode } from "react";

/** 지도 없이 혼자 서는 화면. 이름을 누르면 첫 화면으로 가요. */
export function Gate({
  brand,
  home,
  children,
}: {
  brand: string;
  home: string;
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
      <main className="gate__card">{children}</main>
    </div>
  );
}
