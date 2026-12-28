"use client";

import { useFault } from "@/lib/faults";
import { GateFrame } from "@/screens/gate/gate-frame";
import { Broken } from "@/screens/gate/stopped";

export default function ErrorPage({ error }: { error: Error & { digest?: string } }) {
  const number = useFault(error);
  return (
    <GateFrame>
      <Broken number={number} />
    </GateFrame>
  );
}
