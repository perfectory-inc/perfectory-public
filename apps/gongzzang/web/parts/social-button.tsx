"use client";

import type { ReactNode } from "react";

/**
 * 그 회사가 준 로그인 로고. 이름은 로그인 서버가 준 이름의 소문자예요.
 * 여기 없는 회사는 서버에서 켜도 단추가 없어요: 로고 없는 단추는 그 회사들의 규칙에 맞지 않아요.
 */
export const SOCIAL_LOGOS = new Map<string, ReactNode>();

const COLORED = ["kakao", "google"] as const;

/** 다른 회사의 계정으로 로그인하는 단추. 로고와 색은 그 회사의 규칙이고, 색을 모르는 회사는 회색이에요. */
export function SocialButton({
  name,
  logo,
  children,
  onPress,
}: {
  /** 로그인 서버가 준 기관의 이름. */
  name: string;
  logo: ReactNode;
  children: string;
  onPress: () => void;
}): React.ReactElement {
  const who = COLORED.find((each) => name.toLowerCase().includes(each));
  return (
    <button
      type="button"
      onClick={onPress}
      className={`pressable social-button${who ? ` social-button--${who}` : ""}`}
    >
      {logo}
      {children}
    </button>
  );
}
