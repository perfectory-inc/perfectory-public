import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { I18nProvider } from "@perfectory/ui";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import { App } from "./App";
import "@perfectory/ui/styles.css";
import "./styles.css";

const queries = new QueryClient({
  defaultOptions: { queries: { retry: false, refetchOnWindowFocus: false } },
});

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <StrictMode>
      <QueryClientProvider client={queries}>
        <I18nProvider locale="ko-KR">
          <App />
        </I18nProvider>
      </QueryClientProvider>
    </StrictMode>,
  );
}
