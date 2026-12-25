import { Fragment } from "react";

/**
 * Facts in a row, each kept whole. The break belongs between them, but before 27.3 Safari also breaks Korean text
 * after a "(" and after the comma of "1,200".
 */
export function Facts({ of }: { readonly of: readonly string[] }): React.ReactElement {
  return (
    <>
      {of.map((fact, at) => (
        <Fragment key={fact}>
          {at > 0 && " · "}
          <span className="inline-block">{fact}</span>
        </Fragment>
      ))}
    </>
  );
}
