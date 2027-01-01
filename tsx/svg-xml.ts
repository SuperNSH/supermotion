export type XmlNode = {
  readonly name: string;
  readonly attributes: Map<string, string>;
  readonly children: XmlNode[];
  readonly parent: XmlNode | null;
  text: string;
};

const TAG_NAME = /<([A-Za-z_][\w:.-]*)/y;
const ATTRIBUTE_START = /\s+([A-Za-z_][\w:.-]*)\s*=\s*(["'])/y;
const TAG_END = /\s*(\/?)>/y;
const ENTITY = /&(?:(amp|lt|gt|quot|apos)|#(\d+)|#x([0-9a-fA-F]+));/g;
const ENTITIES: Readonly<Record<string, string>> = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'" };
const CDATA = "<![CDATA[";

function decodeEntities(text: string, caller: string): string {
  if (!text.includes("&")) return text;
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
  const match = (pattern: RegExp): RegExpExecArray | null => {
    pattern.lastIndex = at;
    const found = pattern.exec(source);
    if (found !== null) at = pattern.lastIndex;
    return found;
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
      const start = at;
      const broken = (): never => {
        at = start;
        return malformed();
      };
      const name = match(TAG_NAME)?.[1] ?? broken();
      const attributes = new Map<string, string>();
      // why: a value can hold megabytes of base64, which indexOf crosses far faster than a regular expression.
      for (let attribute = match(ATTRIBUTE_START); attribute !== null; attribute = match(ATTRIBUTE_START)) {
        const end = source.indexOf(attribute[2], at);
        if (end < 0) broken();
        attributes.set(attribute[1], decodeEntities(source.slice(at, end), caller));
        at = end + 1;
      }
      const end = match(TAG_END) ?? broken();
      if (stack.length === 0 && root !== null) broken();
      const parent: XmlNode | null = stack.length > 0 ? stack[stack.length - 1] : null;
      const node: XmlNode = { name, attributes, children: [], parent, text: "" };
      if (parent === null) root = node;
      else parent.children.push(node);
      if (end[1] !== "/") stack.push(node);
    }
  }
  if (stack.length > 0 || root === null) malformed();
  return root;
}
