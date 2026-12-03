import { openUrl } from "@tauri-apps/plugin-opener";
import { forwardRef, useEffect, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { Settings } from "../../ipc/types";
import { updateSettings } from "../../queries/settings";
import { GoogleLogo, MicrosoftLogo } from "../onboarding/connect";
import { Icon } from "../ui/Icon";
import { FxInput } from "./betaKit";
import { Button, inputCls, SettingsGroup } from "./panelKit";

export type OAuthAppId = "google" | "ms";

type Field = "googleClientId" | "googleClientSecret" | "msClientId" | "msClientSecret";

/** Full setup guide on GitHub; packaged builds ship no docs folder. */
const OAUTH_DOCS_URL = "https://github.com/NextOSP/comail/blob/master/docs/oauth-setup.md";

const open = (url: string) => {
  void openUrl(url).catch(() => window.open(url, "_blank"));
};

/** Whether sign-in with this provider can start: its client ID is filled in. */
export function oauthReady(settings: Settings | undefined, id: OAuthAppId): boolean {
  if (!settings) return false;
  return Boolean((id === "google" ? settings.googleClientId : settings.msClientId).trim());
}

/** One text field bound to a Settings key, saved on blur or Enter. Full width
 *  and monospace, so long client IDs stay readable. */
function OAuthField({
  settings,
  field,
  label,
  hint,
  placeholder,
  secret,
}: {
  settings: Settings;
  field: Field;
  label: string;
  hint?: string;
  placeholder: string;
  secret?: boolean;
}) {
  const { t } = useTranslation();
  const [value, setValue] = useState(settings[field]);
  const [reveal, setReveal] = useState(false);
  useEffect(() => setValue(settings[field]), [settings, field]);

  const commit = () => {
    if (value.trim() === settings[field]) return;
    void updateSettings({ [field]: value.trim() });
  };

  return (
    <div className="flex flex-col gap-1.5">
      <div className="text-sm font-medium text-ink">{label}</div>
      <div className="flex items-center gap-2">
        <FxInput
          fxClassName="min-w-0 flex-1"
          label={label}
          mono
          type={secret && !reveal ? "password" : "text"}
          value={value}
          onChange={(e) => setValue(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => {
            if (e.key === "Enter") commit();
          }}
          placeholder={placeholder}
          autoComplete="off"
          spellCheck={false}
          className={`${inputCls} min-w-0 flex-1 font-mono !text-sm`}
        />
        {secret && (
          <Button
            size="md"
            variant="ghost"
            icon="eye"
            aria-pressed={reveal}
            onClick={() => setReveal((v) => !v)}
          >
            {reveal ? t("settings:oauth.hide") : t("settings:oauth.show")}
          </Button>
        )}
      </div>
      {hint && <div className="text-xs text-ink-faint">{hint}</div>}
    </div>
  );
}

function ProviderPanel({
  logo,
  title,
  subtitle,
  ready,
  expanded,
  onToggle,
  children,
}: {
  logo: ReactNode;
  title: string;
  subtitle: string;
  ready: boolean;
  expanded: boolean;
  onToggle: () => void;
  children: ReactNode;
}) {
  const { t } = useTranslation();
  return (
    <div>
      <button
        type="button"
        aria-expanded={expanded}
        onClick={onToggle}
        className="flex w-full items-center gap-3 px-4 py-3 text-left hover:bg-bg2 focus-visible:outline focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent"
      >
        <span className="flex size-8 shrink-0 items-center justify-center rounded-control border border-hairline bg-bg1">
          {logo}
        </span>
        <span className="min-w-0 flex-1">
          <span className="block text-sm font-medium text-ink">{title}</span>
          <span className="block truncate text-xs text-ink-faint">{subtitle}</span>
        </span>
        <span
          className={`inline-flex shrink-0 items-center gap-1.5 rounded-full px-2 py-0.5 text-xs ${
            ready ? "bg-ok/10 text-ok" : "bg-bg2 text-ink-muted"
          }`}
        >
          <span className="size-1.5 rounded-full" style={{ background: ready ? "var(--ok)" : "var(--text-faint)" }} />
          {ready ? t("settings:oauth.ready") : t("settings:oauth.notSetUp")}
        </span>
        <Icon
          name="chevronDown"
          size={16}
          className={`shrink-0 text-ink-muted transition-transform ${expanded ? "rotate-180" : ""}`}
        />
      </button>
      {expanded && <div className="flex flex-col gap-4 border-t border-hairline bg-bg0/40 px-4 py-4">{children}</div>}
    </div>
  );
}

function SetupSteps({
  steps,
  linkLabel,
  url,
  note,
}: {
  steps: string[];
  linkLabel: string;
  url: string;
  note?: string;
}) {
  const { t } = useTranslation();
  return (
    <details className="group rounded-control border border-hairline bg-bg1">
      <summary className="flex cursor-pointer list-none items-center gap-2 px-3 py-2 text-sm text-ink-muted select-none hover:text-ink [&::-webkit-details-marker]:hidden">
        <Icon name="chevronRight" size={14} className="shrink-0 transition-transform group-open:rotate-90" />
        <span className="flex-1">{t("settings:oauth.howTo")}</span>
      </summary>
      <div className="flex flex-col gap-3 border-t border-hairline px-3 py-3 text-sm leading-relaxed text-ink-muted">
        <ol className="flex flex-col gap-2">
          {steps.map((k, i) => (
            <li key={k} className="flex gap-2.5">
              <span className="flex size-5 shrink-0 items-center justify-center rounded-full bg-bg2 text-2xs font-medium text-ink-muted tabular-nums">
                {i + 1}
              </span>
              <span className="min-w-0">{t(`settings:oauth.guide.${k}`)}</span>
            </li>
          ))}
        </ol>
        {note && <p className="rounded-control bg-bg2 px-2.5 py-1.5 text-xs text-ink-faint">{note}</p>}
        <div>
          <Button size="sm" icon="popOut" onClick={() => open(url)}>
            {linkLabel}
          </Button>
        </div>
      </div>
    </details>
  );
}

/** The Google and Microsoft app registrations sign-in needs, one panel each
 *  with its own status, fields and steps. */
export const OAuthApps = forwardRef<
  HTMLDivElement,
  { settings: Settings; expanded: OAuthAppId | null; onExpand: (id: OAuthAppId | null) => void }
>(function OAuthApps({ settings, expanded, onExpand }, ref) {
  const { t } = useTranslation();
  const toggle = (id: OAuthAppId) => onExpand(expanded === id ? null : id);
  return (
    <div ref={ref} className="scroll-mt-4">
      <SettingsGroup
        title={t("settings:section.oauthApps")}
        description={t("settings:oauth.shortDescription")}
        actions={
          <Button size="sm" variant="ghost" icon="popOut" onClick={() => open(OAUTH_DOCS_URL)}>
            {t("settings:oauth.guide.viewDocs")}
          </Button>
        }
        flush
      >
        <div className="divide-y divide-hairline">
          <ProviderPanel
            logo={<GoogleLogo size={16} />}
            title={t("settings:oauth.guide.googleTitle")}
            subtitle={t("settings:oauth.googleSubtitle")}
            ready={oauthReady(settings, "google")}
            expanded={expanded === "google"}
            onToggle={() => toggle("google")}
          >
            <OAuthField
              settings={settings}
              field="googleClientId"
              label={t("settings:oauth.googleClientIdLabel")}
              placeholder={t("settings:oauth.googleClientIdPlaceholder")}
            />
            <OAuthField
              settings={settings}
              field="googleClientSecret"
              label={t("settings:oauth.googleClientSecretLabel")}
              hint={t("settings:oauth.googleClientSecretHint")}
              placeholder={t("settings:oauth.googleClientSecretPlaceholder")}
              secret
            />
            <SetupSteps
              steps={["g1", "g2", "g3", "g4", "g5", "g6", "g7"]}
              linkLabel={t("settings:oauth.guide.openGoogle")}
              url="https://console.cloud.google.com/apis/credentials"
            />
          </ProviderPanel>
          <ProviderPanel
            logo={<MicrosoftLogo size={16} />}
            title={t("settings:oauth.guide.msTitle")}
            subtitle={t("settings:oauth.msSubtitle")}
            ready={oauthReady(settings, "ms")}
            expanded={expanded === "ms"}
            onToggle={() => toggle("ms")}
          >
            <OAuthField
              settings={settings}
              field="msClientId"
              label={t("settings:oauth.msClientIdLabel")}
              hint={t("settings:oauth.msClientIdHint")}
              placeholder={t("settings:oauth.msClientIdPlaceholder")}
            />
            <OAuthField
              settings={settings}
              field="msClientSecret"
              label={t("settings:oauth.msClientSecretLabel")}
              hint={t("settings:oauth.msClientSecretHint")}
              placeholder={t("settings:oauth.msClientSecretPlaceholder")}
              secret
            />
            <SetupSteps
              steps={["m1", "m2", "m3", "m4", "m5", "m6"]}
              linkLabel={t("settings:oauth.guide.openMs")}
              url="https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade"
              note={t("settings:oauth.guide.msNote")}
            />
          </ProviderPanel>
        </div>
      </SettingsGroup>
    </div>
  );
});
