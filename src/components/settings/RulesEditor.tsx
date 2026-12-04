import { useQuery } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { call } from "../../ipc/commands";
import { errorMessage } from "../../ipc/errors";
import type {
  AiAutomationAction,
  AiAutomationActionKind,
  AiAutomationPlan,
  AiAutomationRule,
  RuleCondition,
  Settings,
  WebhookTestResult,
} from "../../ipc/types";
import { conditionProblems, simplify } from "../../lib/ruleCondition";
import {
  isWebhookToken,
  isWebhookUrl,
  normalizeWebhookToken,
  webhookHost,
  webhookOrigin,
  webhookTestOutcome,
} from "../../lib/webhook";
import { useAiStatus, useLabels, useSplits } from "../../queries/hooks";
import { useUi } from "../../stores/ui";
import { AiBadge } from "../ui/Ai";
import { Icon } from "../ui/Icon";
import { AiCheckField } from "./AiCheckField";
import { ConditionBuilder, describeCondition } from "./ConditionBuilder";
import {
  Button,
  Checkbox,
  ConfirmButton,
  EmptyState,
  IconButton,
  inputCls,
  Select,
  Toggle,
} from "./panelKit";
import { asGroup, useConditionPreview } from "./SplitsPanel";
import { FxFormField, FxInput, FxTextarea } from "./betaKit";

/** Saves the rule list; SettingsPanel owns the settings mutation. Resolves
 *  to whether the rules were stored. */
type Commit = (rules: AiAutomationRule[]) => Promise<boolean>;

const ACTION_KINDS: readonly AiAutomationActionKind[] = [
  "add_label",
  "remove_label",
  "route_to",
  "mark_read",
  "star",
  "archive",
  "trash",
  "subject_prefix",
  "body_note",
  "webhook",
];

const TEXT_ACTIONS = new Set<string>(["subject_prefix", "body_note"]);
const LABEL_ACTIONS = new Set<string>(["add_label", "remove_label"]);

export function newRule(
  partial: Partial<AiAutomationRule> = {},
): AiAutomationRule {
  return {
    id: `automation-${Date.now().toString(36)}`,
    name: "",
    sourcePrompt: "",
    instruction: "",
    enabled: true,
    actions: [],
    condition: null,
    ...partial,
  };
}

/** Human-readable action ("Add label: Finance"). */
export function useDescribeAction() {
  const { t } = useTranslation();
  const { data: labels } = useLabels();
  const { data: splits } = useSplits();
  const targetName = (value: string) => {
    if (value === "important") return t("inbox:split.important");
    if (value === "other") return t("inbox:split.other");
    if (value.startsWith("split:"))
      return (
        splits?.find((s) => s.id === Number(value.slice(6)))?.name ?? value
      );
    if (value.startsWith("label:"))
      return (
        labels?.find((l) => l.id === Number(value.slice(6)))?.name ?? value
      );
    return value;
  };
  return (action: AiAutomationAction) => {
    const base = t(`settings:ai.actions.${action.kind}`);
    if (action.kind === "route_to")
      return `${base}: ${targetName(action.value)}`;
    if (LABEL_ACTIONS.has(action.kind)) {
      const name =
        labels?.find((l) => l.id === Number(action.value))?.name ??
        action.value;
      return `${base}: ${name}`;
    }
    if (TEXT_ACTIONS.has(action.kind)) return `${base}: ${action.value}`;
    if (action.kind === "webhook") {
      // The host only: the rest of the URL is often a secret.
      const host = webhookHost(action.value);
      return host ? `${base}: ${host}` : base;
    }
    return base;
  };
}

/** Rules list + editor: a condition (the rule decision API), an optional AI
 *  check answered by the decision model, and the actions to run. */
