"use client";

import { useFault } from "@/lib/faults";
import { GateFrame } from "@/screens/gate/gate-frame";
import { Broken } from "@/screens/gate/stopped";

export default function ErrorPage({
  error,
  retry,
}: {
  error: Error & { digest?: string };
  retry: () => void;
}) {
  const number = useFault(error);
  return (
    <GateFrame>
      <Broken onRetry={retry} number={number} />
    </GateFrame>
  );
}
