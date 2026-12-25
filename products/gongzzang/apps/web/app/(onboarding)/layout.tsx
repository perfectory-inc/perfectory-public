export const dynamic = "force-dynamic";

/** 가입·약관 동의 화면: 회원이 되기 전이라 앱 메뉴 없이 보여요. 로그인 확인은 각 화면이 해요. */
export default function OnboardingLayout({ children }: { children: React.ReactNode }) {
  return <main className="mx-auto max-w-xl px-4 py-8">{children}</main>;
}
