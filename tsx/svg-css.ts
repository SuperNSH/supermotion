import type { XmlNode } from "./svg-xml";

export type Declaration = { readonly name: string; readonly value: string; readonly important: boolean };

type Compound = { readonly type: string; readonly ids: readonly string[]; readonly classes: readonly string[] };

type Link = { readonly compound: Compound; readonly child: boolean };

type Rule = {
  readonly links: readonly Link[];
  readonly specificity: number;
  readonly declarations: readonly Declaration[];
};

export type StyleSheet = readonly Rule[];

const COMMENT = /\/\*[^]*?\*\//g;
const NAME = String.raw`[\w-]|[^\x00-\x7f]|\\.`;
const COMPOUND = new RegExp(`^(\\*|(?:${NAME})+)?((?:[.#](?:${NAME})+)*)$`);
const PART = new RegExp(`[.#](?:${NAME})+`, "g");
const DYNAMIC = /:/;
const ESCAPE = /\\(.)/g;
const IMPORTANT = /\s*!\s*important\s*$/i;

export class SvgUnsupported extends Error {}

export function readDeclarations(text: string, where: string): Declaration[] {
  const declarations: Declaration[] = [];
  for (const part of text.replace(COMMENT, "").split(/;(?![^(]*\))/)) {
    if (part.trim() === "") continue;
    const colon = part.indexOf(":");
    if (colon < 0) throw new Error(`svgPaths: style declaration "${part.trim()}" on ${where} has no colon`);
    const value = part.slice(colon + 1).trim();
    const name = part.slice(0, colon).trim();
    declarations.push({
      name: name.startsWith("--") ? name : name.toLowerCase(),
      value: value.replace(IMPORTANT, ""),
      important: IMPORTANT.test(value),
    });
  }
  return declarations;
}

function blockEnd(text: string, open: number): number {
  let depth = 0;
  for (let at = open; at < text.length; at++) {
    if (text[at] === "{") depth += 1;
    if (text[at] === "}") depth -= 1;
    if (depth === 0) return at;
  }
  throw new Error("svgPaths: a <style> rule has no closing brace");
}

function compoundOf(text: string): Compound {
  const match = COMPOUND.exec(text);
  if (match === null) throw new SvgUnsupported(`svgPaths: the selector ${text} in <style> is not supported`);
  const names = (mark: string): string[] =>
    [...(match[2] ?? "").matchAll(PART)]
      .filter((part) => part[0][0] === mark)
      .map((part) => part[0].slice(1).replace(ESCAPE, "$1"));
  return { type: match[1] ?? "*", ids: names("#"), classes: names(".") };
}

function linksOf(selector: string): Link[] {
  const links: Link[] = [];
  let child = false;
  for (const word of selector.replace(/\s*>\s*/g, " > ").split(/\s+/)) {
    if (word === ">") {
      child = true;
      continue;
    }
    links.push({ compound: compoundOf(word), child });
    child = false;
  }
  return links;
}

export function readStyleSheet(source: string): StyleSheet {
  const text = source.replace(COMMENT, "").replace(/<!--|-->/g, "");
  const rules: Rule[] = [];
  let at = 0;
  while (at < text.length) {
    if (/\s/.test(text[at])) {
      at += 1;
      continue;
    }
    const open = text.indexOf("{", at);
    const end = text.indexOf(";", at);
    if (text[at] === "@" && end >= 0 && (open < 0 || end < open)) {
      at = end + 1;
      continue;
    }
    if (open < 0) throw new Error("svgPaths: a <style> rule has no declaration block");
    const close = blockEnd(text, open);
    if (text[at] !== "@") {
      const declarations = readDeclarations(text.slice(open + 1, close), "<style>");
      for (const selector of text.slice(at, open).split(",")) {
        if (DYNAMIC.test(selector)) continue;
        const links = linksOf(selector.trim());
        const specificity = links.reduce(
          (sum, { compound }) =>
            sum + compound.ids.length * 1e6 + compound.classes.length * 1e3 + (compound.type === "*" ? 0 : 1),
          0,
        );
        rules.push({ links, specificity, declarations });
      }
    }
    at = close + 1;
  }
  return rules;
}

function matchesCompound(node: XmlNode, compound: Compound): boolean {
  if (compound.type !== "*" && compound.type !== node.name) return false;
  if (!compound.ids.every((id) => node.attributes.get("id") === id)) return false;
  const classes = (node.attributes.get("class") ?? "").split(/\s+/);
  return compound.classes.every((name) => classes.includes(name));
}

function matchesFrom(node: XmlNode, links: readonly Link[], last: number): boolean {
  if (!matchesCompound(node, links[last].compound)) return false;
  if (last === 0) return true;
  for (let above = node.parent; above !== null; above = above.parent) {
    if (matchesFrom(above, links, last - 1)) return true;
    if (links[last].child) return false;
  }
  return false;
}

export function declaredOn(node: XmlNode, sheet: StyleSheet): Map<string, string> {
  const matched = sheet
    .filter((rule) => matchesFrom(node, rule.links, rule.links.length - 1))
    .sort((a, b) => a.specificity - b.specificity)
    .flatMap((rule) => rule.declarations);
  const inline = readDeclarations(node.attributes.get("style") ?? "", `<${node.name}>`);
  const cascade = [...matched, ...inline];
  const declared = new Map<string, string>();
  for (const important of [false, true]) {
    for (const declaration of cascade) {
      if (declaration.important === important) declared.set(declaration.name, declaration.value);
    }
  }
  return declared;
}
