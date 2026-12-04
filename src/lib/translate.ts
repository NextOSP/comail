import { create } from "zustand";
import i18n from "../i18n";
import { call } from "../ipc/commands";
import { errorMessage } from "../ipc/errors";
import { updateSettings } from "../queries/settings";
import { subscribeEvent } from "../ipc/events";
import type { MessageDetail, Settings } from "../ipc/types";
import { splitQuotedTail } from "./quotes";
import { htmlToText } from "./richtext";

/** Languages offered in the "Translate to" pickers, as BCP-47 codes. */
export const TRANSLATE_LANGUAGES = [
  "en", "es", "fr", "de", "it", "pt", "nl", "sv", "pl", "uk", "ru", "tr",
  "ar", "hi", "th", "vi", "id", "ja", "ko", "zh-Hans", "zh-Hant",
] as const;

/** "fr-CA" → "fr"; Chinese keeps its script ("zh-Hans") since the two read differently. */
export function baseLanguage(code: string): string {
  const [lang, second] = code.split(/[-_]/);
  const l = lang.toLowerCase();
  if (l === "zh") return /hant|tw|hk|mo/i.test(second ?? "") ? "zh-Hant" : "zh-Hans";
  return l;
}

export const sameLanguage = (a: string, b: string) => baseLanguage(a) === baseLanguage(b);

/** A language's name, in `locale` (default: the app language). Falls back to the code. */
export function languageName(code: string, locale = i18n.language): string {
  try {
    return new Intl.DisplayNames([locale], { type: "language" }).of(code) ?? code;
  } catch {
    return code;
  }
}

/** The language mail is translated into: the saved choice, else the app's. */
export function translateTarget(settings: Settings | undefined): string {
  return settings?.translateTarget || baseLanguage(i18n.language || "en");
}

/** The readable text of a message without its quoted tail (what we translate
 *  and detect on). */
export function messagePlainText(m: MessageDetail): string {
  const raw = m.textBody ?? (m.htmlBody ? htmlToText(m.htmlBody) : m.snippet);
  const [visible] = splitQuotedTail(raw ?? "");
  return (visible || raw || "").replace(/\r\n/g, "\n").replace(/\n{3,}/g, "\n\n").trim();
}

// --------------------------------------------------------------- detection

const detected = new Map<number, Promise<{ code: string; confidence: number } | null>>();

/** On-device detection (no AI call), cached per message. */
export function detectMessageLanguage(m: MessageDetail) {
  let hit = detected.get(m.id);
  if (!hit) {
    const text = messagePlainText(m);
    hit = text.length < 24 ? Promise.resolve(null) : call("detect_language", { text }).catch(() => null);
    detected.set(m.id, hit);
  }
  return hit;
}

// ------------------------------------------------------------- translation

export type TranslationPhase = "translating" | "done" | "error";

export interface MessageTranslation {
  target: string;
  phase: TranslationPhase;
  /** The translation so far (streams in). */
  text: string;
  source: string | null;
  /** "on_device" or the model id, once known. */
  engine: string | null;
  error: string | null;
  /** The reader flipped back to the original. */
  showOriginal: boolean;
  requestId: string;
}

interface TranslationState {
  entries: Record<number, MessageTranslation>;
  /** Messages whose "Translate?" offer was dismissed this session. */
  dismissed: Record<number, true>;
}

export const useTranslations = create<TranslationState>(() => ({
  entries: {},
  dismissed: {},
}));

/** Whether mail in `language` should get no Translate offer (Settings ›
 *  Don't translate). */
export function neverTranslates(settings: Settings | undefined, language: string): boolean {
  return (settings?.translateNever ?? []).some((code) => sameLanguage(code, language));
}

