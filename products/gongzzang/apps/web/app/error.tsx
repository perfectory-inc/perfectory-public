"use client";

import { useEffect } from "react";
import { GateFrame } from "@/screens/gate/gate-frame";
import { Broken } from "@/screens/gate/stopped";

export default function ErrorPage({
  error,
  retry,
}: {
  error: Error & { digest?: string };
  retry: () => void;
}) {
  useEffect(() => {
    console.error(error);
  }, [error]);
  return (
    <GateFrame>
      <Broken onRetry={retry} />
    </GateFrame>
  );
}
