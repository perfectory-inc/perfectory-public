import { useConversationNews } from "@perfectory/ui/news";
import { forgetUploads, type ReadyPhoto, uploadOnce } from "@perfectory/ui/photo";
import { useSaysTyping, useTyped, useTyping } from "@perfectory/ui/typing";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";

import { ApiError, type Conversation, type ConversationMessage, type DawneerClient, type Visit } from "../api/client";
import { type Outgoing, type Quoted, talkRefused } from "./talk";

interface Held {
  messages: ConversationMessage[];
  /** The last number the server has listed. One we wrote may be past it, with the other side's between them. */
  listed: number;
  /** There are older ones. */
  earlier: boolean;
  otherRead: number;
  state: Conversation["state"];
  visits: Visit[];
}

const NONE: ConversationMessage[] = [];
const together = (some: ConversationMessage[], more: ConversationMessage[]) =>
  [...new Map([...some, ...more].map((message) => [message.number, message])).values()].sort((a, b) => a.number - b.number);

/** `messages` without what those of `numbers` said, in the answers to them too: one already here may have been taken back since. */
const takenBack = (messages: ConversationMessage[], numbers: number[]): ConversationMessage[] =>
  messages.map((message) => {
    const { number, reply_to: answered, unsent } = message;
    if (!unsent && numbers.includes(number)) {
      return { ...message, text: "", photos: [], visit: null, listing: null, reply_to: null, unsent: true };
    }
    return answered && !answered.unsent && numbers.includes(answered.number)
      ? { ...message, reply_to: { ...answered, text: "", photos: 0, listing: false, unsent: true } }
      : message;
  });

/** One conversation as it goes on: only what is new is asked, when it changes and, while that is not heard, every 5 seconds. */
export function useTalk(client: DawneerClient, id: string, acts: boolean) {
  const queries = useQueryClient();
  const key = ["talk", id];
  const held = () => queries.getQueryData<Held>(key);
  const [typed, hearTyping] = useTyped();
  const heard = useConversationNews(
    (...stream) => client.conversationNews(...stream),
    (changed) => {
      if (!changed || changed === id) void talk.refetch();
    },
    hearTyping,
  );
  const talk = useQuery({
    queryKey: key,
    queryFn: async (): Promise<Held> => {
      const after = held()?.listed;
      const got = await client.conversationMessages(id, after ? { after } : {});
      const now = held();
      return {
        messages: takenBack(together(now?.messages ?? NONE, got.messages), got.unsent),
        listed: got.messages.at(-1)?.number ?? after ?? 0,
        earlier: after ? (now?.earlier ?? false) : got.more,
        otherRead: got.other_read,
        state: got.state,
        visits: got.visits,
      };
    },
    refetchInterval: heard ? 60_000 : 5_000,
    // Kept by this screen alone: a person's words are gone when it closes.
    gcTime: 0,
  });
  const earlier = useMutation({
    mutationFn: () => client.conversationMessages(id, { before: held()?.messages[0]?.number }),
    onSuccess: ({ messages, more }) =>
      queries.setQueryData<Held>(key, (now) => now && { ...now, messages: together(messages, now.messages), earlier: more }),
  });

  const [outgoing, setOutgoing] = useState<Outgoing[]>([]);
  const [written, setWritten] = useState<ReadonlyMap<number, Outgoing>>(new Map());
  const post = async (one: Outgoing) => {
    setOutgoing((all) => [...all.filter((other) => other.id !== one.id), one]);
    try {
      const photos = await uploadOnce(one.photos, async (file) => (await client.uploadConversationPhoto(id, file)).photo_id);
      const message = await client.sendMessage(id, one.id, one.text, one.quote?.number, photos);
      setWritten((all) => new Map(all).set(message.number, one));
      queries.setQueryData<Held>(key, (now) => now && { ...now, messages: together(now.messages, [message]) });
      setOutgoing((all) => all.filter((other) => other.id !== one.id));
      void queries.invalidateQueries({ queryKey: ["conversations"] });
    } catch (error) {
      // Kept unsent too long: the next try uploads them again.
      if (error instanceof ApiError && error.reason === "photo_not_ready") forgetUploads(one.photos);
      const why = error instanceof Error ? talkRefused(error, one.quote !== undefined) : undefined;
      setOutgoing((all) => all.map((other) => (other.id === one.id ? { ...one, state: "failed", why } : other)));
    }
  };

  const takeBack = async (number: number) => {
    await client.takeBackMessage(id, number);
    queries.setQueryData<Held>(key, (now) => now && { ...now, messages: takenBack(now.messages, [number]) });
    void queries.invalidateQueries({ queryKey: ["conversations"] });
  };

  const messages = talk.data?.messages ?? NONE;
  const theirs = messages.findLast(({ mine }) => !mine)?.number;
  const typing = useTyping(typed.get(id), theirs);
  useEffect(() => {
    if (!acts || theirs === undefined) return;
    client.readConversation(id, theirs).then(
      () => {
        void queries.invalidateQueries({ queryKey: ["conversations"] });
        void queries.invalidateQueries({ queryKey: ["deals"] });
      },
      // Said again when the next message comes or the conversation is opened again.
      () => {},
    );
  }, [acts, client, id, queries, theirs]);

  return {
    talk,
    messages,
    typing: typing && talk.data?.state === "open",
    onTyping: useSaysTyping(() => client.sayTyping(id)),
    outgoing,
    wrote: (number: number) => written.get(number),
    earlier: talk.data?.earlier ? { onLoad: () => earlier.mutate(), failed: earlier.isError } : undefined,
    send: (text: string, photos: ReadyPhoto[], quote?: Quoted) =>
      void post({ id: crypto.randomUUID(), text, photos, quote, at: new Date().toISOString(), state: "sending" }),
    takeBack,
    resend: (which: string) => {
      const one = outgoing.find((other) => other.id === which);
      if (one) void post({ ...one, state: "sending" });
    },
  };
}
