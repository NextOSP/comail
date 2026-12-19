/** Reply and forward markers mail apps put before a subject, by language.
 *  Single letters ("R:", "I:") and words that carry meaning of their own
 *  ("Ref:") are left out: hiding those would hide part of a real subject. */
const PREFIXES = [
  "re", "fwd?", // English, and most apps whatever their language
  "aw", "wg", // German
  "tr", // French
  "rv", // Spanish
  "res", "enc", // Portuguese
  "rif", // Italian
  "antw", "doorst", // Dutch
  "sv", "vs", "vb", "vl", // Swedish, Danish, Norwegian, Finnish
  "odp", "pd", // Polish
  "ynt", "ilt", // Turkish
  "trả lời", "chuyển tiếp", // Vietnamese
  "回复", "答复", "转发", "回覆", "答覆", "轉寄", "轉發", // Chinese
  "返信", "転送", // Japanese
].join("|");

/** One or more markers: "Re: AW: Re[2]: ", "Re : ", "回复：". */
const LEADING = new RegExp(`^\\s*(?:(?:${PREFIXES})\\s*(?:\\[\\d+\\]|\\(\\d+\\))?\\s*[:：]\\s*)+`, "iu");
/** A mailing list's "[tag]", which can sit before the marker. */
const TAG = /^\s*(\[[^\]]{1,60}\])\s*/u;

/**
 * The subject to show: without the "Re:", "AW:", "Fwd:"… that pile up in a
 * long conversation (#248). For display only. The stored subject, and the one
 * replies are sent with, keep theirs, so threading is unaffected here and in
 * everyone else's mail app.
 */
export function displaySubject(subject: string | null | undefined): string {
  const raw = (subject ?? "").normalize("NFC");
  let rest = raw.replace(LEADING, "");
  const tag = TAG.exec(rest);
  if (tag) {
    const afterTag = rest.slice(tag[0].length);
    const clean = afterTag.replace(LEADING, "");
    if (clean !== afterTag) rest = `${tag[1]} ${clean}`;
  }
  // A subject that is nothing but "Re:" still has to show something.
  return rest.trim() || raw.trim();
}

/** The subject of a reply to `subject`; `add` puts the marker in front. */
export function replySubject(subject: string, add: (subject: string) => string): string {
  return /^\s*re\s*[:：]/i.test(subject) ? subject : add(subject);
}

/** The subject of a forward of `subject`; `add` puts the marker in front. */
export function forwardSubject(subject: string, add: (subject: string) => string): string {
  return /^\s*(?:fwd|tr|rv)\s*[:：]/i.test(subject) ? subject : add(subject);
}
