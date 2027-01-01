"use client";

import { useEffect, useState } from "react";

/** 그리다 멈춘 까닭. `digest` 는 서버에서 멈췄을 때 그 기록의 번호다. */
type Fault = Error & { readonly digest?: string };
/** 고장을 알리고 문의할 때 말할 번호를 준다. 늘 같은 함수여야 한다. */
type Report = (error: Fault) => string | undefined;

const digestOf: Report = ({ digest }) => digest;

/** 멈춘 화면을 대신하는 화면의 번호와 「다시」. */
export function useBroken(
  error: Fault,
  report: Report = digestOf,
): { number: string | undefined; again: () => void } {
  const [number, setNumber] = useState<string>();
  useEffect(() => {
    console.error(error);
    setNumber(report(error));
  }, [error, report]);
  // 배포로 없어진 옛 조각은 Next 의 `reset` 으로는 다시 받지 못한다: 통째로 연다.
  return { number, again: () => location.reload() };
}

const GREY = "#525252";

/** 모든 화면의 겉까지 멈췄을 때의 화면. 그때는 부품도 CSS 도 없다. */
export function LastResort({
  error,
  report,
  words,
}: {
  error: Fault;
  report?: Report;
  words: {
    readonly title: string;
    readonly what: string;
    readonly number: string;
    readonly again: string;
  };
}) {
  const { number, again } = useBroken(error, report);
  return (
    <html lang="ko">
      <head>
        <title>{words.title}</title>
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
          <h1 style={{ fontSize: "24px", fontWeight: 700, margin: 0 }}>{words.title}</h1>
          <p style={{ color: GREY, lineHeight: 1.6, margin: 0 }}>{words.what}</p>
          {number && (
            <p
              style={{ color: GREY, fontSize: "14px", margin: 0 }}
            >{`${words.number} ${number}`}</p>
          )}
          <button
            onClick={again}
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
            {words.again}
          </button>
        </main>
      </body>
    </html>
  );
}
