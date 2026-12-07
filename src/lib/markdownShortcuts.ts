/**
 * Markdown typed in the composer, turned into formatting as you type (#174).
 * Pure matching only; RichBody applies the result with execCommand so one
 * undo (⌘Z / Ctrl+Z) brings the typed characters back.
 */

export type BlockMarker = "ul" | "ol" | "quote" | "h1" | "h2" | "h3";

/** A marker typed at the start of a line, ending in the space just typed:
 *  "- " or "* " (bullets), "1. " (numbers), "> " (quote), "# " to "### "
 *  (headings). `line` is the text from the line's start to the caret. */
export function matchBlockMarker(line: string): BlockMarker | null {
  const m = /^([*-]|1\.|>|#{1,3})[  ]$/.exec(line);
  if (!m) return null;
  switch (m[1]) {
    case "*":
    case "-":
      return "ul";
    case "1.":
      return "ol";
    case ">":
      return "quote";
    case "#":
      return "h1";
    case "##":
      return "h2";
    default:
      return "h3";
  }
}

export type InlineStyle = "bold" | "italic" | "strikeThrough";

export interface InlineMatch {
  /** Index in the text of the opening marker. */
  start: number;
  /** The text between the markers. */
  text: string;
  style: InlineStyle;
}

// The opening marker starts the line or follows a space or an opening
// bracket/quote, so snake_case_names and 2*3*4 stay as typed. The text can't
// start or end with a space ("* not italic *").
const OPEN = String.raw`(^|[\s(\[{"' ])`;
const PATTERNS: [RegExp, InlineStyle][] = [
  [new RegExp(`${OPEN}\\*\\*(?=[^\\s*])([^*]*[^\\s*])\\*\\*$`), "bold"],
  [new RegExp(`${OPEN}__(?=[^\\s_])([^_]*[^\\s_])__$`), "bold"],
  [new RegExp(`${OPEN}~~(?=[^\\s~])([^~]*[^\\s~])~~$`), "strikeThrough"],
  [new RegExp(`${OPEN}\\*(?=[^\\s*])([^*]*[^\\s*])\\*$`), "italic"],
  [new RegExp(`${OPEN}_(?=[^\\s_])([^_]*[^\\s_])_$`), "italic"],
];

/** "**bold**", "__bold__", "*italic*", "_italic_" or "~~struck~~" ending at
 *  the caret, i.e. completed by the character just typed. */
export function matchInlineMarkdown(upto: string): InlineMatch | null {
  for (const [re, style] of PATTERNS) {
    const m = re.exec(upto);
    if (m) return { start: m.index + m[1].length, text: m[2], style };
  }
  return null;
}
