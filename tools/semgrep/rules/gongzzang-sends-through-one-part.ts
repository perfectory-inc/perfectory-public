// Fixture for tools/semgrep/rules/gongzzang-sends-through-one-part.yml (`opengrep scan --test`). Not compiled.

// ruleid: gongzzang-sends-through-one-part
import { useSend } from "@perfectory/ui/send";
// ruleid: gongzzang-sends-through-one-part
import { shownIn, useSend as useSending } from "@perfectory/ui/send";
// ok: gongzzang-sends-through-one-part
import { shownIn } from "@perfectory/ui/send";
// ok: gongzzang-sends-through-one-part
import { useSend } from "@/lib/send";

function ByHand({ id }: { id: string }) {
  // ruleid: gongzzang-sends-through-one-part
  const act = useMutation({ mutationFn: () => endDeal(id) });
  // ruleid: gongzzang-sends-through-one-part
  const typed = useMutation<Deal, Error, string>({ ...endDealMutation() });
  // ruleid: gongzzang-sends-through-one-part
  const named = query.useMutation({ mutationFn: () => endDeal(id) });
  return [act, typed, named];
}

function Sent({ id }: { id: string }) {
  // ok: gongzzang-sends-through-one-part
  const act = useSend({ send: () => endDeal(id), shows: "after", tells: "toast", failed: "..." });
  // ok: gongzzang-sends-through-one-part
  const going = useIsMutating();
  return [act, going];
}
