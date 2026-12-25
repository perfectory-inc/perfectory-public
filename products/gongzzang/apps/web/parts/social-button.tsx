"use client";

const COLORED = ["kakao", "google"] as const;

/** 다른 회사의 계정으로 로그인하는 단추. 색은 그 회사의 규칙이고, 모르는 회사는 회색이에요. */
export function SocialButton({
  name,
  children,
  onPress,
}: {
  /** 로그인 서버가 준 기관의 이름. */
  name: string;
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
      {children}
    </button>
  );
}
