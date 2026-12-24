let watching = false;

/** 휴대폰의 자판은 화면을 줄이지 않고 덮는다. 덮은 높이를 뿌리의 `--keyboard` 에 적는다. */
export function watchKeyboard() {
  const seen = window.visualViewport;
  if (watching || !seen) return;
  watching = true;
  const write = () => {
    // 두 손가락으로 키워도 보이는 높이가 준다. 그때는 자판이 아니다.
    const covered = seen.scale > 1.01 ? 0 : innerHeight - seen.height - seen.offsetTop;
    document.documentElement.style.setProperty(
      "--keyboard",
      `${Math.max(0, Math.round(covered))}px`,
    );
  };
  seen.addEventListener("resize", write);
  seen.addEventListener("scroll", write);
  write();
}
