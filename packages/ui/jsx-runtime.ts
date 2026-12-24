import type { JSX as ReactJSX } from "react";

export { Fragment, jsx, jsxs } from "react/jsx-runtime";

type Plain<P> = Omit<P, "className" | "style" | "color" | "bgcolor">;

/** 화면 코드의 JSX. 날 태그에는 모양을 적는 자리가 없다. 모양은 부품이 갖는다. */
export namespace JSX {
  export type Element = ReactJSX.Element;
  export type ElementType = ReactJSX.ElementType;
  export type ElementClass = ReactJSX.ElementClass;
  export type ElementAttributesProperty = ReactJSX.ElementAttributesProperty;
  export type ElementChildrenAttribute = ReactJSX.ElementChildrenAttribute;
  export type LibraryManagedAttributes<C, P> = ReactJSX.LibraryManagedAttributes<C, P>;
  export type IntrinsicAttributes = ReactJSX.IntrinsicAttributes;
  export type IntrinsicClassAttributes<T> = ReactJSX.IntrinsicClassAttributes<T>;
  export type IntrinsicElements = {
    [Tag in
      | "article"
      | "aside"
      | "div"
      | "footer"
      | "form"
      | "header"
      | "li"
      | "main"
      | "nav"
      | "ol"
      | "section"
      | "ul"]: Plain<ReactJSX.IntrinsicElements[Tag]>;
  };
}