// "Never offer" used to be kept in this browser's storage; move it into the
// settings once, so it shows (and can be undone) in Settings.
const LEGACY_NEVER_KEY = "comail:translate-never";
try {
  const legacy: unknown = JSON.parse(localStorage.getItem(LEGACY_NEVER_KEY) ?? "[]");
  if (Array.isArray(legacy) && legacy.length > 0) {
    const codes = legacy.filter((x): x is string => typeof x === "string");
    void updateSettings((cur) => ({
      translateNever: [...new Set([...(cur.translateNever ?? []), ...codes.map(baseLanguage)])],
    })).then((ok) => {
      if (ok) localStorage.removeItem(LEGACY_NEVER_KEY);
    });
  } else if (Array.isArray(legacy)) {
    localStorage.removeItem(LEGACY_NEVER_KEY);
  }
} catch {
  /* nothing to move */
}

const patch = (id: number, next: Partial<MessageTranslation>) =>
  useTranslations.setState((s) => {
    const cur = s.entries[id];
    return cur ? { entries: { ...s.entries, [id]: { ...cur, ...next } } } : s;
  });

/** Translations already finished, per message and target, so switching back is instant. */
const finished = new Map<string, { text: string; source: string | null; engine: string }>();

/** Translate a message into `target`, streaming into the store. */
export async function translateMessage(m: MessageDetail, target: string, source?: string | null): Promise<void> {
  const key = `${m.id}:${target}`;
  const ready = finished.get(key);
  const requestId = crypto.randomUUID();
  const base: MessageTranslation = {
    target,
    phase: "translating",
    text: "",
    source: source ?? null,
    engine: null,
    error: null,
    showOriginal: false,
    requestId,
  };
  if (ready) {
    useTranslations.setState((s) => ({
      entries: { ...s.entries, [m.id]: { ...base, ...ready, phase: "done" } },
    }));
    return;
  }
  useTranslations.setState((s) => ({ entries: { ...s.entries, [m.id]: base } }));
  const current = () => useTranslations.getState().entries[m.id]?.requestId === requestId;

  let streamed = "";
  let frame = 0;
  const unlisten = await subscribeEvent("ai:translate:token", (e) => {
    if (e.requestId !== requestId || !current()) return;
    streamed += e.delta;
    if (!frame)
      frame = requestAnimationFrame(() => {
        frame = 0;
        if (current()) patch(m.id, { text: streamed });
      });
  });
  try {
    const result = await call("ai_translate", {
      text: messagePlainText(m),
      target,
      targetName: languageName(target, "en"),
      source: source ?? null,
      requestId,
    });
    if (frame) cancelAnimationFrame(frame);
    if (!current()) return;
    const text = result.text.trim();
    if (!text) throw new Error(i18n.t("thread:translate.empty"));
    finished.set(key, { text, source: result.source, engine: result.engine });
    patch(m.id, { phase: "done", text, source: result.source, engine: result.engine });
  } catch (err) {
    if (frame) cancelAnimationFrame(frame);
    if (current()) patch(m.id, { phase: "error", error: errorMessage(err), text: "" });
  } finally {
    unlisten();
  }
}

export function setShowOriginal(id: number, showOriginal: boolean) {
  patch(id, { showOriginal });
}

/** Back to the original for good (closes the translation bar). */
export function clearTranslation(id: number) {
  useTranslations.setState((s) => {
    const { [id]: _gone, ...rest } = s.entries;
    return { entries: rest };
  });
}

export function dismissOffer(id: number) {
  useTranslations.setState((s) => ({ dismissed: { ...s.dismissed, [id]: true } }));
}

/** Add `language` to Settings › Don't translate. */
export function neverOfferFor(language: string) {
  const lang = baseLanguage(language);
  return updateSettings((cur) =>
    neverTranslates(cur, lang) ? null : { translateNever: [...(cur.translateNever ?? []), lang] },
  );
}

/** The ⌘K command: translate the message, or flip an existing translation. */
export function toggleMessageTranslation(m: MessageDetail, settings: Settings | undefined) {
  const entry = useTranslations.getState().entries[m.id];
  if (entry && entry.phase !== "error") {
    setShowOriginal(m.id, !entry.showOriginal);
    return;
  }
  void translateMessage(m, translateTarget(settings));
}
