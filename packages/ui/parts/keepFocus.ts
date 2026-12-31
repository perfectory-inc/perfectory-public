import { useEffect } from "react";

/** 사라졌거나 못 누르게 됐다. */
const gone = (part: Element) => !part.isConnected || part.matches(":disabled");

/** 그것과 그 바깥의 것들, 몸통 바로 아래까지. */
function pathOf(part: Element): Element[] {
  const { parentElement: outer } = part;
  return !outer || outer === document.body ? [part] : [part, ...pathOf(outer)];
}

/**
 * 초점을 쥔 것이 사라지거나 못 누르게 되면, 있던 자리에서 남아 있는 가장 가까운 바깥이 초점을 받는다. 두면 초점이 몸통으로
 * 떨어져 자판만 쓰는 사람은 화면의 처음부터 다시 지난다. 창을 연 단추가 창이 닫히기 전에 사라졌거나, 다른 쪽으로 가서 앞의 쪽이
 * 통째로 바뀐 때도 같다. 앱의 틀에 한 번 쓴다.
 */
export function useKeepFocus() {
  useEffect(() => {
    // 초점이 있던 자리, 맨 위에 열린 것부터: 창 안의 목록, 창, 그 창을 연 화면.
    let layers: Element[][] = [];
    const held = ({ target }: FocusEvent) => {
      if (!(target instanceof Element) || target === document.body) return;
      const path = pathOf(target);
      layers = [
        path,
        ...layers.filter((one) => one.at(-1)?.isConnected && one.at(-1) !== path.at(-1)),
      ];
    };
    const keep = () => {
      const now = document.activeElement;
      if (now && now !== document.body && !gone(now)) return;
      const [last] = layers.flat();
      // 남아 있는데 초점이 없으면 스스로 떠난 것이다.
      if (!last || !gone(last)) return;
      const next = layers.flat().find((part) => !gone(part));
      if (next instanceof HTMLElement) take(next);
    };
    const watch = new MutationObserver(keep);
    watch.observe(document.body, {
      subtree: true,
      childList: true,
      // 창이 닫히며 뒤의 화면이 다시 풀리는 때도 본다.
      attributeFilter: ["disabled", "inert"],
    });
    document.addEventListener("focusin", held);
    return () => {
      watch.disconnect();
      document.removeEventListener("focusin", held);
    };
  }, []);
}

/** 초점을 준다. 원래 못 받는 것은 떠날 때까지만 받게 한다. */
function take(part: HTMLElement) {
  part.focus({ preventScroll: true });
  if (document.activeElement === part) return;
  part.tabIndex = -1;
  part.style.outline = "none";
  part.addEventListener(
    "blur",
    () => {
      part.removeAttribute("tabindex");
      part.style.outline = "";
    },
    { once: true },
  );
  part.focus({ preventScroll: true });
}
