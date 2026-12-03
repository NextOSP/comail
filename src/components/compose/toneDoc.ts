/** Text helpers behind the tone tuner: sentence splitting, the word diff
 *  against the original draft, and the rewrite instruction for the model. */

export type ToneLevel = 0 | 1 | 2;
export type ToneVoice = "neutral" | "friendly" | "confident" | "empathetic";

export interface ToneSettings {
  /** 0 casual, 1 neutral, 2 formal. */
  formality: ToneLevel;
  /** 0 concise, 1 balanced, 2 detailed. */
  detail: ToneLevel;
  voice: ToneVoice;
}

export interface TonePreset {
  voice: Exclude<ToneVoice, "neutral">;
  formality: ToneLevel;
  detail: ToneLevel;
}

/** A paragraph of sentences, or of lines (a sign-off) when `lines` is set. */
export interface ToneParagraph {
  segments: string[];
  lines?: boolean;
}
export type ToneDoc = ToneParagraph[];

export const toneOriginal: ToneSettings = { formality: 1, detail: 1, voice: "neutral" };

/** A chip sets the voice and moves both sliders to its starting point. */
export const tonePresets: TonePreset[] = [
  { voice: "friendly", formality: 0, detail: 1 },
  { voice: "confident", formality: 1, detail: 0 },
  { voice: "empathetic", formality: 1, detail: 2 },
];

export const sameSettings = (a: ToneSettings, b: ToneSettings) =>
  a.formality === b.formality && a.detail === b.detail && a.voice === b.voice;

/** Plain text: paragraphs split by a blank line, sign-off lines by a line break. */
export function docText(doc: ToneDoc): string {
  return doc
    .map((p) => p.segments.filter(Boolean).join(p.lines ? "\n" : " "))
    .filter(Boolean)
    .join("\n\n");
}

/** Splits plain text into paragraphs and sentences. A paragraph with single
 *  line breaks (a greeting plus a line, a sign-off) keeps its lines. */
export function parseDoc(text: string): ToneDoc {
  return text
    .trim()
    .split(/\n\s*\n/)
    .map((block) => block.trim())
    .filter(Boolean)
    .map((block) =>
      block.includes("\n")
        ? { segments: block.split("\n").map((l) => l.trim()).filter(Boolean), lines: true }
        : {
            segments: (block.match(/[^.!?]+(?:[.!?]+["')\]]*|$)/g) ?? [block])
              .map((s) => s.trim())
              .filter(Boolean),
          },
    );
}

const words = (text: string) => text.split(/\s+/).filter(Boolean);
const norm = (word: string) => word.toLowerCase().replace(/[^\p{L}\p{N}$]/gu, "");

/** Which words in `doc` are new compared with `original`: a word-level
 *  longest common subsequence over the whole text, one flag per word in the
 *  doc's shape. Fine for an email of a few hundred words. */
export function diffDoc(original: ToneDoc, doc: ToneDoc): boolean[][][] {
  const a = original.flatMap((p) => p.segments.flatMap(words)).map(norm);
  const shape = doc.map((p) => p.segments.map(words));
  const b = shape.flat(2).map(norm);
  const cols = b.length + 1;
  const table = new Uint16Array((a.length + 1) * cols);
  for (let i = a.length - 1; i >= 0; i--)
    for (let j = b.length - 1; j >= 0; j--)
      table[i * cols + j] =
        a[i] === b[j]
          ? table[(i + 1) * cols + j + 1] + 1
          : Math.max(table[(i + 1) * cols + j], table[i * cols + j + 1]);
  const added = new Array<boolean>(b.length).fill(true);
  for (let i = 0, j = 0; i < a.length && j < b.length; ) {
    if (a[i] === b[j]) {
      added[j] = false;
      i++;
      j++;
    } else if (table[(i + 1) * cols + j] >= table[i * cols + j + 1]) i++;
    else j++;
  }
  let k = 0;
  return shape.map((p) => p.map((seg) => seg.map(() => added[k++])));
}

export const wordCount = (doc: ToneDoc) =>
  doc.reduce((n, p) => n + p.segments.reduce((m, s) => m + words(s).length, 0), 0);

/** The brief sent to `ai_draft` (with the original as the current draft). The
 *  greeting follows formality: "Hi Ana," / "Hello Ana," / "Dear Ms. Moreau,". */
export function instructionsFor(s: ToneSettings): string {
  const formality = [
    "casual and conversational; greet with 'Hi <first name>,'",
    "neutral and plain; greet with 'Hi <first name>,' or 'Hello <first name>,'",
    "formal and polished, without contractions; greet with 'Dear <first name> <last name>,' (or 'Dear <title> <last name>,' when their title is known)",
  ][s.formality];
  const detail = [
    "as short as possible while keeping every point",
    "about the same length",
    "more detailed, adding useful context from the thread",
  ][s.detail];
  const voice = s.voice === "neutral" ? "" : ` Use a ${s.voice} voice.`;
  return `Rewrite this message in a new tone. Make it ${formality}. Make it ${detail}.${voice} Keep every fact, number, date and name, and keep the closing line if there is one. Return plain text with the same paragraph breaks.`;
}
