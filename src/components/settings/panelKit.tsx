// Shared building blocks for the management panels (Settings / Snippets / Splits).
// Generic controls live in components/ui and are re-exported here so panel
// code keeps one import site. Visual language: hairline borders, bg1 surface,
// elev-2 shadow, accent only for focus/selection.

import { useEffect, useId, useRef, useState, type ReactNode, type Ref } from "react";
import { useTranslation } from "react-i18next";
import { Button, buttonCls } from "../ui/Button";
import { Icon, type IconName } from "../ui/Icon";
import { Modal } from "../ui/Modal";
import { useBetaUi } from "../../lib/betaUi";
import { fx } from "./betaKit";

export { BusyLabel, Spinner } from "../ui/Spinner";
export {
  Checkbox,
  EmptyState,
  FormField,
  inputCls,
  SectionLabel,
  Segmented,
  Select,
  selectCls,
  Toggle,
} from "../ui/Field";
export { Button, IconButton, buttonCls } from "../ui/Button";

/** @deprecated use <Button variant="primary"> */
export const primaryBtnCls = buttonCls("primary", "md");
/** @deprecated use <Button variant="secondary"> */
export const ghostBtnCls = buttonCls("secondary", "md");

export function PanelShell({
  title,
  onClose,
  children,
  width = 560,
  tabs,
  sidebar,
  search,
}: {
  title: string;
  onClose: () => void;
  children: ReactNode;
  width?: number;
  /** Optional tab bar rendered below the header; stays fixed while the body scrolls. */
  tabs?: ReactNode;
  /** Optional left navigation. When present, it and the body scroll independently. */
  sidebar?: ReactNode;
  /** Optional search field rendered in the header row, right-aligned. */
  search?: ReactNode;
}) {
  const { t } = useTranslation();
  const beta = useBetaUi();
  const titleId = useId();
  if (beta) {
    return (
      <Modal
        onClose={onClose}
        labelledBy={titleId}
        manageFocus
        width={width}
        top="6vh"
        sheet
        className={`${fx.scope} flex max-h-[calc(100%-8vh)] flex-col overflow-hidden`}
        style={sidebar ? { height: "min(820px, 86%)", maxWidth: "calc(100% - 32px)", maxHeight: "92%" } : undefined}
      >
        <header className={fx.shellHeader}>
          <h2 id={titleId} className={fx.shellTitle}>{title}</h2>
          {search ? search : <span className={fx.shellHint}>{t("common:shortcutHelp.escToClose")}</span>}
        </header>
        {tabs && <div className={fx.shellTabs}>{tabs}</div>}
        {sidebar ? (
          <div className="flex min-h-0 flex-1">
            <aside className={fx.shellAside}>{sidebar}</aside>
            <div className={fx.shellBody}>{children}</div>
          </div>
        ) : (
          <div className={fx.shellBodySingle}>{children}</div>
        )}
      </Modal>
    );
  }
  return (
    <Modal
      onClose={onClose}
      labelledBy={titleId}
      manageFocus
      width={width}
      top="6vh"
      sheet
      className="flex max-h-[calc(100%-8vh)] flex-col overflow-hidden"
      // With a sidebar the panel holds one fixed height, so switching pages
      // (short Composing, long Shortcuts) never resizes or re-centers it.
      style={sidebar ? { height: "min(820px, 86vh)" } : undefined}
    >
      <header className="co-hairline-b flex shrink-0 items-center justify-between gap-4 px-5 py-3">
        <h2 id={titleId} className="shrink-0 text-md font-semibold text-ink">{title}</h2>
        {search ? (
          search
        ) : (
          <span className="text-xs text-ink-faint">{t("common:shortcutHelp.escToClose")}</span>
        )}
      </header>
      {tabs && <div className="co-hairline-b flex shrink-0 gap-1 px-4">{tabs}</div>}
      {sidebar ? (
        <div className="flex min-h-0 flex-1">
          <aside className="co-scroll-none w-[min(224px,33%)] shrink-0 overflow-y-auto border-r border-hairline bg-bg0/55 p-3">
            {sidebar}
          </aside>
          {/* Stable gutter keeps the content from shifting when its scrollbar
              appears, and gives that single bar clean breathing room. */}
          <div className="min-w-0 flex-1 overflow-y-auto p-7" style={{ scrollbarGutter: "stable" }}>
            {children}
          </div>
        </div>
      ) : (
        <div className="min-h-0 overflow-y-auto p-5">{children}</div>
      )}
    </Modal>
  );
}

