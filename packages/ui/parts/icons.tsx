const line = {
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 1.8,
  strokeLinecap: "round",
  strokeLinejoin: "round",
} as const;

function Icon({ size = 16, d }: { size?: number; d: string }) {
  return (
    <svg className="icon" width={size} height={size} viewBox="0 0 16 16" aria-hidden="true">
      <path {...line} d={d} />
    </svg>
  );
}

export const ChevronDown = () => <Icon d="M4 6.2 8 10.2 12 6.2" />;
export const ChevronLeft = () => <Icon d="M9.8 4 5.8 8 9.8 12" />;
export const ChevronRight = () => <Icon d="M6.2 4 10.2 8 6.2 12" />;
export const Check = () => <Icon d="M3.4 8.4 6.6 11.4 12.6 4.8" />;
export const Close = () => <Icon d="M4.4 4.4 11.6 11.6M11.6 4.4 4.4 11.6" />;
export const Magnifier = () => (
  <Icon d="M7.2 2.8a4.4 4.4 0 1 0 0 8.8 4.4 4.4 0 0 0 0-8.8M10.4 10.4 13.4 13.4" />
);
export const CalendarMark = () => <Icon d="M3 4.2h10v8.6H3zM3 7h10M5.6 2.6v2.2M10.4 2.6v2.2" />;