export function RulesEditor({
  settings,
  commit,
}: {
  settings: Settings;
  commit: Commit;
}) {
  const { t } = useTranslation();
  const { data: labels } = useLabels();
  const describeAction = useDescribeAction();
  const [draft, setDraft] = useState<AiAutomationRule | null>(null);
  const rules = settings.aiAutomationRules;
  // A rule started elsewhere ("Create rule…" on a thread) opens here once.
  const seed = useUi((st) => st.ruleSeed);
  useEffect(() => {
    if (!seed) return;
    setDraft(seed);
    useUi.getState().set({ ruleSeed: null });
  }, [seed]);

  if (draft) {
    return (
      <RuleForm
        rules={rules}
        initial={draft}
        commit={commit}
        onDone={() => setDraft(null)}
      />
    );
  }

  return (
    <div className="flex flex-col gap-2.5">
      {rules.map((rule) => (
        <div
          key={rule.id}
          className="rounded-card border border-hairline bg-bg1 px-3.5 py-3"
        >
          <div className="flex items-start gap-3">
            <Toggle
              label={rule.name}
              checked={rule.enabled}
              onChange={(enabled) =>
                commit(
                  rules.map((r) => (r.id === rule.id ? { ...r, enabled } : r)),
                )
              }
            />
            <button
              type="button"
              className="min-w-0 flex-1 text-left"
              onClick={() => setDraft(structuredClone(rule))}
            >
              <span className="block truncate text-base font-medium text-ink">
                {rule.name}
              </span>
              <span className="mt-0.5 block line-clamp-2 text-xs leading-relaxed text-ink-faint">
                {ruleSummary(rule, t, labels ?? [])}
              </span>
            </button>
            <Button
              size="sm"
              icon="edit"
              onClick={() => setDraft(structuredClone(rule))}
            >
              {t("settings:ai.automation.edit")}
            </Button>
            <ConfirmButton
              label={t("settings:ai.automation.delete")}
              confirmLabel={t("settings:ai.automation.reallyDelete")}
              onConfirm={() => commit(rules.filter((r) => r.id !== rule.id))}
            />
          </div>
          <div className="mt-2.5 flex flex-wrap gap-1.5 pl-[52px]">
            {rule.actions.map((action, index) => (
              <span
                key={`${action.kind}-${index}`}
                className="max-w-full truncate rounded-full border border-hairline bg-bg0 px-2 py-0.5 text-2xs text-ink-muted"
              >
                {describeAction(action)}
              </span>
            ))}
          </div>
        </div>
      ))}
      {rules.length === 0 && (
        <EmptyState
          icon="sparkle"
          title={t("settings:ai.automation.emptyTitle")}
          hint={t("settings:ai.automation.emptyHint")}
        />
      )}
      <Button
        variant="primary"
        icon="plus"
        className="mt-0.5 self-start"
        onClick={() => setDraft(newRule())}
      >
        {t("settings:ai.automation.add")}
      </Button>
    </div>
  );
}

/** "Sender ends with @x.com · AI: it is an invoice" */
export function ruleSummary(
  rule: AiAutomationRule,
  t: (key: string, opts?: Record<string, unknown>) => string,
  labels: { id: number; name: string }[],
): string {
  const parts: string[] = [];
  if (rule.condition) parts.push(describeCondition(rule.condition, t, labels));
  if (rule.instruction.trim())
    parts.push(
      t(
        rule.readBody
          ? "settings:rules.aiCheckSummaryBody"
          : "settings:rules.aiCheckSummary",
        { text: rule.instruction.trim() },
      ),
    );
  return parts.join(" · ") || rule.sourcePrompt;
}

