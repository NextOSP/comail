import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { call } from "../../ipc/commands";
import { errorMessage } from "../../ipc/errors";
import type {
  DecisionEndpoint,
  DecisionProvider,
  DecisionTestResult,
  Settings,
} from "../../ipc/types";
import { queryClient } from "../../queries/client";
import { useAiStatus } from "../../queries/hooks";
import { useUi } from "../../stores/ui";
import { FxInput, useBetaUi } from "./betaKit";
import { DropdownMenu } from "../kit/dropdown-menu/dropdown-menu";
import { Icon } from "../ui/Icon";
import a from "./aiSettings.module.css";
import {
  Button,
  IconButton,
  inputCls,
  Segmented,
  Select,
  SettingRow,
  SettingsGroup,
  Toggle,
} from "./panelKit";

type Provider = Exclude<DecisionProvider, "off">;

/** Known decision models per provider, offered as suggestions. */
const MODEL_SUGGESTIONS: Record<Provider, string[]> = {
  openrouter: [
    "typesafe/jev-1.14",
    "~typesafe/jev-latest",
    "typesafe/jev-1.13",
    "openai/gpt-6-luna-decisions",
    "liquid/d1",
  ],
  openai: ["gpt-6-luna"],
  custom: [],
};

function defaultModel(ep: DecisionEndpoint): string {
  return ep.provider === "openai" ||
    (ep.provider === "custom" && ep.format === "openai")
    ? "gpt-6-luna"
    : "typesafe/jev-1.14";
}

/** Primary (flat settings fields) + backups, as one ordered list. */
function chainOf(s: Settings): DecisionEndpoint[] {
  const primary: DecisionEndpoint[] =
    s.decisionProvider === "off"
      ? []
      : [
          {
            provider: s.decisionProvider,
            model: s.decisionModel,
            baseUrl: s.decisionBaseUrl,
            format: s.decisionFormat,
          },
        ];
  return [...primary, ...s.decisionBackups];
}

/** Settings patch storing `chain` back into the primary fields + backups. */
function chainPatch(chain: DecisionEndpoint[]): Partial<Settings> {
  const [first, ...rest] = chain;
  return first
    ? {
        decisionProvider: first.provider,
        decisionModel: first.model,
        decisionBaseUrl: first.baseUrl,
        decisionFormat: first.format === "openai" ? "openai" : "openrouter",
        decisionBackups: rest,
      }
    : { decisionProvider: "off", decisionBackups: [] };
}

/** Decision models (TypeSafe Jev, OpenAI Decisions API, ...) for categories,
 *  rule and split AI checks: an ordered provider chain, where they're used,
 *  the chat-model fallback, and a reachability test. */
