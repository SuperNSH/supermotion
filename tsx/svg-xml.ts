export type XmlNode = {
  readonly name: string;
  readonly attributes: Map<string, string>;
  readonly children: XmlNode[];
  readonly parent: XmlNode | null;
  text: string;
};

const TAG = /<([A-Za-z_][\w:.-]*)((?:\s+[A-Za-z_][\w:.-]*\s*=\s*(?:"[^"]*"|'[^']*'))*)\s*(\/?)>/y;
const ATTRIBUTE = /([A-Za-z_][\w:.-]*)\s*=\s*(?:"([^"]*)"|'([^']*)')/g;
const ENTITY = /&(?:(amp|lt|gt|quot|apos)|#(\d+)|#x([0-9a-fA-F]+));/g;
const ENTITIES: Readonly<Record<string, string>> = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'" };
const CDATA = "<![CDATA[";

function decodeEntities(text: string, caller: string): string {
  return text.replace(ENTITY, (_, name: string | undefined, decimal: string | undefined, hex: string | undefined) => {
    if (name !== undefined) return ENTITIES[name] ?? "";
    const code = decimal !== undefined ? Number.parseInt(decimal, 10) : Number.parseInt(hex ?? "", 16);
    if (code > 0x10ffff) throw new Error(`${caller}: character reference ${code} is above U+10FFFF`);
    return String.fromCodePoint(code);
  });
}

export function readXml(source: string, caller = "svgPaths", format = "SVG"): XmlNode {
  const stack: XmlNode[] = [];
  let root: XmlNode | null = null;
  let at = 0;
  const malformed: () => never = () => {
    throw new Error(`${caller}: malformed ${format} at offset ${at}`);
  };
  const find = (terminator: string, from: number): number => {
    const end = source.indexOf(terminator, from);
    if (end < 0) malformed();
    return end;
  };
  const addText = (text: string): void => {
    if (stack.length > 0) stack[stack.length - 1].text += text;
  };
  while (at < source.length) {
    const open = source.indexOf("<", at);
    if (open < 0) break;
    if (open > at) addText(decodeEntities(source.slice(at, open), caller));
    at = open;
    if (source.startsWith("<!--", at)) {
      at = find("-->", at) + 3;
    } else if (source.startsWith(CDATA, at)) {
      const end = find("]]>", at);
      addText(source.slice(at + CDATA.length, end));
      at = end + 3;
    } else if (source.startsWith("<?", at)) {
      at = find("?>", at) + 2;
    } else if (source.startsWith("<!", at)) {
      at = find(">", at) + 1;
    } else if (source.startsWith("</", at)) {
      const end = find(">", at);
      const name = source.slice(at + 2, end).trim();
      const top = stack.pop();
      if (top === undefined || top.name !== name) malformed();
      at = end + 1;
    } else {
      TAG.lastIndex = at;
      const match = TAG.exec(source);
      if (match === null) malformed();
      if (stack.length === 0 && root !== null) malformed();
      const attributes = new Map<string, string>();
      for (const attribute of (match[2] ?? "").matchAll(ATTRIBUTE)) {
        attributes.set(attribute[1], decodeEntities(attribute[2] ?? attribute[3] ?? "", caller));
      }
      const parent: XmlNode | null = stack.length > 0 ? stack[stack.length - 1] : null;
      const node: XmlNode = { name: match[1], attributes, children: [], parent, text: "" };
      if (parent === null) root = node;
      else parent.children.push(node);
      if (match[3] !== "/") stack.push(node);
      at = TAG.lastIndex;
    }
  }
  if (stack.length > 0 || root === null) malformed();
  return root;
}
