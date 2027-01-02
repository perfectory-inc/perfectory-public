/** 올린 서류를 줄로 옮겨 그린 것. 값이 비면 빈 줄로, 읽는 동안에는 훑는 선이 보여요. */
export function PaperDoc({
  title,
  label,
  lines,
  lit = [],
  reading = false,
}: {
  title: string;
  /** 화면 읽는 기기가 읽을 이름. */
  label: string;
  lines: readonly { name: string; value: string }[];
  /** 지금 견줘 볼 줄의 이름. */
  lit?: readonly string[];
  reading?: boolean;
}): React.ReactElement {
  return (
    <figure className="paper-doc" aria-label={label}>
      <span className="paper-doc__title">{title}</span>
      {lines.map(({ name, value }) => (
        <span
          key={name}
          className={`paper-doc__line${lit.includes(name) ? " paper-doc__line--lit" : ""}`}
        >
          <span className="paper-doc__name">{name}</span>
          {value || <span className="paper-doc__blank" />}
        </span>
      ))}
      {reading ? <span className="paper-doc__scan" aria-hidden="true" /> : null}
    </figure>
  );
}
