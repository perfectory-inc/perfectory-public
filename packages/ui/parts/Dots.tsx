import { cls } from "../cls";

/** 기다림을 보이는 점 셋. 무엇을 기다리는지는 놓는 쪽이 말한다. */
export const Dots = ({ onFill = false }: { onFill?: boolean }) => (
  <span className="dots" aria-hidden="true">
    <span className={cls("dots__one", { "on-fill": onFill })} />
    <span className={cls("dots__one", { "on-fill": onFill, at: "2" })} />
    <span className={cls("dots__one", { "on-fill": onFill, at: "3" })} />
  </span>
);
