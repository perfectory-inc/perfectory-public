/** 새로 온 것의 수. 보이는 것은 수뿐이고, `label` 은 화면 읽는 기기가 앞에 읽는다: 「안 읽은 글」. */
export function Count({ value, label }: { value: number; label?: string }) {
  return (
    <span className="count">
      {label ? <span className="visually-hidden">{label} </span> : null}
      {value > 99 ? "99+" : value}
      <span className="visually-hidden">개</span>
    </span>
  );
}