export function DecisionSettings({
  settings,
  update,
}: {
  settings: Settings;
  update: (patch: Partial<Settings>) => void;
}) {
  const { t } = useTranslation();
  const { data: status } = useAiStatus();
  const [results, setResults] = useState<DecisionTestResult[] | null>(null);
  const [testError, setTestError] = useState<string | null>(null);
  const [testing, setTesting] = useState(false);
  const chain = chainOf(settings);

  // Results describe the old chain once anything changes.
  const chainKey = JSON.stringify(chain);
  useEffect(() => {
    setResults(null);
    setTestError(null);
  }, [chainKey]);

  const commit = (patch: Partial<Settings>) => {
    update(patch);
    void queryClient.invalidateQueries({ queryKey: ["aiStatus"] });
  };
  const setChain = (next: DecisionEndpoint[]) => commit(chainPatch(next));
  const setAt = (i: number, ep: DecisionEndpoint) =>
    setChain(chain.map((x, j) => (j === i ? ep : x)));
  const move = (i: number, by: number) => {
    const next = [...chain];
    const [ep] = next.splice(i, 1);
    next.splice(i + by, 0, ep);
    setChain(next);
  };
  const add = () => {
    // Suggest the provider not used yet: a backup on another network helps
    // most when one is down.
    const used = new Set(chain.map((e) => e.provider));
    const provider: Provider = !used.has("openrouter")
      ? "openrouter"
      : !used.has("openai")
        ? "openai"
        : "custom";
    setChain([...chain, { provider, model: "", baseUrl: "", format: "openrouter" }]);
  };

  const runTest = async () => {
    setTesting(true);
    setTestError(null);
    try {
      setResults(await call("test_decision_provider", {}));
    } catch (err) {
      setResults(null);
      setTestError(errorMessage(err));
    } finally {
      setTesting(false);
    }
  };

  // What answers once decision models are exhausted.
  const onDevice = settings.aiBaseUrl.trim().toLowerCase().startsWith("apple:");
  const chatName = !status?.configured
    ? null
    : onDevice
      ? t("settings:decision.onDevice")
      : status.model;

  const noAiActive = chain.length === 0 && !chatName;
  const uses = [
    ["decisionUseCategories", "categories"],
    ["decisionUseRules", "rules"],
    ["decisionUseSplits", "splits"],
  ] as const;

  return (
    <>
      <SettingsGroup
        title={t("settings:decision.section")}
        description={t("settings:decision.introShort")}
        actions={
          <Button size="sm" icon="plus" onClick={add}>
            {chain.length === 0 ? t("settings:decision.addProvider") : t("settings:decision.addBackup")}
          </Button>
        }
      >
        <div className={a.chain}>
          {chain.length === 0 ? (
            <div className={a.chainEmpty}>{t("settings:decision.chainEmpty")}</div>
          ) : (
            chain.map((ep, i) => (
              <EndpointRow
                key={i}
                index={i}
                ep={ep}
                count={chain.length}
                result={results?.[i]}
                onChange={(next) => setAt(i, next)}
                onRemove={() => setChain(chain.filter((_, j) => j !== i))}
                onMove={(by) => move(i, by)}
              />
            ))
          )}
          {chain.length > 0 && (
            <div className={a.chainFoot}>
              {testError ? (
                <span className={a.chainError} role="status">
                  {testError}
                </span>
              ) : (
                <span className={a.chainHint}>{t("settings:decision.chainHint")}</span>
              )}
              <Button size="sm" variant="secondary" busy={testing} onClick={() => void runTest()}>
                {t("settings:decision.testAll")}
              </Button>
            </div>
          )}
        </div>

        {/* Where it's used, the fallback and the threshold only mean
            something once there is a decision model. */}
        {chain.length > 0 && (
          <>
        <SettingRow stacked label={t("settings:decision.useForLabel")} hint={t("settings:decision.useForHint")}>
          <div className={a.useChips}>
            {uses.map(([key, name]) => {
              const on = settings[key];
              return (
                <button
                  key={key}
                  type="button"
                  role="switch"
                  aria-checked={on}
                  className={a.useChip}
                  onClick={() => commit({ [key]: !on })}
                >
                  <span className={a.useBox} aria-hidden="true">
                    {on && <Icon name="check" size={11} />}
                  </span>
                  {t(`settings:decision.useFor.${name}`)}
                </button>
              );
            })}
          </div>
        </SettingRow>

        <SettingRow
          label={t("settings:decision.chatFallbackLabel")}
          hint={
            chatName
              ? t("settings:decision.chatFallbackHint", { model: chatName })
              : t("settings:decision.chatFallbackNone")
          }
        >
          <Toggle
            label={t("settings:decision.chatFallbackLabel")}
            checked={settings.decisionChatFallback}
            onChange={(decisionChatFallback) => commit({ decisionChatFallback })}
          />
        </SettingRow>

        <SettingRow label={t("settings:decision.confidenceLabel")} hint={t("settings:decision.confidenceHint")}>
          <ConfidenceSlider
            value={settings.decisionMinConfidence}
            onChange={(decisionMinConfidence) => commit({ decisionMinConfidence })}
          />
        </SettingRow>
          </>
        )}
      </SettingsGroup>
      {noAiActive && (
        <p className={a.footnote}>
          <Icon name="info" size={13} />
          <span>{t("settings:decision.noAiHint")}</span>
        </p>
      )}
    </>
  );
}

/** 50–95% slider; also used for per-rule overrides. */
export function ConfidenceSlider({
  value,
  onChange,
  label,
}: {
  value: number;
  onChange: (v: number) => void;
  label?: string;
}) {
  const { t } = useTranslation();
  return (
    <div className="flex items-center gap-2.5">
      <input
        type="range"
        min={0.5}
        max={0.95}
        step={0.05}
        value={value}
        onChange={(e) => onChange(Number(e.target.value))}
        aria-label={label ?? t("settings:decision.confidenceLabel")}
        className="w-[160px] accent-[var(--accent)]"
      />
      <span className="w-10 text-sm text-ink-muted tabular-nums">
        {Math.round(value * 100)}%
      </span>
    </div>
  );
}

