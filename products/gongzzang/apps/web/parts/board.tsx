import type { ReactNode } from "react";

/** 지도 위에 판을 놓는 화면. 지도는 판의 뒤에 있어요. */
export function Board({
  behind,
  children,
}: {
  behind?: ReactNode;
  children: ReactNode;
}): React.ReactElement {
  return (
    <main className="board">
      <div className="board__behind">{behind}</div>
      {children}
    </main>
  );
}

/** 판 하나의 자리. 둘째 판은 첫째 판 옆에 서고, 휴대폰에서는 첫째 판을 덮어요(`covered`: 굴린 자리는 남아요). */
export function Slot({
  second = false,
  covered = false,
  children,
}: {
  second?: boolean;
  covered?: boolean;
  children: ReactNode;
}): React.ReactElement {
  const place = second ? " board__slot--at-second" : "";
  return (
    <div className={`board__slot${place}${covered ? " board__slot--covered" : ""}`}>{children}</div>
  );
}
