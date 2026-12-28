import { type DragEvent, useEffect, useLayoutEffect, useRef, useState } from "react";

/** 파일을 고르거나 끌어다 놓는 자리. 양식의 검사에는 다른 칸과 똑같이 걸린다. `wrong` 은 방금 고른 파일이 틀린 이유다. */
export function useFilePick(
  check: string | undefined,
  onPick: (files: File[]) => void,
  wrong?: string,
) {
  const input = useRef<HTMLInputElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const [asked, setAsked] = useState(false);
  const [over, setOver] = useState(false);

  // 고른 파일이 보일 때 양식도 이미 알아야, 바로 누른 할 일이 빠진 칸에 막히지 않는다.
  useLayoutEffect(() => {
    input.current?.setCustomValidity(wrong ?? check ?? "");
  }, [check, wrong]);
  // 보낸 뒤에 거절된 파일은 화면 밖에 있을 수 있다.
  useEffect(() => {
    if (wrong) button.current?.focus();
  }, [wrong]);
  useEffect(() => {
    const own = input.current;
    const refuse = (event: Event) => {
      event.preventDefault();
      setAsked(true);
      const fields = Array.from(own?.form?.elements ?? []) as HTMLInputElement[];
      if (fields.find((field) => field.validity?.valid === false) === own) button.current?.focus();
    };
    own?.addEventListener("invalid", refuse);
    return () => own?.removeEventListener("invalid", refuse);
  }, []);

  const take = (files: FileList | null) => {
    if (files?.length) onPick(Array.from(files));
  };
  return {
    input,
    button,
    over,
    take,
    /** 빠진 것은 할 일을 눌러 본 뒤에만, 틀린 파일은 바로 보인다. */
    bad: wrong ?? (asked ? check : undefined),
    drop: {
      onDragOver: (event: DragEvent) => {
        event.preventDefault();
        setOver(true);
      },
      onDragLeave: (event: DragEvent) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setOver(false);
      },
      onDrop: (event: DragEvent) => {
        event.preventDefault();
        setOver(false);
        take(event.dataTransfer.files);
      },
    },
  };
}
