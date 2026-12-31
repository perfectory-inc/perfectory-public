// Fixture for tools/semgrep/rules/dates-and-numbers-through-korean.yml (`opengrep scan --test`). Not compiled.

const own = (count: number, at: Date) => [
  // ruleid: dates-and-numbers-through-korean
  count.toLocaleString("ko-KR"),
  // ruleid: dates-and-numbers-through-korean
  at.toLocaleDateString(),
  // ruleid: dates-and-numbers-through-korean
  at.toLocaleTimeString("ko-KR", { timeStyle: "short" }),
];

// ruleid: dates-and-numbers-through-korean
const won = new Intl.NumberFormat("ko-KR", { notation: "compact" });
// ruleid: dates-and-numbers-through-korean
const clock = new Intl.DateTimeFormat("ko-KR", { timeStyle: "short" }).format;

const shared = (count: number, at: Date) => [
  // ok: dates-and-numbers-through-korean
  formatNumber(count),
  // ok: dates-and-numbers-through-korean
  formatTime(at),
  // ok: dates-and-numbers-through-korean
  String(count),
];

// ok: dates-and-numbers-through-korean
const order = new Intl.Collator("ko", { numeric: true });