/** A single tab button for a PanelShell `tabs` bar. */
export function PanelTab({
  active,
  onClick,
  children,
}: {
  active: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  const beta = useBetaUi();
  return (
    <button
      type="button"
      onClick={onClick}
      data-active={beta ? active : undefined}
      className={beta ? fx.tab : `-mb-px border-b-2 px-3 py-2 text-base transition-colors ${
        active
          ? "border-accent font-medium text-ink"
          : "border-transparent text-ink-faint hover:text-ink-muted"
      }`}
    >
      {children}
    </button>
  );
}

/** Top of a settings page: title, one-line description, optional actions. */
export function PageHeader({
  title,
  description,
  badge,
  actions,
  headingRef,
}: {
  title: ReactNode;
  description?: ReactNode;
  /** e.g. <AiBadge /> on AI pages */
  badge?: ReactNode;
  actions?: ReactNode;
  headingRef?: Ref<HTMLHeadingElement>;
}) {
  const beta = useBetaUi();
  if (beta) {
    return (
      <div className={fx.pageHeader}>
        <div className="min-w-0">
          <h2 ref={headingRef} tabIndex={headingRef ? -1 : undefined} className={fx.pageTitle}>
            {title}
            {badge}
          </h2>
          {description && <p className={fx.pageDescription}>{description}</p>}
        </div>
        {actions && <div className={fx.actions}>{actions}</div>}
      </div>
    );
  }
  return (
    <div className="mb-6 flex flex-wrap items-start justify-between gap-x-6 gap-y-3">
      <div className="min-w-0">
        <h2
          ref={headingRef}
          tabIndex={headingRef ? -1 : undefined}
          className="flex items-center gap-2 text-lg font-semibold tracking-tight text-ink"
        >
          {title}
          {badge}
        </h2>
        {description && <p className="mt-1 text-sm text-ink-muted">{description}</p>}
      </div>
      {actions && <div className="flex shrink-0 items-center gap-2">{actions}</div>}
    </div>
  );
}

/**
 * A titled card of settings. Children are usually SettingRows; direct children
 * get hairline dividers so rows never need their own borders.
 */
export function SettingsGroup({
  title,
  description,
  badge,
  actions,
  children,
  flush = false,
}: {
  title?: ReactNode;
  description?: ReactNode;
  badge?: ReactNode;
  actions?: ReactNode;
  children: ReactNode;
  /** No inner padding/dividers (for lists that render their own rows). */
  flush?: boolean;
}) {
  const beta = useBetaUi();
  if (beta) {
    return (
      <section className={fx.group}>
        {(title || actions) && (
          <div className={fx.groupHead}>
            <div className="min-w-0">
              {title && (
                <h3 className={fx.groupTitle}>
                  {title}
                  {badge}
                </h3>
              )}
              {description && <p className={fx.groupDescription}>{description}</p>}
            </div>
            {actions && <div className={fx.actions}>{actions}</div>}
          </div>
        )}
        <div className={`${fx.card} ${flush ? "" : fx.cardRows}`}>{children}</div>
      </section>
    );
  }
  return (
    <section className="mb-6">
      {(title || actions) && (
        <div className="mb-2 flex items-end justify-between gap-4">
          <div className="min-w-0">
            {title && (
              <h3 className="flex items-center gap-2 text-sm font-semibold text-ink">
                {title}
                {badge}
              </h3>
            )}
            {description && <p className="mt-1 text-xs text-ink-faint">{description}</p>}
          </div>
          {actions && <div className="flex shrink-0 items-center gap-2">{actions}</div>}
        </div>
      )}
      <div
        className={`rounded-card border border-hairline bg-bg1 ${
          flush ? "" : "divide-y divide-hairline [&>*]:px-4 [&>*]:py-3"
        }`}
      >
        {children}
      </div>
    </section>
  );
}

/** Setting row: label + optional hint on the left, control on the right. */
export function SettingRow({
  label,
  hint,
  children,
  stacked = false,
}: {
  label: ReactNode;
  hint?: ReactNode;
  children: ReactNode;
  /** Control on its own line under the label, for wide controls (swatch rows). */
  stacked?: boolean;
}) {
  const beta = useBetaUi();
  if (stacked) {
    return (
      <div>
        <div className={beta ? fx.settingLabel : "text-base text-ink"}>{label}</div>
        {hint && <div className={beta ? fx.settingHint : "mt-0.5 text-xs text-ink-faint"}>{hint}</div>}
        <div className="mt-3">{children}</div>
      </div>
    );
  }
  if (beta) {
    return (
      <div className={fx.settingRow}>
        <div className="min-w-0">
          <div className={fx.settingLabel}>{label}</div>
          {hint && <div className={fx.settingHint}>{hint}</div>}
        </div>
        <div className="shrink-0">{children}</div>
      </div>
    );
  }
  return (
    <div className="flex items-center justify-between gap-6">
      <div className="min-w-0">
        <div className="text-base text-ink">{label}</div>
        {hint && <div className="mt-0.5 text-xs text-ink-faint">{hint}</div>}
      </div>
      <div className="shrink-0">{children}</div>
    </div>
  );
}

/** Danger button with an inline confirm step that disarms after 3s. */
export function ConfirmButton({
  label,
  ariaLabel,
  confirmLabel,
  onConfirm,
  size = "sm",
  icon,
}: {
  label: string;
  /** Icon-only until armed (the label becomes its tooltip), e.g. "trash". */
  icon?: IconName;
  /** fuller accessible name for the unarmed state (e.g. "Delete GitHub") */
  ariaLabel?: string;
  confirmLabel: string;
  onConfirm: () => void;
  size?: "sm" | "md";
}) {
  const [armed, setArmed] = useState(false);
  const beta = useBetaUi();

  useEffect(() => {
    if (!armed) return;
    const t = setTimeout(() => setArmed(false), 3000);
    return () => clearTimeout(t);
  }, [armed]);

  return (
    <Button
      size={size}
      variant={icon && !armed ? "ghost" : "danger"}
      icon={armed ? undefined : icon}
      title={icon && !armed ? label : undefined}
      data-armed={armed || undefined}
      aria-label={armed ? undefined : ariaLabel ?? (icon ? label : undefined)}
      className={
        armed
          ? beta
            ? fx.dangerArmed
            : "border-danger bg-danger font-semibold text-on-accent hover:bg-danger"
          : icon
            ? "w-7 !px-0 hover:!text-danger"
            : ""
      }
      onClick={() => {
        if (armed) {
          setArmed(false);
          onConfirm();
        } else {
          setArmed(true);
        }
      }}
    >
      {armed ? confirmLabel : icon ? null : label}
    </Button>
  );
}

/** Token editor: each value renders as a removable pill with a text input to
 *  add more. Commits a token on comma, semicolon, newline, Enter, or blur, and
 *  splits pasted separated lists; Backspace on an empty input drops the last
 *  chip. Values are de-duplicated case-insensitively. */
export function ChipInput({
  values,
  onChange,
  placeholder,
  ariaLabel,
  removeLabel,
}: {
  values: string[];
  onChange: (next: string[]) => void;
  placeholder?: string;
  ariaLabel?: string;
  /** Accessible prefix for a chip's delete button, e.g. "Remove". */
  removeLabel?: string;
}) {
  const [draft, setDraft] = useState("");
  const inputRef = useRef<HTMLInputElement>(null);
  const beta = useBetaUi();

  const add = (raw: string[]) => {
    const next = [...values];
    for (const token of raw) {
      const v = token.trim();
      if (v && !next.some((e) => e.toLowerCase() === v.toLowerCase())) next.push(v);
    }
    if (next.length !== values.length) onChange(next);
  };

  return (
    <div
      className={
        beta
          ? fx.chipField
          : "flex w-full flex-wrap items-center gap-1.5 rounded-control border border-hairline bg-bg0 px-2 py-1.5 focus-within:border-accent/60"
      }
      onMouseDown={(e) => {
        // A click on the field's own padding focuses the input; clicks that land
        // on a chip or its delete button keep their native behaviour.
        if (e.target === e.currentTarget) inputRef.current?.focus();
      }}
    >
      {values.map((v, i) => (
        <span
          key={v}
          className={beta ? fx.chipToken : "inline-flex items-center gap-1 rounded-md bg-bg2 py-0.5 pr-1 pl-2 text-sm text-ink"}
        >
          {v}
          <button
            type="button"
            aria-label={removeLabel ? `${removeLabel} ${v}` : undefined}
            onClick={() => onChange(values.filter((_, j) => j !== i))}
            className={beta ? fx.iconBtn : "flex size-4 items-center justify-center rounded text-ink-faint hover:bg-bg3 hover:text-ink"}
          >
            <Icon name="close" size={10} />
          </button>
        </span>
      ))}
      <input
        ref={inputRef}
        aria-label={ariaLabel}
        className={beta ? fx.chipInput : "min-w-[90px] flex-1 bg-transparent px-1 py-0.5 text-base text-ink outline-none placeholder:text-ink-faint"}
        value={draft}
        placeholder={values.length === 0 ? placeholder : ""}
        spellCheck={false}
        onChange={(e) => {
          const v = e.target.value;
          if (/[,;\n]/.test(v)) {
            const parts = v.split(/[,;\n]/);
            const tail = parts.pop() ?? "";
            add(parts);
            setDraft(tail);
          } else {
            setDraft(v);
          }
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter" && draft.trim()) {
            e.preventDefault();
            add([draft]);
            setDraft("");
          } else if (e.key === "Backspace" && draft === "" && values.length > 0) {
            onChange(values.slice(0, -1));
          }
        }}
        onBlur={() => {
          if (draft.trim()) {
            add([draft]);
            setDraft("");
          }
        }}
      />
    </div>
  );
}