function EndpointRow({
  index,
  ep,
  count,
  result,
  onChange,
  onRemove,
  onMove,
}: {
  index: number;
  ep: DecisionEndpoint;
  count: number;
  result?: DecisionTestResult;
  onChange: (ep: DecisionEndpoint) => void;
  onRemove: () => void;
  onMove: (by: number) => void;
}) {
  const { t } = useTranslation();
  const pushToast = useUi((s) => s.pushToast);
  const [model, setModel] = useState(ep.model);
  const [baseUrl, setBaseUrl] = useState(ep.baseUrl);
  const [apiKey, setApiKey] = useState("");
  const [savingKey, setSavingKey] = useState(false);
  const beta = useBetaUi();
  useEffect(() => setModel(ep.model), [ep.model]);
  useEffect(() => setBaseUrl(ep.baseUrl), [ep.baseUrl]);

  const saveKey = async () => {
    setSavingKey(true);
    try {
      await call("set_decision_key", { provider: ep.provider, apiKey: apiKey.trim() });
      pushToast({
        kind: "info",
        message: apiKey.trim()
          ? t("settings:decision.keySaved")
          : t("settings:decision.keyCleared"),
        durationMs: 2500,
      });
      setApiKey("");
      void queryClient.invalidateQueries({ queryKey: ["aiStatus"] });
    } catch (err) {
      pushToast({ kind: "error", message: errorMessage(err) });
    } finally {
      setSavingKey(false);
    }
  };

  const listId = `decision-models-${index}`;
  const role = index === 0 ? t("settings:decision.primary") : t("settings:decision.backupN", { n: index });
  return (
    <div className={a.endpoint} data-primary={index === 0 ? "" : undefined}>
      <span className={a.order} title={role}>
        {index + 1}
      </span>
      <div className={a.epBody}>
        <div className={a.epHead}>
          <Select
            aria-label={t("settings:decision.providerLabel")}
            value={ep.provider}
            onChange={(e) => onChange({ ...ep, provider: e.target.value as Provider, model: "" })}
          >
            <option value="openrouter">{t("settings:decision.provider.openrouter")}</option>
            <option value="openai">{t("settings:decision.provider.openai")}</option>
            <option value="custom">{t("settings:decision.provider.custom")}</option>
          </Select>
          <span className={a.epRole}>{role}</span>
          {beta ? (
            <DropdownMenu
              label={t("settings:decision.actions")}
              iconOnly
              icon={<Icon name="dots" size={15} />}
              items={[
                { id: "up", label: t("settings:decision.moveUp"), disabled: index === 0, onSelect: () => onMove(-1) },
                {
                  id: "down",
                  label: t("settings:decision.moveDown"),
                  disabled: index === count - 1,
                  onSelect: () => onMove(1),
                },
                { id: "remove", label: t("settings:decision.remove"), destructive: true, separatorBefore: true, onSelect: onRemove },
              ]}
            />
          ) : (
            <span className="flex items-center gap-1">
              <IconButton icon="chevronUp" size="xs" label={t("settings:decision.moveUp")} disabled={index === 0} onClick={() => onMove(-1)} />
              <IconButton
                icon="chevronDown"
                size="xs"
                label={t("settings:decision.moveDown")}
                disabled={index === count - 1}
                onClick={() => onMove(1)}
              />
              <IconButton icon="close" size="xs" label={t("settings:decision.remove")} onClick={onRemove} />
            </span>
          )}
        </div>

        {ep.provider === "custom" && (
          <div className={a.epFields}>
            <label className={a.epField}>
              <span className={a.caption}>{t("settings:decision.urlLabel")}</span>
              <FxInput
                fxSize="sm"
                mono
                label={t("settings:decision.urlLabel")}
                value={baseUrl}
                onChange={(e) => setBaseUrl(e.target.value)}
                onBlur={() => baseUrl.trim() !== ep.baseUrl && onChange({ ...ep, baseUrl: baseUrl.trim() })}
                placeholder="https://…/v1/decisions"
                spellCheck={false}
                className={inputCls}
              />
            </label>
            <div className={a.epField}>
              <span className={a.caption}>{t("settings:decision.formatLabel")}</span>
              <div>
                <Segmented<"openrouter" | "openai">
                  value={ep.format === "openai" ? "openai" : "openrouter"}
                  options={[
                    { value: "openrouter", label: t("settings:decision.format.openrouter") },
                    { value: "openai", label: t("settings:decision.format.openai") },
                  ]}
                  onChange={(format) => onChange({ ...ep, format })}
                />
              </div>
            </div>
          </div>
        )}

        <div className={a.epFields}>
          <label className={a.epField}>
            <span className={a.caption}>{t("settings:decision.modelLabel")}</span>
            <FxInput
              fxSize="sm"
              mono
              label={t("settings:decision.modelLabel")}
              value={model}
              onChange={(e) => setModel(e.target.value)}
              onBlur={() => model.trim() !== ep.model && onChange({ ...ep, model: model.trim() })}
              placeholder={defaultModel(ep)}
              spellCheck={false}
              list={listId}
              className={inputCls}
            />
            <datalist id={listId}>
              {MODEL_SUGGESTIONS[ep.provider].map((id) => (
                <option key={id} value={id} />
              ))}
            </datalist>
          </label>
          <div className={a.epField}>
            <span className={a.caption}>{t("settings:decision.keyLabel")}</span>
            <div className={a.inline}>
              <FxInput
                fxSize="sm"
                fxClassName="min-w-0 flex-1"
                mono
                label={t("settings:decision.keyLabel")}
                type="password"
                value={apiKey}
                onChange={(e) => setApiKey(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") void saveKey();
                }}
                placeholder={
                  ep.provider === "openai"
                    ? t("settings:decision.keyPlaceholderOpenai")
                    : t("settings:decision.keyPlaceholder")
                }
                autoComplete="off"
                className={inputCls}
              />
              <Button
                size="sm"
                variant={apiKey.trim() ? "primary" : "secondary"}
                busy={savingKey}
                onClick={() => void saveKey()}
              >
                {t("settings:ai.save")}
              </Button>
            </div>
          </div>
        </div>

        {result && (
          <p className={a.result} data-ok={result.ok ? "true" : "false"} role="status">
            <span className={a.dot} />
            {result.ok
              ? t("settings:decision.testOk", {
                  model: result.model,
                  ms: result.latencyMs,
                  pct: Math.round(result.probability * 100),
                })
              : t("settings:decision.testFailedOne", { detail: result.error })}
          </p>
        )}
      </div>
    </div>
  );
}
