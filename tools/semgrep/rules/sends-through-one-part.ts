// Fixture for tools/semgrep/rules/sends-through-one-part.yml (`opengrep scan --test`). Not compiled.

// ruleid: sends-through-one-part
import { useSend } from "@perfectory/ui/send";
// ruleid: sends-through-one-part
import { shownIn, useSend as useSending } from "@perfectory/ui/send";
// ok: sends-through-one-part
import { shownIn } from "@perfectory/ui/send";
// ok: sends-through-one-part
import { useSend } from "@/lib/send";

function ByHand({ id }: { id: string }) {
  // ruleid: sends-through-one-part
  const act = useMutation({ mutationFn: () => endDeal(id) });
  // ruleid: sends-through-one-part
  const typed = useMutation<Deal, Error, string>({ ...endDealMutation() });
  // ruleid: sends-through-one-part
  const named = query.useMutation({ mutationFn: () => endDeal(id) });
  return [act, typed, named];
}

function Sent({ id }: { id: string }) {
  // ok: sends-through-one-part
  const act = useSend({ send: () => endDeal(id), shows: "after", tells: "toast", failed: "..." });
  // ok: sends-through-one-part
  const going = useIsMutating();
  return [act, going];
}
