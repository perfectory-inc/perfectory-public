import { type RefObject, useEffect, useLayoutEffect, useRef } from "react";

/** 닫힌 것이 쥐고 있던 초점이 갈 곳을 기다린다. 같은 때에 열린 판이 있으면 그 판이 받는다. */
let left = false;

/** 닫아서 초점이 갈 곳을 잃으면, 연 것으로 돌아간다. */
export function useReturnFocus(open: boolean, box: RefObject<HTMLElement | null>) {
  useLayoutEffect(() => {
    const part = box.current;
    if (!open || !part) return;
    const opener = document.activeElement;
    return () => {
      const now = document.activeElement;
      const held = part.contains(now);
      if (!held && now !== document.body) return;
      left = held;
      // React 는 화면을 바꾸고 나서 초점을 바꾸기 전 자리로 되돌린다. 그다음에 옮긴다.
      queueMicrotask(() => {
        const taken = held && !left;
        left = false;
        if (!taken && opener instanceof HTMLElement) opener.focus({ preventScroll: true });
      });
    };
  }, [open, box]);
}

/**
 * 판이 다음 것을 묻거나, 초점을 쥔 판이 이 판으로 바뀌면 초점을 새 물음(없으면 판의 이름)으로 옮긴다. 두면 「다음」에 남거나
 * 사라져 새 칸까지 화면을 한 바퀴 돌아야 하고, 화면 읽는 기기는 바뀐 것을 말하지 않는다. 물음 안의 칸을 쓰고 있으면 두고, 판을
 * 처음 열 때도 옮기지 않는다.
 */
export function useNextQuestion(open: boolean, box: RefObject<HTMLElement | null>) {
  const asked = useRef<string>(undefined);
  useLayoutEffect(() => {
    if (!open || !left) return;
    left = false;
    focusOn(questionOf(box.current) ?? box.current?.querySelector("h2"));
  }, [open, box]);
  useEffect(() => {
    const question = questionOf(box.current);
    const before = asked.current;
    asked.current = question?.textContent ?? undefined;
    if (!question || before === undefined || before === asked.current) return;
    const now = document.activeElement;
    const answering = question.closest(".panel-section")?.contains(now);
    if (answering || !(now === document.body || box.current?.contains(now))) return;
    focusOn(question);
  });
}

const questionOf = (panel: HTMLElement | null) =>
  panel?.querySelector<HTMLElement>(".panel-section__question h3");

function focusOn(words: HTMLElement | null | undefined) {
  if (!words) return;
  words.tabIndex = -1;
  words.focus();
}
