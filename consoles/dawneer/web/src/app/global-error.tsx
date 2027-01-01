"use client";

import { LastResort } from "@perfectory/ui/broken";

const WORDS = { title: "화면을 보여 드리지 못했습니다", what: "다시 열어도 같으면 관리자에게 알려 주세요.", number: "오류 번호", again: "다시 열기" };

export default function GlobalError({ error }: { error: Error & { digest?: string } }) {
  return <LastResort error={error} words={WORDS} />;
}
