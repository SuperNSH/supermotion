import type { JSX } from "nsh";

export type CopiedContent = JSX.Element | (() => JSX.Element);

export function ownContent(component: string, children: () => CopiedContent | undefined): (copy: number) => CopiedContent {
  const copyOf = new WeakMap<object, number>();
  const checkElement = (copy: number, element: unknown): void => {
    if (typeof element !== "object" || element === null) return;
    if ((copyOf.get(element) ?? copy) !== copy) {
      throw new Error(`${component}: one element cannot be drawn in every copy: write it between the tags, or pass a function that returns it`);
    }
    copyOf.set(element, copy);
  };
  const checked = <T,>(copy: number, content: T): T => {
    if (!Array.isArray(content)) {
      checkElement(copy, content);
      return content;
    }
    for (const element of content.flat(Infinity)) {
      checkElement(copy, element);
    }
    return content;
  };
  return (copy) => {
    const content = children();
    return typeof content === "function" ? () => checked(copy, content()) : checked(copy, content);
  };
}
