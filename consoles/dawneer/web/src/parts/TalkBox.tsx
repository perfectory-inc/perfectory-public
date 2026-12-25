import { Scroll } from "@perfectory/ui";
import type { ReactNode } from "react";
import "./talk-box.css";

/** 카드 안에서 따로 구르는 대화의 자리. `rows` 는 말풍선이 아니라 줄들일 때. */
export const TalkBox = ({ rows, children }: { rows?: boolean; children: ReactNode }) => (
  <div className="talk-box">
    <Scroll>{rows ? <div className="talk-box__rows">{children}</div> : children}</Scroll>
  </div>
);
