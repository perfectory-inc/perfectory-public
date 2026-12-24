/** In place of the screens once the session ended; they stay as they were behind it for the same person's return. */
export function SignedOut() {
  return (
    <main role="alert" className="mx-auto mt-32 max-w-sm rounded-xl border border-slate-200 bg-white p-8 text-center shadow-sm">
      <h1 className="text-xl font-semibold">로그아웃됐어요</h1>
      <p className="mt-2 text-sm text-slate-600">로그인은 12시간 동안 이어져요. 새 창에서 로그인하고 돌아오면 쓰던 내용이 그대로 있어요.</p>
      <a
        href="/auth/login"
        target="_blank"
        rel="noreferrer"
        className="mt-6 inline-block w-full rounded-lg bg-slate-900 px-4 py-2 text-white hover:bg-slate-700"
      >
        새 창에서 로그인
      </a>
    </main>
  );
}
