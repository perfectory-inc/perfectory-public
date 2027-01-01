/** 부른 쪽이 그만두면 함께 그만두는 신호인지. 신호는 시간 한도와 합쳐져 부른 쪽의 것과 같은 것이 아니에요. */
export const stopsWith = (caller: AbortController) => ({
  asymmetricMatch: (signal: unknown) => {
    caller.abort();
    return signal instanceof AbortSignal && signal.aborted;
  },
});
