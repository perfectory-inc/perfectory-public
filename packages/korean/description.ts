type ProseNode = { type?: unknown; text?: unknown; content?: unknown };

/** 매물 설명(ProseMirror 문서)의 글. 줄 사이에는 `between` 을 둔다. 카드의 한 줄이면 빈칸이다. */
export function descriptionText(doc: unknown, between = " "): string {
  const node = (doc ?? {}) as ProseNode;
  if (typeof node.text === "string") return node.text;
  if (node.type === "hardBreak") return between;
  if (!Array.isArray(node.content)) return "";
  // 한 문단의 글 조각은 그대로 잇는다.
  const inline = node.content.some((child) => typeof (child as ProseNode)?.text === "string");
  return node.content
    .map((child) => descriptionText(child, between))
    .filter((t) => t !== "")
    .join(inline ? "" : between);
}
