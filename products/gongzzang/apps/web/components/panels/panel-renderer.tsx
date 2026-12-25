"use client";

import dynamic from "next/dynamic";
import { usePanelStack } from "@/lib/panel/use-panel-stack";

const Panels = dynamic(() => import("./panels").then((loaded) => loaded.Panels));

/** The panels a page opens (`?p=`). Loaded with the first one opened: they are more code than the page itself. */
export function PanelRenderer(): React.ReactElement | null {
  return usePanelStack().stack.entries.length > 0 ? <Panels /> : null;
}
