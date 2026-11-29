// BETA UI adapters for the settings and onboarding screens. Each control
// renders its original markup (same element, classes and props) in the classic
// layout, and the matching kit component when BETA UI is on, so a call site
// only swaps the tag name. Shared by components/settings and
// components/onboarding.

import {
  forwardRef,
  type ButtonHTMLAttributes,
  type InputHTMLAttributes,
  type ReactNode,
  type TextareaHTMLAttributes,
} from "react";
import { useBetaUi } from "../../lib/betaUi";
import { Input as KitInput } from "../kit/input/input";
import { SearchField as KitSearchField } from "../kit/search-field/search-field";
import { Textarea as KitTextarea } from "../kit/textarea/textarea";
import { FormField } from "../ui/Field";
import s from "./betaKit.module.css";

export { s as fx };
export { useBetaUi };

const cx = (...parts: (string | false | null | undefined)[]) => parts.filter(Boolean).join(" ");

type FxFieldProps = {
  /** BETA: the kit field's label. Defaults to aria-label, then placeholder. */
  label?: string;
  /** BETA: draw the label above the field (otherwise it is screen-reader only). */
  showLabel?: boolean;
  /** BETA: classes for the wrapper (width, flex) since kit owns the field box. */
  fxClassName?: string;
  /** BETA: compact height for fields that sit in a dense row. */
  fxSize?: "sm" | "md";
  /** BETA: monospace text (keys, ids, code). */
  mono?: boolean;
  /** BETA: kit helper copy under the field (classic call sites render their own). */
  description?: string;
  /** BETA: kit error copy under the field (classic call sites render their own). */
  error?: string;
};

function fieldLabel(label: string | undefined, aria: unknown, placeholder: unknown): string {
  if (label) return label;
  if (typeof aria === "string" && aria) return aria;
  if (typeof placeholder === "string") return placeholder;
  return "";
}

/** Text input: classic `<input>` as-is, kit Input in BETA. */
export const FxInput = forwardRef<HTMLInputElement, InputHTMLAttributes<HTMLInputElement> & FxFieldProps>(
  function FxInput(
    { label, showLabel = false, fxClassName, fxSize = "md", mono = false, description, error, className, ...props },
    ref,
  ) {
    const beta = useBetaUi();
    if (!beta) return <input ref={ref} className={className} {...props} />;
    return (
      <div className={cx(s.field, !showLabel && s.hideLabel, fxSize === "sm" && s.sm, mono && s.mono, fxClassName)}>
        <KitInput
          ref={ref}
          label={fieldLabel(label, props["aria-label"], props.placeholder)}
          description={description}
          error={error}
          {...props}
        />
      </div>
    );
  },
);

/** Multi-line text: classic `<textarea>` as-is, kit Textarea in BETA. */
export const FxTextarea = forwardRef<
  HTMLTextAreaElement,
  TextareaHTMLAttributes<HTMLTextAreaElement> & Omit<FxFieldProps, "fxSize">
>(function FxTextarea(
  { label, showLabel = false, fxClassName, mono = false, description, error, className, ...props },
  ref,
) {
  const beta = useBetaUi();
  if (!beta) return <textarea ref={ref} className={className} {...props} />;
  return (
    <div className={cx(s.field, !showLabel && s.hideLabel, mono && s.mono, props.rows != null && s.rows, fxClassName)}>
      <KitTextarea
        ref={ref}
        label={fieldLabel(label, props["aria-label"], props.placeholder)}
        description={description}
        error={error}
        {...props}
      />
    </div>
  );
});

/** A labelled form field: the classic `FormField` + `<input>` + hint span, or
 *  one kit Input (visible label, kit description) in BETA. */
export const FxFormField = forwardRef<
  HTMLInputElement,
  InputHTMLAttributes<HTMLInputElement> & { label: string; hint?: string; fxClassName?: string; mono?: boolean }
>(function FxFormField({ label, hint, fxClassName, mono, className, ...props }, ref) {
  const beta = useBetaUi();
  if (beta) {
    return (
      <FxInput
        ref={ref}
        showLabel
        label={label}
        description={hint}
        fxClassName={fxClassName}
        mono={mono}
        {...props}
      />
    );
  }
  return (
    <FormField label={label}>
      <input ref={ref} className={className} {...props} />
      {hint && <span className="text-xs text-ink-faint">{hint}</span>}
    </FormField>
  );
});

/** Search box: classic `<input>` as-is, kit SearchField in BETA. */
export function FxSearch({
  value,
  onValueChange,
  className,
  label,
  fxClassName,
  ...props
}: Omit<InputHTMLAttributes<HTMLInputElement>, "value" | "onChange" | "type"> & {
  value: string;
  onValueChange: (v: string) => void;
  label: string;
  fxClassName?: string;
}) {
  const beta = useBetaUi();
  if (!beta) {
    return (
      <input className={className} value={value} onChange={(e) => onValueChange(e.target.value)} {...props} />
    );
  }
  return (
    <div className={cx(s.field, s.hideLabel, s.sm, fxClassName)}>
      <KitSearchField label={label} value={value} onValueChange={onValueChange} {...props} />
    </div>
  );
}

/** A hand-rolled button whose classic classes are kept as-is; BETA swaps in
 *  an kit-token class from betaKit.module.css (row, tile, chip, link...). */
export const FxButton = forwardRef<
  HTMLButtonElement,
  ButtonHTMLAttributes<HTMLButtonElement> & { fx: string; children?: ReactNode }
>(function FxButton({ fx: betaCls, className, ...props }, ref) {
  const beta = useBetaUi();
  return <button ref={ref} className={beta ? betaCls : className} {...props} />;
});

/** Picks classic or BETA classes. */
export function useFxCls() {
  const beta = useBetaUi();
  return (classic: string, betaCls: string) => (beta ? betaCls : classic);
}
