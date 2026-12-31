// Fixture for tools/semgrep/rules/gongzzang-failures-give-their-number.yml (`opengrep scan --test`). Not compiled.

function Unnumbered({ send, turn, to }) {
  const act = () =>
    // ruleid: gongzzang-failures-give-their-number
    turn.mutate(to, { onSuccess: done, onError: () => toast(t("failed"), { done: false }) });
  const change = useMutation(
    // ruleid: gongzzang-failures-give-their-number
    { mutationFn: save, onError: () => { reread(); toast(t("failed")); } },
  );
  // ruleid: gongzzang-failures-give-their-number
  const share = () => agreeToShare(to, true).catch(() => toast(t("failed"), { done: false }));
  // ruleid: gongzzang-failures-give-their-number
  const note = send.isError && <Alert color="red">{t("failed")}</Alert>;
  // ruleid: gongzzang-failures-give-their-number
  const error = send.isError ? t("failed") : undefined;
  return <Panel onPress={act} asked={[change, share]} note={note} error={error} />;
}

function Numbered({ send, turn, to }) {
  const act = () =>
    // ok: gongzzang-failures-give-their-number
    turn.mutate(to, { onError: (error) => toast(notDone(error, t("failed")), { done: false }) });
  // ok: gongzzang-failures-give-their-number
  const change = useMutation({ mutationFn: save, onError: () => void reread() });
  const copy = () =>
    // ok: gongzzang-failures-give-their-number
    navigator.clipboard.writeText(to).then(() => toast(t("copied"))).catch(() => toast(t("failed")));
  // ok: gongzzang-failures-give-their-number
  const note = send.isError && <Alert color="red">{notDone(send.error, t("failed"))}</Alert>;
  // ok: gongzzang-failures-give-their-number
  const error = send.isError ? refusal(send.error, t("failed")) : undefined;
  return <Panel onPress={act} asked={[change, copy]} note={note} error={error} />;
}
