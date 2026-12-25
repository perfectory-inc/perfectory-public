"use client";

import {
  UNSTABLE_Toast as Base,
  UNSTABLE_ToastContent as Content,
  UNSTABLE_ToastQueue as Queue,
  UNSTABLE_ToastRegion as Region,
  Text,
} from "react-aria-components/Toast";
import { Icon } from "./Icon";

const queue = new Queue<string>({ maxVisibleToasts: 1 });

/** 방금 한 일을 한 줄로 알린다: 「관심에 담았어요」. 5초 뒤 사라지니 놓치면 안 되는 것은 화면에 둔다. */
export function toast(message: string) {
  // 큐는 앞의 것을 세워 두었다가 새것이 사라지면 다시 띄운다.
  queue.clear();
  queue.add(message, { timeout: 5000 });
}

/** 알림이 뜨는 자리. 앱의 맨 바깥에 하나만 놓는다. */
export function Toasts() {
  return (
    <Region queue={queue} aria-label="알림" className="toasts">
      {({ toast: shown }) => (
        <Base toast={shown} className="toast">
          <Icon name="check" size={16} />
          <Content>
            <Text slot="title">{shown.content}</Text>
          </Content>
        </Base>
      )}
    </Region>
  );
}
