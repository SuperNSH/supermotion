const EXTEND = String.raw`[\p{Grapheme_Extend}\p{Emoji_Modifier}]`;
const VIRAMA = String.raw`[\u094d\u09cd\u0acd\u0b4d\u0c4d\u0d4d]`;
const HANGUL_LEAD = String.raw`\u1100-\u115f\ua960-\ua97c`;
const HANGUL_SYLLABLE = String.raw`\uac00-\ud7a3`;
const HANGUL_VOWEL = String.raw`\u1160-\u11a7\ud7b0-\ud7c6`;
const HANGUL_TAIL = String.raw`\u11a8-\u11ff\ud7cb-\ud7fb`;

const FLAG = String.raw`\p{Regional_Indicator}{2}`;
const EMOJI = String.raw`\p{Extended_Pictographic}(?:${EXTEND}*\u200d\p{Extended_Pictographic})*`;
const HANGUL = `(?=[${HANGUL_LEAD}${HANGUL_SYLLABLE}${HANGUL_VOWEL}${HANGUL_TAIL}])[${HANGUL_LEAD}]*[${HANGUL_SYLLABLE}]?[${HANGUL_VOWEL}]*[${HANGUL_TAIL}]*`;
const CONJUNCT = String.raw`\p{Lo}(?:${EXTEND}*${VIRAMA}${EXTEND}*\p{Lo})+`;
const MARKS = String.raw`[\p{Grapheme_Extend}\p{Emoji_Modifier}\p{Mc}\u200d\u0e33\u0eb3]*`;

// why: QuickJS has no Intl.Segmenter, so this follows the extended grapheme cluster rules of UAX #29.
const CLUSTER = new RegExp(String.raw`\r\n|[\p{Cc}\p{Zl}\p{Zp}]|(?:${FLAG}|${EMOJI}|${HANGUL}|${CONJUNCT}|[^])${MARKS}`, "gu");

const PLAIN = /^[\x20-\x7e]*$/;

export function graphemes(text: string): string[] {
  if (PLAIN.test(text)) return text.split("");
  return text.match(CLUSTER) ?? [];
}
