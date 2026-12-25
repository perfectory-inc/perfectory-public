"use client";

import { useEffect, useState } from "react";

/** 브라우저가 스스로 보내고 이 화면을 떠나는 POST: 로그인과 로그아웃처럼 답이 다른 주소로 보내는 것. */
export function usePostPage(): {
  /** 보내는 중. 단추를 잠가 한 번만 보내요. */
  readonly sending: boolean;
  readonly post: (action: string, fields?: Readonly<Record<string, string>>) => void;
} {
  const [sending, setSending] = useState(false);
  useEffect(() => {
    // 뒤로 오면 떠날 때의 화면이 그대로 살아나요: 단추를 다시 열어요.
    const back = (event: PageTransitionEvent) => event.persisted && setSending(false);
    window.addEventListener("pageshow", back);
    return () => window.removeEventListener("pageshow", back);
  }, []);
  return {
    sending,
    post: (action, fields = {}) => {
      if (sending) return;
      setSending(true);
      const form = document.createElement("form");
      form.method = "POST";
      form.action = action;
      form.hidden = true;
      for (const [name, value] of Object.entries(fields)) {
        const field = document.createElement("input");
        field.name = name;
        field.value = value;
        form.append(field);
      }
      document.body.append(form);
      form.submit();
    },
  };
}
