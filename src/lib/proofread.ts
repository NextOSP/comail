import i18n from "../i18n";
import { call } from "../ipc/commands";

const EMBEDDED = /data:[\w.+-]+\/[\w.+-]+(?:;[\w.=-]+)*,[^"')<>\s]*/gi;
const PLACE = /kept-picture-(\d+)-/g;

/**
 * Take the pictures written into an email's HTML out of it. One logo in a signature can be a million
 * characters, and none of them are words. `putBack` returns null when a picture's place is gone.
 */
export function setPicturesAside(html: string): { text: string; putBack: (edited: string) => string | null } {
  const kept: string[] = [];
  const text = html.replace(EMBEDDED, (data) => `kept-picture-${kept.push(data) - 1}-`);
  return {
    text,
    putBack: (edited) => {
      const seen = new Set<number>();
      const whole = edited.replace(PLACE, (place, n: string) => {
        const data = kept[Number(n)];
        if (data === undefined) return place;
        seen.add(Number(n));
        return data;
      });
      return seen.size === kept.length ? whole : null;
    },
  };
}

/** Have the AI correct an email's text; its pictures stay here and in place. */
export async function proofread(body: string): Promise<string> {
  const { text, putBack } = setPicturesAside(body);
  const fixed = putBack((await call("ai_proofread", { body: text })).trim());
  if (fixed === null) throw new Error(i18n.t("compose:proofreadLostPicture"));
  return fixed;
}
