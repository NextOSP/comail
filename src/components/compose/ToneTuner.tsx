import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { ReactNode } from "react";
import { AnimatePresence, animate, motion, useReducedMotion } from "motion/react";
import type { AnimationPlaybackControls } from "motion/react";
import { useTranslation } from "react-i18next";
import { errorMessage } from "../../ipc/errors";
import { MOD_LABEL } from "../../lib/format";
import { motionTokens } from "../kit/motion-tokens";
import { Switch as KitSwitch } from "../kit/switch/switch";
import { TextShimmer } from "../kit/text-shimmer/text-shimmer";
import { Button, IconButton } from "../ui/Button";
import { Icon, type IconName } from "../ui/Icon";
import {
  diffDoc,
  docText,
  instructionsFor,
  parseDoc,
  sameSettings,
  toneOriginal,
  tonePresets,
  wordCount,
  type ToneDoc,
  type ToneLevel,
  type ToneSettings,
  type ToneVoice,
} from "./toneDoc";
import s from "./ToneTuner.module.css";

const enterEase = [...motionTokens.ease.enter] as [number, number, number, number];
const exitEase = [...motionTokens.ease.standard] as [number, number, number, number];
const DEBOUNCE_MS = 260;
const presetIcon: Record<Exclude<ToneVoice, "neutral">, IconName> = {
  friendly: "thumbUp",
  confident: "check",
  empathetic: "users",
};

type Phase = "idle" | "rewriting" | "done" | "error";
type Seg = { text: string; added: boolean[] };

const words = (text: string) => text.split(/\s+/).filter(Boolean);

/** Consecutive new words share one highlight, spaces included. */
function runsOf(text: string, added: boolean[]) {
  const parts: { text: string; added: boolean }[] = [];
  words(text).forEach((word, i) => {
    const isNew = added[i] ?? false;
    if (i > 0) {
      const last = parts[parts.length - 1];
      if (!last.added || isNew) last.text += " ";
      else parts.push({ text: " ", added: false });
    }
    const last = parts[parts.length - 1];
    if (last && last.added === isNew) last.text += word;
    else parts.push({ text: word, added: isNew });
  });
  return parts;
}

/** One sentence: when its words change it fades out, swaps while invisible
 *  and fades back in. Every changed sentence swaps on the same frame, so the
 *  paragraph reflows once, out of sight. Unchanged sentences never move. */
function Segment({ seg, lead, block, reduced }: { seg: Seg; lead: boolean; block?: boolean; reduced: boolean }) {
  const ref = useRef<HTMLSpanElement>(null);
  const [shown, setShown] = useState(seg);
  const latest = useRef(seg);
  const anim = useRef<AnimationPlaybackControls | undefined>(undefined);
  const stage = useRef<"out" | "in" | null>(null);
  // Same words with new highlight flags: take them now; the tint eases in CSS.
  if (seg.text === shown.text && seg !== shown) setShown(seg);

  useEffect(() => {
    latest.current = seg;
  });

  useEffect(() => {
    const node = ref.current;
    if (!node || reduced) return;
    if (seg.text === shown.text) {
      if (stage.current === "out") {
        anim.current?.stop();
        stage.current = null;
        anim.current = animate(node, { opacity: 1 }, { duration: motionTokens.duration.fast, ease: enterEase });
      }
      return;
    }
    let cancelled = false;
    anim.current?.stop();
    stage.current = "out";
    const out = animate(node, { opacity: 0 }, { duration: motionTokens.duration.instant, ease: exitEase });
    anim.current = out;
    void out.then(() => {
      if (!cancelled && stage.current === "out") {
        stage.current = "in";
        setShown(latest.current);
      }
    });
    return () => {
      cancelled = true;
    };
  }, [seg.text, shown.text, reduced]);

  useLayoutEffect(() => {
    const node = ref.current;
    if (stage.current !== "in" || !node) return;
    stage.current = null;
    anim.current?.stop();
    anim.current = animate(node, { opacity: [0, 1] }, { duration: motionTokens.duration.fast, ease: enterEase });
  }, [shown.text]);

  useEffect(() => () => anim.current?.stop(), []);

  const visible = reduced ? seg : shown;
  return (
    <span ref={ref} className={`${s.segment} ${block ? s.line : ""}`}>
      {lead && visible.text ? " " : null}
      {runsOf(visible.text, visible.added).map((run, i) =>
        run.added ? (
          <mark key={i} className={s.ins}>
            {run.text}
          </mark>
        ) : (
          <span key={i}>{run.text}</span>
        ),
      )}
    </span>
  );
}

