import { LostReads } from "@perfectory/ui/read";
import type { ReactNode, Ref } from "react";

/**
 * 지도 위에 판을 놓는 화면. 지도는 판의 뒤에 있어요. `opened` 는 주소가 연 판이에요: 첫째 판 옆(첫째 판이 없으면 그
 * 자리)에 서고, 그 자리에 있던 판은 가려져 있다가 닫으면 굴린 자리 그대로 다시 보여요.
 */
export function Board({
  ground,
  behind,
  opened,
  children,
}: {
  /** 지도가 서는 자리예요. 지도가 오기 전에도 그 크기예요. */
  ground?: Ref<HTMLDivElement>;
  behind?: ReactNode;
  opened?: ReactNode;
  children?: ReactNode;
}): React.ReactElement {
  return (
    <main className={`board${opened ? " board--opened" : ""}`}>
      <div ref={ground} className="board__behind">
        {behind}
      </div>
      {children}
      {opened && (
        <div
          className={`board__slot board__slot--opened${children ? " board__slot--at-second" : ""}`}
        >
          <LostReads>{opened}</LostReads>
        </div>
      )}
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
    <div className={`board__slot${place}${covered ? " board__slot--covered" : ""}`}>
      <LostReads>{children}</LostReads>
    </div>
  );
}