/** Editor for one rule. Also used from Labels ("auto-apply this label"). */
export function RuleForm({
  rules,
  initial,
  commit,
  onDone,
}: {
  rules: AiAutomationRule[];
  initial: AiAutomationRule;
  commit: Commit;
  onDone: () => void;
}) {
  const { t } = useTranslation();
  const { data: labels } = useLabels();
  const { data: splits } = useSplits();
  const { data: status } = useAiStatus();
  const pushToast = useUi((s) => s.pushToast);
  const describeAction = useDescribeAction();
  const userLabels = (labels ?? []).filter((l) => !l.isAuto);
  const autoLabels = (labels ?? []).filter((l) => l.isAuto);
  const ownTabSplits = (splits ?? []).filter((s) => s.target == null);

  const [rule, setRule] = useState<AiAutomationRule>(initial);
  const [useCondition, setUseCondition] = useState(initial.condition != null);
  const [tree, setTree] = useState(() => asGroup(initial.condition ?? null));
  const [plan, setPlan] = useState<AiAutomationPlan | null>(null);
  const [saving, setSaving] = useState(false);
  const [trying, setTrying] = useState(false);
  // A webhook's bearer token lives in the OS keyring, not in the rule. The
  // form only learns whether one is stored, and sends a new one on save.
  const [token, setToken] = useState("");
  const [forgetToken, setForgetToken] = useState(false);
  // The last Test answer, kept with the URL and token it was for.
  const [test, setTest] = useState<{
    key: string;
    result: WebhookTestResult;
  } | null>(null);
  const [testing, setTesting] = useState(false);
  const patch = (p: Partial<AiAutomationRule>) =>
    setRule((r) => ({ ...r, ...p }));
  const hooks = rule.actions.filter((a) => a.kind === "webhook");
  // A rule posts to one webhook (its token must never reach a second host):
  // the token field and Test belong to the first one, and no other action
  // can become a webhook.
  const firstHook = rule.actions.findIndex((a) => a.kind === "webhook");
  const { data: storedToken, isLoading: tokenLoading } = useQuery({
    queryKey: ["ruleWebhookToken", rule.id],
    queryFn: () => call("has_rule_webhook_token", { ruleId: rule.id }),
    enabled: hooks.length > 0,
    staleTime: 0,
    gcTime: 0,
  });
  // A token belongs to the origin (scheme, host and port) it was entered
  // for. Pointing the rule elsewhere leaves it behind: comail-core drops it
  // when the rule is saved, so a new one is stored after the rule.
  const savedHook = rules
    .find((r) => r.id === rule.id)
    ?.actions.find((a) => a.kind === "webhook");
  const moved =
    savedHook != null &&
    hooks.length === 1 &&
    webhookOrigin(hooks[0].value) !== webhookOrigin(savedHook.value);
  const hasToken = storedToken === true && !forgetToken && !moved;
  const tokenLeftBehind = storedToken === true && !forgetToken && moved;
  const newToken = normalizeWebhookToken(token);
  const hookUrl = hooks[0]?.value.trim() ?? "";
  // Everything the test POST carries: a result for anything else is stale.
  const testKey = [hookUrl, newToken, hasToken, rule.name.trim()].join("\n");
  const testShown = test?.key === testKey ? test.result : null;
  // Not before the saved-token lookup answers: until then an empty field
  // would test without the token real deliveries send.
  const canTest =
    !tokenLoading &&
    isWebhookUrl(hookUrl) &&
    (newToken === "" || isWebhookToken(newToken));

  const condition: RuleCondition | null = useCondition ? simplify(tree) : null;
  const problems = condition ? conditionProblems(condition) : [];
  const preview = useConditionPreview(
    condition && problems.length === 0 ? condition : null,
  );
  const hasInstruction = rule.instruction.trim() !== "";
  // What is wrong with the webhook action, as a settings:rules key. One per
  // rule: the rule's token must never reach a second host.
  const hookProblem =
    hooks.length > 1
      ? "oneWebhook"
      : hooks.some((a) => !isWebhookUrl(a.value))
        ? "needWebhookUrl"
        : hooks.length === 1 && newToken !== "" && !isWebhookToken(newToken)
          ? "badWebhookToken"
          : null;
  const actionsValid =
    rule.actions.length > 0 &&
    hookProblem == null &&
    rule.actions.every(
      (a) =>
        !(
          LABEL_ACTIONS.has(a.kind) ||
          TEXT_ACTIONS.has(a.kind) ||
          a.kind === "route_to"
        ) || a.value.trim() !== "",
    );
  const valid =
    rule.name.trim() !== "" &&
    actionsValid &&
    problems.length === 0 &&
    (condition != null || hasInstruction);
  const exists = rules.some((r) => r.id === rule.id);


  const tryPrompt = async () => {
    if (!rule.sourcePrompt.trim() || trying) return;
    setTrying(true);
    try {
      const next = await call("ai_plan_automation", {
        prompt: rule.sourcePrompt.trim(),
      });
      setPlan(next);
      if (next.supported) {
        patch({
          name: rule.name.trim() || next.name,
          instruction: next.instruction,
          actions: next.actions,
        });
      }
    } catch (err) {
      setPlan(null);
      pushToast({ kind: "error", message: errorMessage(err) });
    } finally {
      setTrying(false);
    }
  };

  const testHook = async () => {
    if (!canTest || testing) return;
    const key = testKey;
    setTesting(true);
    try {
      const result = await call("test_rule_webhook", {
        ruleId: rule.id,
        ruleName: rule.name.trim(),
        url: hookUrl,
        token: newToken,
        useSavedToken: hasToken && newToken === "",
      });
      setTest({ key, result });
    } catch (err) {
      pushToast({ kind: "error", message: errorMessage(err) });
    } finally {
      setTesting(false);
    }
  };

  const save = async () => {
    if (!valid || saving) return;
    const instruction = rule.instruction.trim();
    const saved: AiAutomationRule = {
      ...rule,
      name: rule.name.trim(),
      instruction,
      condition,
      readBody: instruction !== "" && rule.readBody === true,
    };
    const next = exists
      ? rules.map((r) => (r.id === saved.id ? saved : r))
      : [...rules, saved];
    const storeToken = () =>
      call("set_rule_webhook_token", { ruleId: saved.id, token: newToken });
    if (moved) {
      // After the rule: saving it drops the old origin's token, which must
      // not take the new one with it.
      setSaving(true);
      try {
        if (!(await commit(next))) return;
        if (newToken !== "") await storeToken();
      } catch (err) {
        pushToast({ kind: "error", message: errorMessage(err) });
        return;
      } finally {
        setSaving(false);
      }
      onDone();
      return;
    }
    if (hooks.length === 1 && (newToken !== "" || forgetToken)) {
      // Before the rule itself, so it never runs without its token. An
      // empty token forgets the stored one.
      setSaving(true);
      try {
        await storeToken();
      } catch (err) {
        pushToast({ kind: "error", message: errorMessage(err) });
        return;
      } finally {
        setSaving(false);
      }
    }
    setSaving(true);
    try {
      if (await commit(next)) onDone();
    } finally {
      setSaving(false);
    }
  };

  const setAction = (i: number, a: AiAutomationAction) =>
    patch({ actions: rule.actions.map((x, j) => (j === i ? a : x)) });

  return (
    <div
      className="rounded-card border border-hairline bg-bg1 p-4 shadow-elev-1"
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          onDone();
        }
      }}
    >
      <div className="mb-4 flex items-start justify-between gap-3">
        <div>
          <div className="text-md font-semibold text-ink">
            {exists
              ? t("settings:rules.editTitle")
              : t("settings:rules.newTitle")}
          </div>
          <p className="mt-0.5 text-xs text-ink-faint">
            {t("settings:rules.editorHint")}
          </p>
        </div>
      </div>
      <div className="flex flex-col gap-4">
        <FxFormField
          label={t("settings:rules.nameLabel")}
          className={inputCls}
          value={rule.name}
          onChange={(e) => patch({ name: e.target.value })}
          placeholder={t("settings:rules.namePlaceholder")}
          autoFocus
          spellCheck={false}
        />

        {/* Optional: let the chat model draft the rule from plain language. */}
        {status?.configured && (
          <details className="group rounded-card border border-hairline bg-bg0">
            <summary className="flex cursor-pointer list-none items-center gap-2 px-3 py-2 text-sm font-medium text-ink-muted">
              <AiBadge />
              <span className="flex-1">
                {t("settings:rules.describeLabel")}
              </span>
              <Icon
                name="chevronDown"
                size={14}
                className="transition-transform group-open:rotate-180"
              />
            </summary>
            <div className="flex flex-col gap-2 border-t border-hairline px-3 py-3">
              <FxTextarea
                label={t("settings:rules.describeLabel")}
                className={`${inputCls} min-h-24 resize-y leading-relaxed`}
                value={rule.sourcePrompt}
                onChange={(e) => {
                  patch({ sourcePrompt: e.target.value });
                  setPlan(null);
                }}
                placeholder={t("settings:ai.automation.promptPlaceholder")}
                rows={3}
              />
              <div className="flex items-center gap-2">
                <Button
                  variant="ai"
                  size="sm"
                  busy={trying}
                  disabled={!rule.sourcePrompt.trim()}
                  onClick={() => void tryPrompt()}
                >
                  {trying
                    ? t("settings:ai.automation.trying")
                    : t("settings:rules.draftIt")}
                </Button>
                <span className="text-2xs text-ink-faint">
                  {t("settings:rules.draftHint")}
                </span>
              </div>
              {plan && !plan.supported && (
                <ul className="flex list-disc flex-col gap-1 pl-5 text-xs leading-relaxed text-danger">
                  {plan.issues.map((issue, index) => (
                    <li key={`${issue}-${index}`}>{issue}</li>
                  ))}
                </ul>
              )}
            </div>
          </details>
        )}

        <section className="flex flex-col gap-2.5">
          <div className="text-2xs font-semibold tracking-wide text-ink-faint uppercase">
            {t("settings:rules.when")}
          </div>
          <Checkbox
            checked={useCondition}
            onChange={setUseCondition}
            label={t("settings:rules.useCondition")}
            hint={t("settings:rules.useConditionHint")}
          />
          {useCondition && (
            <>
              <ConditionBuilder
                value={tree}
                onChange={setTree}
                userLabels={userLabels}
              />
              {problems.length > 0 ? (
                <p className="text-xs text-ink-faint">
                  {problems
                    .map((p) => t(`settings:splits.cond.problems.${p}`))
                    .join(" ")}
                </p>
              ) : (
                preview && (
                  <p className="text-xs text-ink-faint">
                    {t("settings:splits.preview.matches", {
                      count: preview.total,
                      scanned: preview.scanned,
                    })}
                    {preview.samples.length > 0 &&
                      ` — ${preview.samples.map((s) => s.subject || s.fromAddr).join(" · ")}`}
                  </p>
                )
              )}
            </>
          )}
          <AiCheckField
            instruction={rule.instruction}
            onInstruction={(instruction) => patch({ instruction })}
            minConfidence={rule.minConfidence}
            onMinConfidence={(minConfidence) => patch({ minConfidence })}
            hasCondition={useCondition}
            feature="rules"
          />
          {hasInstruction && (
            <Checkbox
              checked={rule.readBody === true}
              onChange={(readBody) => patch({ readBody })}
              label={t("settings:rules.readBody")}
              hint={t("settings:rules.readBodyHint")}
            />
          )}
        </section>

        <section className="flex flex-col gap-2">
          <div className="text-2xs font-semibold tracking-wide text-ink-faint uppercase">
            {t("settings:rules.then")}
          </div>
          {rule.actions.map((action, i) => (
            <div key={i} className="flex flex-wrap items-center gap-2">
              <span className="flex size-5 shrink-0 items-center justify-center rounded-full bg-bg2 text-2xs font-semibold text-ink-faint">
                {i + 1}
              </span>
              <Select
                aria-label={t("settings:rules.actionKind")}
                value={action.kind}
                onChange={(e) =>
                  setAction(i, {
                    kind: e.target.value as AiAutomationActionKind,
                    value: "",
                  })
                }
              >
                {ACTION_KINDS.map((k) => {
                  const taken =
                    k === "webhook" && firstHook !== -1 && firstHook !== i;
                  return (
                    <option key={k} value={k} disabled={taken}>
                      {taken
                        ? t("settings:rules.webhookOnePerRule")
                        : t(`settings:ai.actions.${k}`)}
                    </option>
                  );
                })}
              </Select>
              {LABEL_ACTIONS.has(action.kind) && (
                <Select
                  aria-label={t("settings:rules.actionValue")}
                  value={action.value}
                  onChange={(e) =>
                    setAction(i, { ...action, value: e.target.value })
                  }
                >
                  <option value="">{t("settings:rules.pickLabel")}</option>
                  {userLabels.map((l) => (
                    <option key={l.id} value={String(l.id)}>
                      {l.name}
                    </option>
                  ))}
                </Select>
              )}
              {action.kind === "route_to" && (
                <Select
                  aria-label={t("settings:rules.actionValue")}
                  value={action.value}
                  onChange={(e) =>
                    setAction(i, { ...action, value: e.target.value })
                  }
                >
                  <option value="">{t("settings:rules.pickTab")}</option>
                  <option value="important">
                    {t("inbox:split.important")}
                  </option>
                  <option value="other">{t("inbox:split.other")}</option>
                  {ownTabSplits.map((s) => (
                    <option key={s.id} value={`split:${s.id}`}>
                      {t("settings:ai.automation.splitTarget", {
                        name: s.name,
                      })}
                    </option>
                  ))}
                  {autoLabels.map((l) => (
                    <option key={l.id} value={`label:${l.id}`}>
                      {t("settings:ai.automation.categoryTarget", {
                        name: l.name,
                      })}
                    </option>
                  ))}
                </Select>
              )}
              {TEXT_ACTIONS.has(action.kind) && (
                <FxInput
                  fxClassName="w-[220px]"
                  aria-label={t("settings:rules.actionValue")}
                  className={`${inputCls} !w-[220px]`}
                  value={action.value}
                  onChange={(e) =>
                    setAction(i, { ...action, value: e.target.value })
                  }
                  placeholder={
                    action.kind === "subject_prefix"
                      ? "[INVOICE] "
                      : t("settings:rules.notePlaceholder")
                  }
                />
              )}
              {action.kind === "webhook" && (
                <FxInput
                  fxClassName="min-w-0 flex-1"
                  aria-label={t("settings:rules.webhookUrl")}
                  type="url"
                  className={`${inputCls} !w-auto min-w-0 flex-1`}
                  value={action.value}
                  onChange={(e) =>
                    setAction(i, { ...action, value: e.target.value })
                  }
                  placeholder="https://example.com/hooks/mail"
                  autoComplete="off"
                  spellCheck={false}
                />
              )}
              <IconButton
                icon="close"
                size="xs"
                label={t("settings:rules.removeAction", {
                  action: describeAction(action),
                })}
                onClick={() =>
                  patch({ actions: rule.actions.filter((_, j) => j !== i) })
                }
              />
              {i === firstHook && (
                <div className="flex basis-full flex-wrap items-center gap-2 pl-7">
                  <FxInput
                    fxClassName="w-[260px]"
                    aria-label={t("settings:rules.webhookToken")}
                    type="password"
                    className={`${inputCls} !w-[260px]`}
                    value={token}
                    onChange={(e) => {
                      setToken(e.target.value);
                      setForgetToken(false);
                    }}
                    placeholder={
                      hasToken
                        ? t("settings:rules.webhookTokenSaved")
                        : t("settings:rules.webhookTokenPlaceholder")
                    }
                    autoComplete="off"
                    spellCheck={false}
                  />
                  <Button
                    size="sm"
                    busy={testing}
                    disabled={!canTest}
                    onClick={() => void testHook()}
                  >
                    {testing
                      ? t("settings:rules.webhookTesting")
                      : t("settings:rules.webhookTest")}
                  </Button>
                  {hasToken && token === "" && (
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() => setForgetToken(true)}
                    >
                      {t("settings:rules.webhookTokenForget")}
                    </Button>
                  )}
                  {tokenLeftBehind && token === "" && (
                    <span className="text-xs text-ink-faint">
                      {t("settings:rules.webhookTokenMoved")}
                    </span>
                  )}
                  {testShown && <WebhookTestLine result={testShown} />}
                </div>
              )}
            </div>
          ))}
          {hooks.length > 0 && (
            <p className="text-xs leading-relaxed text-ink-faint">
              {t("settings:rules.webhookHint")}
            </p>
          )}
          <Button
            size="sm"
            icon="plus"
            className="self-start"
            onClick={() =>
              patch({
                actions: [
                  ...rule.actions,
                  {
                    kind: "add_label",
                    value: userLabels[0] ? String(userLabels[0].id) : "",
                  },
                ],
              })
            }
          >
            {t("settings:rules.addAction")}
          </Button>
        </section>

        <div className="mt-1 flex items-center gap-2 border-t border-hairline pt-3">
          <Button variant="primary" disabled={!valid} busy={saving} onClick={() => void save()}>
            {t("settings:rules.save")}
          </Button>
          <Button variant="ghost" onClick={onDone}>
            {t("settings:ai.automation.cancel")}
          </Button>
          {!valid && (
            <span className="ml-auto text-2xs text-ink-faint">
              {!rule.name.trim()
                ? t("settings:rules.needName")
                : condition == null && !hasInstruction
                  ? t("settings:rules.needMatch")
                  : problems.length > 0
                    ? t("settings:rules.fixCondition")
                    : t(`settings:rules.${hookProblem ?? "needActions"}`)}
            </span>
          )}
        </div>
      </div>
    </div>
  );
}

/** What the receiver answered to Test, under the webhook's token field. */
function WebhookTestLine({ result }: { result: WebhookTestResult }) {
  const { t } = useTranslation();
  const outcome = webhookTestOutcome(result);
  return (
    <p
      role="status"
      className={`basis-full text-xs leading-relaxed ${outcome.ok ? "text-ok" : "text-danger"}`}
    >
      {t(`settings:rules.${outcome.key}`, outcome.values)}
      {outcome.withoutToken && ` ${t("settings:rules.webhookTestNoToken")}`}
    </p>
  );
}