/** Keeps the segment object stable while its text and flags are unchanged, so
 *  a parent render never restarts a fade. */
function SegmentSlot({ text, added = [], lead, block, reduced }: { text: string; added?: boolean[]; lead: boolean; block?: boolean; reduced: boolean }) {
  const key = added.map((f) => (f ? 1 : 0)).join("");
  const seg = useMemo(() => ({ text, added: key.split("").map((f) => f === "1") }), [text, key]);
  return <Segment seg={seg} lead={lead} block={block} reduced={reduced} />;
}

function Paragraphs({ doc, flags, reduced }: { doc: ToneDoc; flags?: boolean[][][]; reduced: boolean }) {
  return (
    <>
      {doc.map((p, pi) => (
        <p key={pi} className={s.paragraph}>
          {p.segments.map((text, si) =>
            flags ? (
              <SegmentSlot key={si} text={text} added={flags[pi]?.[si]} lead={!p.lines && si > 0} block={p.lines} reduced={reduced} />
            ) : (
              <span key={si} className={p.lines ? s.line : undefined}>
                {!p.lines && si > 0 && text ? " " : null}
                {text}
              </span>
            ),
          )}
        </p>
      ))}
    </>
  );
}

/** Eases the text area to its new height after a rewrite. Width changes cut. */
function useAutoHeight(reduced: boolean) {
  const outer = useRef<HTMLDivElement>(null);
  const inner = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const box = outer.current;
    const content = inner.current;
    if (!box || !content || typeof ResizeObserver === "undefined") return;
    let height = content.offsetHeight;
    let width = content.offsetWidth;
    let controls: AnimationPlaybackControls | undefined;
    const release = () => {
      box.style.height = "";
      box.style.overflow = "";
      controls = undefined;
    };
    const observer = new ResizeObserver(() => {
      const nextHeight = content.offsetHeight;
      const nextWidth = content.offsetWidth;
      const resized = nextWidth !== width;
      width = nextWidth;
      if (nextHeight === height) return;
      const from = controls ? box.getBoundingClientRect().height : height;
      height = nextHeight;
      controls?.stop();
      if (reduced || resized) return release();
      box.style.overflow = "hidden";
      controls = animate(box, { height: [from, nextHeight] }, { ...motionTokens.spring.smooth, onComplete: release });
    });
    observer.observe(content);
    return () => {
      observer.disconnect();
      controls?.stop();
    };
  }, [reduced]);
  return { outer, inner };
}

function Crossfade({ id, children, className, reduced }: { id: string; children: ReactNode; className?: string; reduced: boolean }) {
  return (
    <span className={`${s.fadeStack} ${className ?? ""}`}>
      <AnimatePresence initial={false}>
        <motion.span
          key={id}
          className={s.fadeItem}
          initial={{ opacity: 0 }}
          animate={{ opacity: 1, transition: { duration: reduced ? 0 : motionTokens.duration.fast, ease: enterEase } }}
          exit={{ opacity: 0, transition: { duration: reduced ? 0 : motionTokens.duration.instant, ease: exitEase } }}
        >
          {children}
        </motion.span>
      </AnimatePresence>
    </span>
  );
}

/** A three-step slider: a native range input (arrow keys, Home/End and the
 *  spoken level come for free) with the level names under it. */
function LevelSlider({
  label,
  levels,
  value,
  onChange,
}: {
  label: string;
  levels: [string, string, string];
  value: ToneLevel;
  onChange: (v: ToneLevel) => void;
}) {
  return (
    <label className={s.slider}>
      <span className={s.sliderLabel}>{label}</span>
      <input
        type="range"
        min={0}
        max={2}
        step={1}
        value={value}
        aria-valuetext={levels[value]}
        className={s.range}
        style={{ ["--fill" as string]: `${value * 50}%` }}
        onChange={(e) => onChange(Number(e.target.value) as ToneLevel)}
      />
      <span className={s.marks} aria-hidden="true">
        {levels.map((l, i) => (
          <span key={l} data-on={i === value || undefined}>
            {l}
          </span>
        ))}
      </span>
    </label>
  );
}

