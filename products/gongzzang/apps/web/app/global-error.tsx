"use client";

import { useFault } from "@/lib/faults";
// Every page loads this file: the whole of ko.json would come with it.
import text from "@/lib/i18n/messages/error.ko.json";

export default function GlobalError({
  error,
  retry,
}: {
  error: Error & { digest?: string };
  retry: () => void;
}) {
  const number = useFault(error);
  const title = text.errorPage.title;

  return (
    <html lang="ko">
      <head>
        <title>{title}</title>
      </head>
      <body>
        <main
          style={{
            alignItems: "center",
            display: "flex",
            flexDirection: "column",
            fontFamily:
              'system-ui, "Segoe UI", Roboto, Helvetica, Arial, sans-serif, "Apple Color Emoji", "Segoe UI Emoji"',
            gap: "16px",
            justifyContent: "center",
            minHeight: "100vh",
            padding: "32px",
            textAlign: "center",
          }}
        >
          <h1 style={{ fontSize: "24px", fontWeight: 700, margin: 0 }}>{title}</h1>
          <p style={{ color: "#525252", lineHeight: 1.6, margin: 0 }}>
            {text.errorPage.description}
          </p>
          {number && (
            <p style={{ color: "#525252", fontSize: "14px", margin: 0 }}>
              {`${text.errorPage.number} ${number}`}
            </p>
          )}
          <button
            onClick={retry}
            style={{
              background: "#171717",
              border: 0,
              borderRadius: "6px",
              color: "#ffffff",
              cursor: "pointer",
              fontSize: "14px",
              fontWeight: 600,
              height: "36px",
              padding: "0 14px",
            }}
            type="button"
          >
            {text.errorPage.retry}
          </button>
        </main>
      </body>
    </html>
  );
}
