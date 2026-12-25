/** 해마다의 값 하나. 값이 없는 해는 자리만 비고, 앞뒤를 잇지 않아요. */
export type Year = { readonly year: number; readonly value: number };

const [WIDTH, HEIGHT, LEFT, RIGHT, TOP, FOOT] = [390, 150, 18, 78, 16, 30];

/** 해마다의 값을 이은 선. 마지막 값만 글로 적고, 모든 값은 `label` 이 화면 읽는 기기에 말해요. */
export function Trend({
  label,
  years,
  last,
}: {
  label: string;
  years: readonly Year[];
  /** 마지막 값의 글. */
  last: string;
}): React.ReactElement | null {
  const [first, end] = [years[0], years.at(-1)];
  if (!first || !end || first === end) return null;
  const values = years.map(({ value }) => value);
  const [low, high] = [Math.min(...values), Math.max(...values)];
  const x = (year: number) =>
    LEFT + ((year - first.year) / (end.year - first.year)) * (WIDTH - LEFT - RIGHT);
  const y = (value: number) =>
    TOP + (high === low ? 0.5 : (high - value) / (high - low)) * (HEIGHT - TOP - FOOT - 12);
  const line = years
    .map(({ year, value }, at) => {
      const joined = years[at - 1]?.year === year - 1;
      return `${joined ? "L" : "M"}${x(year)} ${y(value)}`;
    })
    .join("");
  return (
    <svg className="trend" viewBox={`0 0 ${WIDTH} ${HEIGHT}`} role="img" aria-label={label}>
      <path className="trend__base" d={`M0 ${HEIGHT - FOOT}H${WIDTH}`} />
      <path className="trend__line" d={line} />
      {years.map(({ year, value }) => (
        <g key={year}>
          <circle className="trend__dot" cx={x(year)} cy={y(value)} r={3.5} />
          <text className="trend__year" x={x(year)} y={HEIGHT - 8} textAnchor="middle">
            {year}
          </text>
        </g>
      ))}
      <text className="trend__last" x={x(end.year) + 10} y={y(end.value) + 5}>
        {last}
      </text>
    </svg>
  );
}
