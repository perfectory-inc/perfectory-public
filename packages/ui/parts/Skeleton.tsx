import { cls } from "../cls";

/** 올 것의 자리. 무엇을 기다리는지는 둘러싼 것이 `aria-busy` 로 알린다. */
export function Skeleton({ size = "line" }: { size?: "line" | "block" | "photo" }) {
  return <div className={cls("skeleton", { size })} aria-hidden="true" />;
}
