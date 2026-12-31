"use client";

import { type ReactNode, useEffect } from "react";
import {
  UNSTABLE_Toast as Base,
  UNSTABLE_ToastContent as Content,
  UNSTABLE_ToastQueue as Queue,
  UNSTABLE_ToastRegion as Region,
  Text,
} from "react-aria-components/Toast";
import { Icon } from "./Icon";

const queue = new Queue<{ message: ReactNode; done: boolean }>({ maxVisibleToasts: 1 });

/** 방금 한 일을 한 줄로 알린다: 「관심에 담았어요」. 5초 뒤 사라지니 놓치면 안 되는 것은 화면에 둔다.
 * 한 일이 아니면(「메모를 적어 주세요」) `done: false` 로 체크를 뺀다. 하지 못한 일은 번호를 옮겨 적을 수 있게 10초 둔다. */
export function toast(message: ReactNode, { done = true }: { done?: boolean } = {}) {
  // 큐는 앞의 것을 세워 두었다가 새것이 사라지면 다시 띄운다.
  queue.clear();
  queue.add({ message, done }, { timeout: done ? 5000 : 10_000 });
}

/** 창이 열리면 앞의 알림은 사라진다. 창의 단추 위에 남지 않는다. */
export function useNoToast(open: boolean) {
  useEffect(() => {
    if (open) queue.clear();
  }, [open]);
}

/** 알림이 뜨는 자리. 앱의 맨 바깥에 하나만 놓는다. */
export function Toasts() {
  return (
    <Region queue={queue} aria-label="알림" className="toasts">
      {({ toast: shown }) => (
        <Base toast={shown} className="toast">
          {shown.content.done && <Icon name="check" size={16} />}
          <Content>
            <Text slot="title">{shown.content.message}</Text>
          </Content>
        </Base>
      )}
    </Region>
  );
}
