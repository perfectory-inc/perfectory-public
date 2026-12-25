/** 24칸 위에 우리가 그린 선. */
const LINES = {
  area: "M5 5h14v14H5zM5 9h2M5 13h2M9 19v-2M13 19v-2",
  back: "M14.5 5.5 8 12l6.5 6.5",
  bell: "M6 17v-6a6 6 0 0 1 12 0v6l1.5 1.5h-15zM10.5 21h3",
  calendar: "M5 6h14v14H5zM5 10h14M9 4v4M15 4v4",
  camera: "M4 8h4l1.5-2.5h5L16 8h4v11H4zM12 10a3.2 3.2 0 1 0 0 6.4 3.2 3.2 0 0 0 0-6.4z",
  chat: "M5 5h14v11h-8l-4 3.5V16H5z",
  check: "M6 12.5l4 4 8-9",
  close: "M6 6l12 12M18 6 6 18",
  crane: "M12 3v8M12 11a4 4 0 1 1-4 4M8 3h8",
  document: "M6 3.5h8l4 4v13H6zM14 3.5v4h4M9 12h6M9 15.5h6",
  dock: "M4 20V9l8-4 8 4v11M8 20v-7h8v7M8 16.5h8",
  down: "M7 10l5 5 5-5",
  factory: "M4 20V10l5 3v-3l5 3V6h6v14z",
  filter: "M4 7h9M17 7h3M4 17h3M11 17h9M15 4.5v5M9 14.5v5",
  flag: "M6 21V4h12l-2 4 2 4H6",
  heart: "M12 20S4 15 4 9.2A4.2 4.2 0 0 1 12 7a4.2 4.2 0 0 1 8 2.2C20 15 12 20 12 20z",
  height: "M12 4v16M8.5 7.5 12 4l3.5 3.5M8.5 16.5 12 20l3.5-3.5",
  layers: "M12 4 3.5 9l8.5 5 8.5-5zM4 13.5l8 5 8-5",
  list: "M8 6h12M8 12h12M8 18h12M4 6h.01M4 12h.01M4 18h.01",
  locate: "M12 3v3M12 18v3M3 12h3M18 12h3M12 7a5 5 0 1 0 0 10 5 5 0 0 0 0-10z",
  lock: "M6 11h12v9H6zM9 11V8a3 3 0 0 1 6 0v3",
  map: "M9 4 4 6v14l5-2 6 2 5-2V4l-5 2zM9 4v14M15 6v14",
  minus: "M5 12h14",
  more: "M6 12h.01M12 12h.01M18 12h.01",
  person: "M12 4a4 4 0 1 0 0 8 4 4 0 0 0 0-8zM4.5 20a7.5 7.5 0 0 1 15 0",
  phone:
    "M8 4h3l1.5 4-2 1.5a9 9 0 0 0 4 4l1.5-2 4 1.5v3a2 2 0 0 1-2 2A14 14 0 0 1 6 6a2 2 0 0 1 2-2z",
  plus: "M12 5v14M5 12h14",
  power: "M13 3 5 14h6l-1 7 8-11h-6z",
  refresh: "M19 12a7 7 0 1 1-2-5M19 4v4h-4",
  reply: "M9.5 6 4 11.5 9.5 17M4 11.5h10a6 6 0 0 1 6 6V19",
  right: "M9.5 7l5 5-5 5",
  search: "M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM16 16l4.5 4.5",
  sell: "M4 20V10l8-6 8 6v10zM12 10v6M9 13h6",
  send: "M20 4 10.5 13.5M20 4l-6 16-3.5-6.5L4 10z",
  share: "M12 15V4M8 7.5 12 4l4 3.5M5 12v7h14v-7",
  trash: "M5 7h14M10 7V4.5h4V7M7 7l1 13h8l1-13",
  truck:
    "M3 7h11v9H3zM14 10h4l3 3v3h-7M7 19a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3zM17 19a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3z",
  warning: "M12 4l9 15.5H3zM12 10v4M12 16.8v.01",
} as const;

export type IconName = keyof typeof LINES;

export type IconProps = {
  name: IconName;
  size?: 16 | 20 | 24;
  /** 켜진 것은 속을 채운다: 담은 관심. */
  filled?: boolean;
};

/** 글 옆에 놓는 그림. 뜻은 곁의 글이나 단추의 이름이 말한다. */
export function Icon({ name, size = 20, filled = false }: IconProps) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill={filled ? "currentColor" : "none"}
      stroke="currentColor"
      // 어느 크기로 놓아도 선의 굵기는 같다.
      strokeWidth={(1.6 * 24) / size}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      className="icon"
    >
      <path d={LINES[name]} />
    </svg>
  );
}
