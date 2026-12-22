// apps/web/lib/panel/telemetry.ts
import type { ParseError } from "./codec";
import type { PanelStackEntry } from "./types";

interface AnalyticsDataLayer {
  push: (event: Record<string, unknown>) => void;
}

interface DataLayerWindow extends Window {
  dataLayer?: AnalyticsDataLayer | Array<Record<string, unknown>>;
}

function pushAnalytics(event: Record<string, unknown>): void {
  if (typeof window === "undefined") return;
  const dl = (window as DataLayerWindow).dataLayer;
  if (Array.isArray(dl)) {
    dl.push(event);
  } else if (dl && typeof dl.push === "function") {
    dl.push(event);
  }
}

export function reportPanelOpened(entry: PanelStackEntry, depth: number, fetchMs: number): void {
  pushAnalytics({
    event: "panel_opened",
    panel_kind: entry.kind,
    panel_view: entry.view,
    panel_id: entry.id,
    panel_depth: depth,
    panel_fetch_ms: fetchMs,
  });
}

export function reportUrlDecodeFailed(raw: string, error: ParseError): void {
  if (process.env.NODE_ENV !== "production") {
    console.warn("[panel] url_decode_failed", { raw, error });
  }
}
