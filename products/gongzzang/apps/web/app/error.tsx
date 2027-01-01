"use client";

import { useBroken } from "@perfectory/ui/broken";
import { reportBroken } from "@/lib/faults";
import { GateFrame } from "@/screens/gate/gate-frame";
import { Broken } from "@/screens/gate/stopped";

export default function ErrorPage({ error }: { error: Error & { digest?: string } }) {
  const broken = useBroken(error, reportBroken);
  return (
    <GateFrame>
      <Broken {...broken} />
    </GateFrame>
  );
}
