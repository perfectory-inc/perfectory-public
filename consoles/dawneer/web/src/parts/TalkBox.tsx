import { Scroll } from "@perfectory/ui";
import type { ReactNode } from "react";
import "./talk-box.css";

/** 카드 안에서 따로 구르는 대화의 자리. */
export const TalkBox = ({ children }: { children: ReactNode }) => (
  <div className="talk-box">
    <Scroll>{children}</Scroll>
  </div>
);
