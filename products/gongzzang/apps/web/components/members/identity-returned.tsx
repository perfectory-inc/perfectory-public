"use client";

import { useEffect } from "react";
import { IDENTITY_RETURN_CHANNEL } from "@/lib/members/identity";

/** 거래 번호(취소면 null)를 본인인증을 연 화면에 알리고 창을 닫아요. */
export function IdentityReturned({
  webTransactionId,
  message,
}: {
  readonly webTransactionId: string | null;
  readonly message: string;
}): React.ReactElement {
  useEffect(() => {
    const channel = new BroadcastChannel(IDENTITY_RETURN_CHANNEL);
    channel.postMessage(webTransactionId);
    channel.close();
    window.close();
  }, [webTransactionId]);
  return (
    <p role="status" className="text-sm text-[var(--color-muted)]">
      {message}
    </p>
  );
}
