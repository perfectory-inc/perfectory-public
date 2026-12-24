import { cls } from "../cls";
import { Icon } from "./Icon";
import { Text } from "./Text";

export type StepperProps = {
  steps: { title: string; note?: string }[];
  /** 지금 몇째인지, 0부터. 앞은 끝난 것이고, 단계의 수와 같으면 모두 끝났다. */
  current: number;
};

/** 차례로 지나는 일. 어디까지 왔고 다음이 무엇인지 보인다. */
export function Stepper({ steps, current }: StepperProps) {
  return (
    <ol className="stepper">
      {steps.map(({ title, note }, at) => (
        <li
          key={title}
          className={cls("stepper__step", { last: at === steps.length - 1 })}
          {...(at === current ? { "aria-current": "step" } : {})}
        >
          {at < steps.length - 1 ? <span className="stepper__line" /> : null}
          {at < current ? (
            <Done />
          ) : (
            <span className={cls("stepper__mark", { now: at === current })} />
          )}
          <span className="stepper__words">
            <Text typography="body-small" strong color={at > current ? "tertiary" : "primary"}>
              {title}
            </Text>
            {note ? (
              <Text typography="caption" color="tertiary">
                {note}
              </Text>
            ) : null}
          </span>
        </li>
      ))}
    </ol>
  );
}

function Done() {
  return (
    <span className="stepper__mark stepper__mark--done">
      <Icon name="check" size={16} />
      <span className="visually-hidden">끝남</span>
    </span>
  );
}
