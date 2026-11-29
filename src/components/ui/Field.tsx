import { Children, isValidElement, type ChangeEvent, type ReactNode, type SelectHTMLAttributes } from "react";
import { useBetaUi } from "../../lib/betaUi";
import { Checkbox as KitCheckbox } from "../kit/checkbox/checkbox";
import KitSegmented from "../kit/segmented-control/segmented-control";
import { Select as KitSelect } from "../kit/select/select";
import { Switch as KitSwitch } from "../kit/switch/switch";
import { Icon, type IconName } from "./Icon";

export function SectionLabel({ children, className = "" }: { children: ReactNode; className?: string }) {
  const beta = useBetaUi();
  // kit: sentence case, weight 500, no tracked-out caps.
  if (beta) return <h3 className={`mb-2 text-xs font-medium text-ink-faint ${className}`}>{children}</h3>;
  return (
    <h3 className={`mb-2 text-xs font-semibold tracking-[0.12em] text-ink-faint uppercase ${className}`}>
      {children}
    </h3>
  );
}

export function Segmented<T extends string | number>({
  value,
  options,
  onChange,
}: {
  value: T;
  options: { value: T; label: ReactNode }[];
  onChange: (v: T) => void;
}) {
  const beta = useBetaUi();
  if (beta && options.every((o) => typeof o.label === "string" || typeof o.label === "number")) {
    return (
      <KitSegmented
        value={String(value)}
        options={options.map((o) => ({ value: String(o.value), label: String(o.label) }))}
        onValueChange={(v) => {
          const hit = options.find((o) => String(o.value) === v);
          if (hit) onChange(hit.value);
        }}
      />
    );
  }
  return (
    <div className="flex rounded-control border border-hairline bg-bg0 p-0.5">
      {options.map((o) => (
        <button
          key={String(o.value)}
          type="button"
          onClick={() => onChange(o.value)}
          className={`inline-flex items-center gap-1 rounded-md px-3 py-1 text-sm transition-colors duration-100 ${
            o.value === value
              ? "bg-bg2 font-medium text-ink"
              : "text-ink-faint hover:text-ink-muted"
          }`}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

export function Toggle({
  checked,
  onChange,
  label,
  disabled,
}: {
  checked: boolean;
  onChange: (v: boolean) => void;
  label?: string;
  disabled?: boolean;
}) {
  const beta = useBetaUi();
  if (beta) {
    return <KitSwitch checked={checked} onCheckedChange={onChange} aria-label={label} disabled={disabled} />;
  }
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={`relative h-[18px] w-8 shrink-0 rounded-full transition-colors duration-150 ${
        checked ? "bg-accent" : "bg-bg4"
      } ${disabled ? "opacity-50" : ""}`}
    >
      <span
        className={`absolute top-[2px] left-0 size-[14px] rounded-full bg-bg0 shadow-elev-1 transition-transform duration-150 ${
          checked ? "translate-x-[16px]" : "translate-x-[2px]"
        }`}
      />
    </button>
  );
}

/** Themed checkbox + label (replaces raw `<input type="checkbox">`). */
export function Checkbox({
  checked,
  onChange,
  label,
  hint,
  disabled = false,
}: {
  checked: boolean;
  onChange: (v: boolean) => void;
  label: ReactNode;
  hint?: ReactNode;
  disabled?: boolean;
}) {
  const beta = useBetaUi();
  if (beta && typeof label === "string" && (hint == null || typeof hint === "string")) {
    return (
      <KitCheckbox
        checked={checked}
        onCheckedChange={(v) => onChange(v === true)}
        label={label}
        description={hint ?? undefined}
        disabled={disabled}
      />
    );
  }
  return (
    <label className={`flex cursor-pointer items-start gap-2.5 ${disabled ? "pointer-events-none opacity-50" : ""}`}>
      <input
        type="checkbox"
        className="sr-only"
        checked={checked}
        disabled={disabled}
        onChange={(e) => onChange(e.target.checked)}
      />
      <span
        aria-hidden
        className={`mt-[1px] flex size-4 shrink-0 items-center justify-center rounded border transition-colors duration-100 ${
          checked ? "border-accent bg-accent text-on-accent" : "border-hairline-strong bg-bg0"
        }`}
      >
        {checked && <Icon name="check" size={11} />}
      </span>
      <span className="min-w-0">
        <span className="block text-base text-ink">{label}</span>
        {hint && <span className="mt-0.5 block text-xs text-ink-faint">{hint}</span>}
      </span>
    </label>
  );
}

export function FormField({ label, children }: { label: string; children: ReactNode }) {
  return (
    <label className="flex flex-col gap-1">
      <span className="text-xs font-medium text-ink-faint">{label}</span>
      {children}
    </label>
  );
}

export const inputCls =
  "co-input w-full rounded-control border border-hairline bg-bg0 px-3 py-2 text-base text-ink outline-none placeholder:text-ink-faint focus:border-accent/60";

// A native <select> and an <input> with identical CSS still render at slightly
// different heights (the browser gives selects their own box metrics). Stripping
// the native appearance makes the box follow our padding/line-height exactly,
// matching inputCls to the pixel, so we draw our own chevron instead.
export const selectCls =
  "w-full cursor-pointer appearance-none rounded-control border border-hairline bg-bg0 py-2 pr-9 pl-3 text-base text-ink outline-none focus:border-accent/60";

/** Native <select> restyled to line up with inputCls fields, with a custom
 *  chevron. Width/extra classes go on `className` (applied to the select). */
export function Select({ className = "", children, ...props }: SelectHTMLAttributes<HTMLSelectElement>) {
  const beta = useBetaUi();
  if (beta) return <BetaSelect {...props}>{children}</BetaSelect>;
  return (
    <span className="relative inline-flex">
      <select className={`${selectCls} ${className}`} {...props}>
        {children}
      </select>
      <span className="pointer-events-none absolute top-1/2 right-2.5 -translate-y-1/2 text-ink-faint">
        <Icon name="chevronDown" size={12} />
      </span>
    </span>
  );
}

/** Empty list placeholder: dashed card with icon, title, hint, optional action. */
export function EmptyState({
  icon,
  title,
  hint,
  action,
}: {
  icon?: IconName;
  title: ReactNode;
  hint?: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className="flex flex-col items-center gap-1.5 rounded-card border border-dashed border-hairline-strong px-6 py-8 text-center">
      {icon && (
        <span className="mb-1 text-ink-faint">
          <Icon name={icon} size={18} />
        </span>
      )}
      <div className="text-base font-medium text-ink">{title}</div>
      {hint && <div className="max-w-[360px] text-xs text-ink-faint">{hint}</div>}
      {action && <div className="mt-2">{action}</div>}
    </div>
  );
}

/** Flattens `<option>` (and `<optgroup>`) children into kit Select options. */
function optionsFrom(children: ReactNode): { value: string; label: string; disabled?: boolean }[] {
  const out: { value: string; label: string; disabled?: boolean }[] = [];
  Children.forEach(children, (child) => {
    if (!isValidElement<{ value?: unknown; children?: ReactNode; disabled?: boolean }>(child)) return;
    if (child.type === "optgroup") {
      out.push(...optionsFrom(child.props.children));
      return;
    }
    if (child.type !== "option") return;
    const text = Children.toArray(child.props.children).join("");
    out.push({
      value: String(child.props.value ?? text),
      label: text,
      disabled: child.props.disabled,
    });
  });
  return out;
}

/** BETA: the native-select API on top of the kit's Select. Call sites keep their
 *  `<option>` children and `onChange(e)` handler unchanged. kit Select can't
 *  hold an empty value, so an empty option maps to a sentinel. */
const EMPTY = "__fx_empty__";
function BetaSelect({
  value,
  defaultValue,
  onChange,
  disabled,
  name,
  id,
  children,
  "aria-label": ariaLabel,
}: SelectHTMLAttributes<HTMLSelectElement>) {
  const opts = optionsFrom(children).map((o) => ({ ...o, value: o.value === "" ? EMPTY : o.value }));
  const toArc = (v: unknown) => (v == null ? undefined : String(v) === "" ? EMPTY : String(v));
  return (
    // Radix closes an open list on Esc, but the key would still bubble to the
    // app's global esc-stack and close the dialog/composer around it too.
    // Key events from the open list (portaled, but still in this React tree)
    // stop here.
    <span
      className="fx-select"
      onKeyDown={(e) => {
        if (e.key === "Escape" && e.target instanceof Element && e.target.closest('[role="listbox"]')) e.stopPropagation();
      }}
    >
      <KitSelect
        label={ariaLabel ?? ""}
        id={id}
        name={name}
        disabled={disabled}
        options={opts}
        value={toArc(value)}
        defaultValue={toArc(defaultValue)}
        onValueChange={(v) => {
          const real = v === EMPTY ? "" : v;
          onChange?.({ target: { value: real }, currentTarget: { value: real } } as unknown as ChangeEvent<HTMLSelectElement>);
        }}
      />
    </span>
  );
}
