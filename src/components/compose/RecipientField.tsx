import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { useTranslation } from "react-i18next";
import { call } from "../../ipc/commands";
import type { Address } from "../../ipc/types";
import { addressName } from "../../lib/format";
import { useBetaUi } from "../../lib/betaUi";
import { overlayExit } from "../../lib/exitAnimation";
import { resolveRecipient, type RecipientSlot } from "../../lib/recipients";
import { Avatar } from "../inbox/Avatar";
import { Icon } from "../ui/Icon";
import c from "./compose.module.css";

export function RecipientField({
  label,
  value,
  onChange,
  autoFocus,
  accountId,
  slot,
  dropTarget,
  dragging,
  onChipPointerDown,
  onPendingChange,
  registerInput,
}: {
  label: string;
  value: Address[];
  onChange: (v: Address[]) => void;
  autoFocus?: boolean;
  /** Scope contact suggestions to this account; undefined shows all accounts. */
  accountId?: number;
  /** Which field this is, so a dragged chip knows where it landed. */
  slot: RecipientSlot;
  /** A chip from another field is hovering over this one. */
  dropTarget: boolean;
  /** Address of the chip being dragged out of this field. */
  dragging: string | null;
  onChipPointerDown: (e: PointerEvent, address: Address) => void;
  onPendingChange: (value: string) => void;
  registerInput: (input: HTMLInputElement | null) => void;
}) {
  const { t } = useTranslation();
  const [input, setInput] = useState("");
  const [result, setResult] = useState<{ query: string; accountId?: number; items: Address[] } | null>(null);
  const [cursor, setCursor] = useState<number | null>(null);
  const [focused, setFocused] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const beta = useBetaUi();
  const suggestions = result?.accountId === accountId && result?.query === input.trim() ? result.items : [];

  // Debounced contact autocomplete.
  useEffect(() => {
    const q = input.trim();
    if (!q) return;
    let cancelled = false;
    const t = setTimeout(() => {
      void call("list_contacts", { prefix: q, accountId, limit: 6 }).then((hits) => {
        if (!cancelled) {
          setResult({ query: q, accountId, items: hits.filter((h) => !value.some((v) => v.email === h.email)) });
        }
      });
    }, 150);
    return () => {
      cancelled = true;
      clearTimeout(t);
    };
  }, [input, value, accountId]);

  const updateInput = (value: string) => {
    setInput(value);
    onPendingChange(value);
    setCursor(null);
  };

  const commit = (a: Address) => {
    if (!value.some((v) => v.email.toLowerCase() === a.email.toLowerCase())) {
      onChange([...value, a]);
    }
    updateInput("");
  };

  const commitRaw = (acceptFirst: boolean) => {
    const address = resolveRecipient(input, suggestions, cursor, acceptFirst);
    if (!address) return false;
    commit(address);
    return true;
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowDown" && suggestions.length > 0) {
      e.preventDefault();
      setCursor((c) => Math.min(suggestions.length - 1, (c ?? 0) + 1));
    } else if (e.key === "ArrowUp" && suggestions.length > 0) {
      e.preventDefault();
      setCursor((c) => Math.max(0, (c ?? 0) - 1));
    } else if (e.key === "Enter" || e.key === ",") {
      if (input.trim()) {
        e.preventDefault();
        commitRaw(!e.metaKey && !e.ctrlKey && !e.altKey);
      }
    } else if (e.key === "Tab" && !e.shiftKey && input.trim()) {
      if (commitRaw(true)) e.preventDefault();
    } else if (e.key === "Backspace" && input === "" && value.length > 0) {
      onChange(value.slice(0, -1));
    }
  };

  if (beta) {
    // BETA: kit tag-input look (pill tags in one bordered control) with the
    // same contact autocomplete and keys as the classic field.
    const menuOpen = focused && suggestions.length > 0;
    return (
      <div className={c.field}>
        <div
          className={c.control}
          data-recipient-slot={slot}
          data-drop-target={dropTarget || undefined}
          onMouseDown={(e) => {
            // Clicking the control's padding focuses the text input.
            if (e.target === e.currentTarget) {
              e.preventDefault();
              inputRef.current?.focus();
            }
          }}
        >
          <span className={c.fieldLabel}>{label}</span>
          {value.map((a) => (
            <span
              key={a.email}
              className={c.tag}
              title={a.email}
              data-dragging={dragging === a.email || undefined}
              onPointerDown={(e) => onChipPointerDown(e, a)}
            >
              <span className={c.tagLabel}>{addressName(a)}</span>
              <button
                type="button"
                className={c.remove}
                onClick={() => onChange(value.filter((v) => v.email !== a.email))}
                tabIndex={-1}
                aria-label={t("compose:removeNamed", { name: a.email })}
              >
                <Icon name="close" size={12} />
              </button>
            </span>
          ))}
          <input
            ref={(node) => { inputRef.current = node; registerInput(node); }}
            value={input}
            autoFocus={autoFocus}
            aria-label={label}
            role="combobox"
            aria-expanded={menuOpen}
            aria-autocomplete="list"
            onChange={(e) => updateInput(e.target.value)}
            onFocus={() => setFocused(true)}
            onBlur={() => {
              setFocused(false);
              commitRaw(false);
            }}
            onKeyDown={onKeyDown}
            className={c.input}
            placeholder={value.length === 0 ? t("compose:recipientPlaceholder") : ""}
            spellCheck={false}
          />
        </div>
        {menuOpen && (
          <div ref={overlayExit} className={`co-pop-in ${c.menu} ${c.menuBelow}`} role="listbox" aria-label={label}>
            {suggestions.map((s, i) => (
              <button
                key={s.email}
                type="button"
                role="option"
                aria-selected={i === (cursor ?? 0)}
                data-active={i === (cursor ?? 0) || undefined}
                className={c.option}
                onMouseDown={(e) => {
                  e.preventDefault();
                  commit(s);
                  inputRef.current?.focus();
                }}
                onMouseMove={() => setCursor(i)}
              >
                <Avatar address={s} size={22} />
                <span className={c.optionName}>{addressName(s)}</span>
                <span className={c.optionSub}>{s.email}</span>
              </button>
            ))}
          </div>
        )}
      </div>
    );
  }

  return (
    <div
      className={`co-hairline-b relative flex min-h-9 flex-wrap items-center gap-1.5 py-1.5 ${
        dropTarget ? "bg-accent/10" : ""
      }`}
      data-recipient-slot={slot}
    >
      <span className="w-8 shrink-0 text-sm text-ink-faint">{label}</span>
      {value.map((a) => (
        <span
          key={a.email}
          className={`co-chip !py-0.5 cursor-grab select-none ${dragging === a.email ? "opacity-40" : ""}`}
          onPointerDown={(e) => onChipPointerDown(e, a)}
        >
          {addressName(a)}
          <button
            className="text-ink-faint hover:text-danger"
            onClick={() => onChange(value.filter((v) => v.email !== a.email))}
            tabIndex={-1}
            aria-label={t("compose:removeNamed", { name: a.email })}
          >
            ✕
          </button>
        </span>
      ))}
      <input
        ref={(node) => { inputRef.current = node; registerInput(node); }}
        value={input}
        autoFocus={autoFocus}
        onChange={(e) => updateInput(e.target.value)}
        onFocus={() => setFocused(true)}
        onBlur={() => {
          setFocused(false);
          commitRaw(false);
        }}
        onKeyDown={onKeyDown}
        className="min-w-32 flex-1 bg-transparent text-base text-ink outline-none placeholder:text-ink-faint"
        placeholder={value.length === 0 ? t("compose:recipientPlaceholder") : ""}
        spellCheck={false}
      />
      {focused && suggestions.length > 0 && (
        <div
          ref={overlayExit}
          className="co-pop-in absolute top-full left-8 z-10 mt-1 min-w-72 rounded-card border border-hairline bg-bg1 p-1 shadow-elev-2"
        >
          {suggestions.map((s, i) => (
            <button
              key={s.email}
              className={`flex w-full items-baseline gap-2 rounded-control px-2.5 py-1.5 text-left ${
                i === (cursor ?? 0) ? "bg-[var(--selected-bg)]" : "hover:bg-bg2"
              }`}
              onMouseDown={(e) => {
                e.preventDefault();
                commit(s);
                inputRef.current?.focus();
              }}
              onMouseMove={() => setCursor(i)}
            >
              <span className="text-base text-ink">{addressName(s)}</span>
              <span className="truncate text-xs text-ink-faint">{s.email}</span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