export interface ToneTunerProps {
  /** The draft to tune (plain text); the source of every rewrite. */
  text: string;
  /** Calls the model with the original text and an instruction; resolves to the rewrite. */
  rewrite: (args: { text: string; instructions: string }) => Promise<string>;
  /** Model named while a rewrite runs. */
  model: string;
  /** Replace the reply body with this version. */
  onApply: (text: string) => void;
  onClose: () => void;
}

/**
 * Tune the tone of the reply you have: voice chips and two sliders
 * (formality, detail) drive a debounced rewrite of the original; each changed
 * sentence crossfades in place, new words can be highlighted, and Apply puts
 * the version into the reply.
 */
export function ToneTuner({ text, rewrite, model, onApply, onClose }: ToneTunerProps) {
  const { t } = useTranslation();
  const reduced = useReducedMotion() ?? false;
  const [settings, setSettings] = useState<ToneSettings>(toneOriginal);
  const key = `${settings.formality}${settings.detail}${settings.voice}`;
  const original = useMemo(() => parseDoc(text), [text]);
  const [doc, setDoc] = useState<ToneDoc>(original);
  const [applied, setApplied] = useState(settings);
  const [phase, setPhase] = useState<Phase>("idle");
  const [error, setError] = useState("");
  const [attempt, setAttempt] = useState(0);
  const [showChanges, setShowChanges] = useState(true);
  const [seenKey, setSeenKey] = useState(key);
  // A new setting reads as "Rewriting" on the same frame, before the debounce.
  if (key !== seenKey) {
    setSeenKey(key);
    setPhase("rewriting");
  }

  const live = useRef({ rewrite, original, settings });
  useEffect(() => {
    live.current = { rewrite, original, settings };
  });

  const mounted = useRef(false);
  useEffect(() => {
    if (!mounted.current) {
      mounted.current = true;
      return;
    }
    let cancelled = false;
    const timer = window.setTimeout(async () => {
      const { rewrite: run, original: source, settings: next } = live.current;
      // Back to the starting point: show the original, no model call.
      if (sameSettings(next, toneOriginal)) {
        setDoc(source);
        setApplied(next);
        setPhase("idle");
        return;
      }
      try {
        const result = parseDoc(await run({ text: docText(source), instructions: instructionsFor(next) }));
        if (cancelled) return;
        if (!result.length) throw new Error(t("compose:tone.emptyResult"));
        setDoc(result);
        setApplied(next);
        setPhase("done");
      } catch (err) {
        if (cancelled) return;
        setError(errorMessage(err));
        setPhase("error");
      }
    }, DEBOUNCE_MS);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [key, attempt, t]);

  const flags = useMemo(() => diffDoc(original, doc), [original, doc]);
  const changed = flags.flat(2).filter(Boolean).length;
  const count = wordCount(doc);
  const { outer, inner } = useAutoHeight(reduced);

  const formality: [string, string, string] = [t("compose:tone.casual"), t("compose:tone.neutral"), t("compose:tone.formal")];
  const detail: [string, string, string] = [t("compose:tone.concise"), t("compose:tone.balanced"), t("compose:tone.detailed")];
  const describe = (v: ToneSettings) =>
    [v.voice === "neutral" ? null : t(`compose:tone.voice_${v.voice}`), formality[v.formality], detail[v.detail]]
      .filter(Boolean)
      .join(", ")
      .toLowerCase();

  const status =
    phase === "rewriting"
      ? { icon: "busy", label: t("compose:tone.rewriting", { model: model || "AI" }) }
      : phase === "error"
        ? { icon: "error", label: t("compose:tone.failed") }
        : phase === "done"
          ? { icon: "done", label: t("compose:tone.rewritten"), meta: describe(applied) }
          : { icon: "idle", label: t("compose:tone.original") };
  const announcement =
    phase === "done"
      ? `${t("compose:tone.rewritten")}: ${describe(applied)}.`
      : phase === "error"
        ? `${t("compose:tone.failed")}. ${error}`
        : "";

  const update = (next: ToneSettings) => setSettings(next);
  const canApply = phase === "done";

  return (
    <section
      className={`co-fade-in ${s.root}`}
      data-changes={showChanges || undefined}
      data-phase={phase}
      aria-label={t("compose:tone.title")}
      data-testid="tone-tuner"
      onKeyDown={(e) => {
        if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
          // ⌘↵ sends everywhere else in the composer; in here it applies.
          e.preventDefault();
          e.stopPropagation();
          if (canApply) onApply(docText(doc));
        } else if (e.key === "Escape") {
          e.stopPropagation();
          onClose();
        }
      }}
    >
      <div className={s.head}>
        <span className={s.title}>
          <Icon name="sparkle" size={13} className={s.titleIcon} />
          {t("compose:tone.title")}
        </span>
        <span className={s.counts} aria-hidden="true">
          <span className={s.changed} data-on={showChanges && changed > 0 ? "" : undefined}>
            <i className={s.swatch} />
            {t("compose:tone.changed", { count: changed })}
          </span>
          <span>{t("compose:tone.words", { count })}</span>
        </span>
        <IconButton icon="close" size="xs" label={t("compose:tone.close")} onClick={onClose} />
      </div>

      <div ref={outer}>
        <div ref={inner} className={s.body}>
          <div className={s.text} aria-label={t("compose:tone.message")}>
            <Paragraphs doc={doc} flags={flags} reduced={reduced} />
          </div>
        </div>
      </div>

      <div className={s.controls}>
        <div className={s.presets} role="group" aria-label={t("compose:tone.voice")}>
          {tonePresets.map((p) => {
            const active = settings.voice === p.voice;
            return (
              <button
                key={p.voice}
                type="button"
                className={s.chip}
                aria-pressed={active}
                onClick={() =>
                  update(active ? { ...settings, voice: "neutral" } : { voice: p.voice, formality: p.formality, detail: p.detail })
                }
              >
                <Icon name={presetIcon[p.voice]} size={13} className={s.chipIcon} />
                <span className={s.chipLabel}>{t(`compose:tone.voice_${p.voice}`)}</span>
              </button>
            );
          })}
        </div>
        <div className={s.sliders}>
          <LevelSlider
            label={t("compose:tone.formality")}
            levels={formality}
            value={settings.formality}
            onChange={(formality) => update({ ...settings, formality })}
          />
          <LevelSlider
            label={t("compose:tone.detail")}
            levels={detail}
            value={settings.detail}
            onChange={(detail) => update({ ...settings, detail })}
          />
        </div>
      </div>

      <div className={s.foot}>
        <div className={s.status} data-icon={status.icon}>
          <Crossfade id={status.icon} className={s.statusIcon} reduced={reduced}>
            {status.icon === "busy" ? (
              <Icon name="sparkle" size={13} />
            ) : status.icon === "done" ? (
              <Icon name="check" size={13} />
            ) : status.icon === "error" ? (
              <Icon name="alert" size={13} />
            ) : (
              <Icon name="edit" size={13} />
            )}
          </Crossfade>
          <Crossfade id={`${status.label}${status.meta ?? ""}`} className={s.statusText} reduced={reduced}>
            {status.icon === "busy" ? (
              <TextShimmer className={s.statusLabel}>{status.label}</TextShimmer>
            ) : (
              <span className={s.statusLabel}>
                {status.label}
                {status.meta ? <span className={s.statusMeta}>{status.meta}</span> : null}
              </span>
            )}
          </Crossfade>
          {phase === "error" && (
            <Button
              size="sm"
              variant="ghost"
              icon="refresh"
              onClick={() => {
                setPhase("rewriting");
                setAttempt((n) => n + 1);
              }}
            >
              {t("compose:tone.retry")}
            </Button>
          )}
        </div>
        <div className={s.actions}>
          <label className={s.switch}>
            <KitSwitch checked={showChanges} onCheckedChange={setShowChanges} aria-label={t("compose:tone.highlight")} />
            {t("compose:tone.changes")}
          </label>
          <Button size="sm" variant="primary" disabled={!canApply} title={t("compose:tone.applyTip", { kbd: `${MOD_LABEL}↵` })} onClick={() => onApply(docText(doc))}>
            {t("compose:tone.apply")}
          </Button>
        </div>
      </div>
      <span className={s.srOnly} role="status" aria-live="polite">
        {announcement}
      </span>
    </section>
  );
}
