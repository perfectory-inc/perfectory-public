/** 한 줄에 하나씩, 카드로 고르는 물음. */
export function RadioCards<T extends string>({
  name,
  legend,
  options,
  chosen,
  onChoose,
}: {
  readonly name: string;
  readonly legend: string;
  readonly options: readonly { value: T; label: string }[];
  readonly chosen: T | null;
  readonly onChoose: (value: T) => void;
}): React.ReactElement {
  return (
    <fieldset>
      <legend className="mb-3 text-lg font-semibold text-ink">{legend}</legend>
      <div className="flex flex-col gap-2">
        {options.map(({ value, label }) => (
          <label
            key={value}
            className="flex min-h-12 cursor-pointer items-center gap-3 rounded-md border border-hairline px-4 py-3 text-ink has-checked:border-primary has-focus-visible:ring-2 has-focus-visible:ring-primary"
          >
            <input
              type="radio"
              name={name}
              className="size-5 shrink-0 accent-primary-active"
              checked={chosen === value}
              onChange={() => onChoose(value)}
            />
            {label}
          </label>
        ))}
      </div>
    </fieldset>
  );
}
