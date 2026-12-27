import { useQuery } from "@tanstack/react-query";
import { useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { call } from "../../ipc/commands";
import { errorMessage, parseError } from "../../ipc/errors";
import type { Account, AccountMarker, Provider, Settings, SyncState } from "../../ipc/types";
import { accountColor, accountLabel } from "../../lib/format";
import { queryClient } from "../../queries/client";
import { useAccounts, useSenderAvatar, useSettings } from "../../queries/hooks";
import { useUi } from "../../stores/ui";
import { Icon } from "../ui/Icon";
import { Modal } from "../ui/Modal";
import { SWATCHES } from "./LabelsPanel";
import { updateSettings } from "../../queries/settings";
import { useBetaUi } from "../../lib/betaUi";
import { EmaylerLogo, GoogleLogo, ImapForm, MicrosoftLogo } from "../onboarding/connect";
import onb from "../onboarding/onboarding.module.css";
import { OAuthApps, oauthReady, type OAuthAppId } from "./OAuthApps";
import { fx, FxButton, FxFormField } from "./betaKit";
import {
  Button,
  ConfirmButton,
  EmptyState,
  inputCls,
  Segmented,
  SettingRow,
  SettingsGroup,
  Toggle,
} from "./panelKit";

const SYNC_DOT: Record<SyncState, string> = {
  idle: "var(--ok)",
  syncing: "var(--info)",
  error: "var(--danger)",
  needs_reauth: "var(--danger)",
  offline: "var(--bg4)",
};

type AccountTheme = Settings["theme"];

/**
 * Connected accounts as a clean list (Attio / Notion Mail pattern): one row per
 * account with its marker, name, provider and status. Everything editable lives
 * in an Edit dialog with an explicit Save, so nothing changes by accident.
 */
export function AccountsSection() {
  const { t } = useTranslation();
  const { data: accounts } = useAccounts();
  const { data: settings } = useSettings();
  // The marker style applies to the BETA list; the classic list keeps its dot.
  const beta = useBetaUi();
  const pushToast = useUi((s) => s.pushToast);
  const [oauthBusy, setOauthBusy] = useState<Provider | null>(null);
  const [editing, setEditing] = useState<Account | null>(null);
  const [imapOpen, setImapOpen] = useState(false);
  const imapRef = useRef<HTMLDivElement>(null);
  const openImap = () => {
    setImapOpen(true);
    // Bring the form into view and put the cursor in its first field.
    requestAnimationFrame(() => {
      imapRef.current?.scrollIntoView({ block: "nearest", behavior: "smooth" });
      imapRef.current?.querySelector<HTMLInputElement>("input[type=email], input")?.focus({ preventScroll: true });
    });
  };
  const [reauthId, setReauthId] = useState<number | null>(null);

  const oauth = async (provider: "gmail" | "microsoft" | "emayler") => {
    setOauthBusy(provider);
    try {
      await call("start_oauth", { provider });
      await queryClient.invalidateQueries({ queryKey: ["accounts"] });
      pushToast({ kind: "info", message: t("settings:accounts.connected") });
    } catch (err) {
      const { message } = parseError(err);
      if (!message.includes("sign-in cancelled")) {
        pushToast(
          message.includes("no OAuth app configured")
            ? { kind: "info", message: t("settings:accounts.configureOauthFirst"), durationMs: 6000 }
            : { kind: "error", message: errorMessage(err), durationMs: 12_000 },
        );
      }
    } finally {
      setOauthBusy(null);
    }
  };

  const cancelOauth = () => {
    void call("cancel_oauth", {}).catch(() => {});
  };

  const reauth = async (accountId: number, email: string) => {
    if (reauthId === accountId) {
      cancelOauth();
      return;
    }
    setReauthId(accountId);
    try {
      await call("reauth_account", { accountId });
      await queryClient.invalidateQueries({ queryKey: ["accounts"] });
      pushToast({ kind: "info", message: t("settings:sync.reauthDone", { email }) });
    } catch (err) {
      const message = errorMessage(err);
      if (!message.includes("sign-in cancelled")) {
        pushToast({ kind: "error", message: t("settings:sync.reauthFailed", { email, detail: message }) });
      }
    } finally {
      setReauthId(null);
    }
  };

  const list = accounts ?? [];
  const [oauthOpen, setOauthOpen] = useState<OAuthAppId | null>(null);
  const oauthRef = useRef<HTMLDivElement>(null);

  // Signing in needs the provider's app registration; without one, open its
  // setup panel instead of starting a sign-in that can only fail.
  const startOAuth = (provider: "gmail" | "microsoft" | "emayler") => {
    if (oauthBusy === provider) return cancelOauth();
    // Emayler ships a built-in client ID: nothing to set up first.
    if (provider === "emayler") return void oauth(provider);
    const app: OAuthAppId = provider === "gmail" ? "google" : "ms";
    if (!oauthReady(settings, app)) {
      setOauthOpen(app);
      requestAnimationFrame(() => oauthRef.current?.scrollIntoView({ behavior: "smooth", block: "start" }));
      return;
    }
    void oauth(provider);
  };

  const addOptions: {
    id: "gmail" | "microsoft" | "emayler" | "imap";
    logo: ReactNode;
    title: string;
    hint: string;
  }[] = [
    { id: "gmail", logo: <GoogleLogo size={20} />, title: t("settings:accounts.addGoogleTitle"), hint: t("settings:accounts.addGoogleHint") },
    { id: "microsoft", logo: <MicrosoftLogo size={20} />, title: t("settings:accounts.addMicrosoftTitle"), hint: t("settings:accounts.addMicrosoftHint") },
    { id: "emayler", logo: <EmaylerLogo size={20} />, title: t("settings:accounts.addEmaylerTitle"), hint: t("settings:accounts.addEmaylerHint") },
    { id: "imap", logo: <Icon name="mail" size={18} className="text-ink-muted" />, title: t("settings:accounts.addImapTitle"), hint: t("settings:accounts.addImapHint") },
  ];

  return (
    <section>
      <SettingsGroup
        title={t("settings:accounts.listTitle")}
        description={list.length > 0 ? t("settings:accounts.listHint", { count: list.length }) : undefined}
        flush
      >
        {list.length === 0 ? (
          <div className="p-4">
            <EmptyState icon="users" title={t("settings:accounts.empty")} />
          </div>
        ) : (
          <ul className="divide-y divide-hairline">
            {list.map((a) => (
              <AccountRow
                key={a.id}
                account={a}
                settings={settings}
                reauthBusy={reauthId === a.id}
                reauthDisabled={reauthId != null && reauthId !== a.id}
                onReauth={() => void reauth(a.id, a.email)}
                onEdit={() => setEditing(a)}
              />
            ))}
          </ul>
        )}
      </SettingsGroup>

      <SettingsGroup title={t("settings:accounts.addTitle")} flush={!imapOpen}>
        {/* Other email opens its form right here, in place of the choices,
            instead of a second dialog stacked on Settings. */}
        {imapOpen ? (
          <div ref={imapRef} className={`co-fade-in ${onb.scope} ${fx.scope}`}>
            <ImapForm onDone={() => setImapOpen(false)} onBack={() => setImapOpen(false)} />
          </div>
        ) : (
        <div className="grid grid-cols-2 gap-2 p-2">
          {addOptions.map((o) => {
            const waiting = o.id !== "imap" && oauthBusy === o.id;
            const needsSetup =
              o.id !== "imap" && o.id !== "emayler" && !oauthReady(settings, o.id === "gmail" ? "google" : "ms");
            return (
              <button
                key={o.id}
                type="button"
                disabled={oauthBusy != null && !waiting}
                onClick={() => (o.id === "imap" ? openImap() : startOAuth(o.id))}
                className={`group flex flex-col items-start gap-3 rounded-control border p-3 text-left transition-colors disabled:cursor-not-allowed disabled:opacity-50 ${
                  waiting ? "border-accent bg-accent/5" : "border-transparent hover:border-hairline hover:bg-bg2"
                }`}
              >
                <span className="flex w-full items-center justify-between">
                  <span className="flex size-9 items-center justify-center rounded-control border border-hairline bg-bg1">
                    {o.logo}
                  </span>
                  <Icon
                    name="plus"
                    size={14}
                    className="text-ink-faint opacity-0 transition-opacity group-hover:opacity-100"
                  />
                </span>
                <span className="min-w-0">
                  <span className="block text-sm font-medium text-ink">{o.title}</span>
                  <span className="mt-0.5 block text-xs text-ink-faint">
                    {waiting
                      ? t("settings:accounts.waitingBrowser")
                      : needsSetup
                        ? t("settings:accounts.needsSetup")
                        : o.hint}
                  </span>
                </span>
              </button>
            );
          })}
        </div>
        )}
      </SettingsGroup>

      {settings && <OAuthApps ref={oauthRef} settings={settings} expanded={oauthOpen} onExpand={setOauthOpen} />}

      <SettingsGroup title={t("settings:accounts.displayTitle")}>
        <SettingRow label={t("settings:accounts.showBadges")} hint={t("settings:accounts.showBadgesHint")}>
          <Toggle
            label={t("settings:accounts.showBadges")}
            checked={settings?.showAccountBadges ?? true}
            onChange={(showAccountBadges) => void updateSettings({ showAccountBadges })}
          />
        </SettingRow>
        {beta && (settings?.showAccountBadges ?? true) && (
          <SettingRow label={t("settings:accounts.marker")} hint={t("settings:accounts.markerHint")}>
            <Segmented<AccountMarker>
              value={settings?.accountMarker ?? "label"}
              options={[
                { value: "label", label: t("settings:accounts.markerLabel") },
                { value: "ring", label: t("settings:accounts.markerRing") },
                { value: "stripe", label: t("settings:accounts.markerStripe") },
              ]}
              onChange={(accountMarker) => void updateSettings({ accountMarker })}
            />
          </SettingRow>
        )}
      </SettingsGroup>

      {editing &&
        settings &&
        createPortal(
          <AccountDialog account={editing} settings={settings} onClose={() => setEditing(null)} />,
          document.body,
        )}
    </section>
  );
}

const STATUS_TONE: Record<SyncState, string> = {
  idle: "bg-ok/10 text-ok",
  syncing: "bg-info/10 text-info",
  error: "bg-danger/10 text-danger",
  needs_reauth: "bg-danger/10 text-danger",
  offline: "bg-bg2 text-ink-muted",
};

/** The account's color, photo and provider. */
export function AccountFace({ account: a, settings }: { account: Account; settings: Settings | undefined }) {
  const { t } = useTranslation();
  const name = settings?.accountShortNames?.[String(a.id)] || accountLabel(a);
  const color = accountColor(a, settings?.accountColors);
  return (
    <span className="relative shrink-0" aria-hidden>
      <span
        className="relative flex size-9 items-center justify-center overflow-hidden rounded-full text-sm font-semibold text-white"
        style={{ background: color }}
      >
        {name.slice(0, 1).toUpperCase()}
        <AccountPhoto email={a.email} enabled={settings?.showSenderPhotos ?? true} />
      </span>
      <span
        className="absolute -right-0.5 -bottom-0.5 flex size-4 items-center justify-center rounded-full border border-hairline bg-bg1"
        title={t(`settings:accounts.provider.${a.provider}`)}
      >
        <ProviderMark provider={a.provider} />
      </span>
    </span>
  );
}

function ProviderMark({ provider }: { provider: Provider }) {
  if (provider === "gmail") return <GoogleLogo size={10} />;
  if (provider === "microsoft") return <MicrosoftLogo size={10} />;
  if (provider === "emayler") return <EmaylerLogo size={10} />;
  return <Icon name="mail" size={10} className="text-ink-muted" />;
}

function AccountRow({
  account: a,
  settings,
  reauthBusy,
  reauthDisabled,
  onReauth,
  onEdit,
}: {
  account: Account;
  settings: Settings | undefined;
  reauthBusy: boolean;
  reauthDisabled: boolean;
  onReauth: () => void;
  onEdit: () => void;
}) {
  const { t } = useTranslation();
  const name = settings?.accountShortNames?.[String(a.id)] || accountLabel(a);
  const signedOut = a.syncState === "needs_reauth";
  return (
    <li className={`group flex items-center gap-3 px-4 py-3 ${signedOut ? "bg-danger/5" : ""}`}>
      <AccountFace account={a} settings={settings} />
      <span className="min-w-0 flex-1">
        <span className="block truncate text-sm font-medium text-ink">{name}</span>
        <span className="block truncate text-xs text-ink-faint">{a.email}</span>
      </span>
      <span
        className={`inline-flex shrink-0 items-center gap-1.5 rounded-full px-2 py-0.5 text-xs ${STATUS_TONE[a.syncState]}`}
        title={signedOut ? t("settings:accounts.signedOut") : undefined}
      >
        <span className="size-1.5 rounded-full" style={{ background: SYNC_DOT[a.syncState] }} />
        {signedOut
          ? t("settings:accounts.signedOutShort")
          : a.syncState === "idle"
            ? t("settings:accounts.statusOk")
            : t(`common:syncState.${a.syncState}`)}
      </span>
      {signedOut && a.authKind === "password" && (
        <Button variant="primary" size="sm" onClick={onEdit}>{t("settings:accounts.passwordNew")}</Button>
      )}
      {signedOut && a.authKind !== "password" && (
        <Button variant="primary" size="sm" busy={reauthBusy} disabled={reauthDisabled} onClick={onReauth}>
          {reauthBusy
            ? t("settings:sync.reauthWaiting")
            : t("common:reauthBanner.action", { provider: t(`settings:accounts.provider.${a.provider}`) })}
        </Button>
      )}
      <Button size="sm" variant="ghost" icon="edit" onClick={onEdit} aria-label={t("settings:accounts.editNamed", { email: a.email })}>
        {t("settings:accounts.edit")}
      </Button>
    </li>
  );
}

/** Matches the backend cap (DISPLAY_NAME_MAX_CHARS) and Gmail's own limit. */
const SENDER_NAME_MAX_LENGTH = 60;

/** Edit one account: sender name, inbox label, marker color, theme. Saved in
 *  one go; removal sits in its own danger section. */
function AccountDialog({
  account: a,
  settings,
  onClose,
}: {
  account: Account;
  settings: Settings;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const pushToast = useUi((s) => s.pushToast);
  const key = String(a.id);
  const initial = {
    senderName: a.displayName ?? "",
    name: settings.accountShortNames?.[key] ?? "",
    color: settings.accountColors?.[key] ?? "",
    theme: (settings.accountThemes?.[key] ?? "system") as AccountTheme,
  };
  const [senderName, setSenderName] = useState(initial.senderName);
  const [name, setName] = useState(initial.name);
  const [color, setColor] = useState(initial.color);
  const [theme, setTheme] = useState<AccountTheme>(initial.theme);
  const [saving, setSaving] = useState(false);
  const beta = useBetaUi();
  const senderDirty = senderName.trim() !== initial.senderName;
  const dirty =
    senderDirty || name.trim() !== initial.name || color !== initial.color || theme !== initial.theme;

  const save = async () => {
    setSaving(true);
    const names = { ...settings.accountShortNames };
    const colors = { ...settings.accountColors };
    if (name.trim()) names[key] = name.trim();
    else delete names[key];
    if (color) colors[key] = color;
    else delete colors[key];
    try {
      if (senderDirty) {
        await call("set_account_display_name", { accountId: a.id, name: senderName.trim() });
        void queryClient.invalidateQueries({ queryKey: ["accounts"] });
      }
      await updateSettings({
        accountShortNames: names,
        accountColors: colors,
        accountThemes: { ...settings.accountThemes, [key]: theme },
      });
      pushToast({ kind: "info", message: t("settings:accounts.saved") });
      onClose();
    } catch (err) {
      pushToast({ kind: "error", message: errorMessage(err) });
    } finally {
      setSaving(false);
    }
  };

  const remove = async () => {
    try {
      await call("remove_account", { accountId: a.id });
      pushToast({ kind: "info", message: t("settings:accounts.removed", { email: a.email }) });
      onClose();
    } catch (err) {
      pushToast({ kind: "error", message: t("settings:accounts.removeFailed", { detail: errorMessage(err) }) });
    } finally {
      void queryClient.invalidateQueries({ queryKey: ["accounts"] });
      void queryClient.invalidateQueries({ queryKey: ["threads"] });
      void queryClient.invalidateQueries({ queryKey: ["unreadCounts"] });
    }
  };

  const previewColor = color || accountColor(a);
  const previewName = name.trim() || accountLabel(a);

  return (
    <Modal
      onClose={onClose}
      width={480}
      top="14vh"
      closeOnEsc
      labelledBy="account-dialog-title"
      className={beta ? fx.scope : undefined}
      title={beta ? t("settings:accounts.editTitle") : undefined}
      description={beta ? `${a.email} · ${t(`settings:accounts.provider.${a.provider}`)}` : undefined}
    >
      {!beta && (
      <header className="flex items-center gap-3 border-b border-hairline px-5 py-4">
        <span
          className="flex size-9 shrink-0 items-center justify-center rounded-full text-base font-semibold text-white"
          style={{ background: previewColor }}
          aria-hidden
        >
          {previewName.slice(0, 1).toUpperCase()}
        </span>
        <div className="min-w-0 flex-1">
          <h2 id="account-dialog-title" className="text-md font-semibold text-ink">
            {t("settings:accounts.editTitle")}
          </h2>
          <p className="truncate text-sm text-ink-faint">
            {a.email} · {t(`settings:accounts.provider.${a.provider}`)}
          </p>
        </div>
        <button
          type="button"
          onClick={onClose}
          className="rounded-control p-1.5 text-ink-faint hover:bg-bg2 hover:text-ink"
          aria-label={t("settings:accounts.cancel")}
        >
          <Icon name="close" size={14} />
        </button>
      </header>
      )}

      <div className={beta ? "flex flex-col gap-5" : "flex flex-col gap-5 px-5 py-5"}>
        {a.authKind === "password" && <PasswordRow account={a} />}

        <FxFormField
          label={t("settings:accounts.senderNameLabel")}
          hint={t("settings:accounts.senderNameHint")}
          className={inputCls}
          value={senderName}
          placeholder={a.email}
          maxLength={SENDER_NAME_MAX_LENGTH}
          spellCheck={false}
          autoFocus={!(a.authKind === "password" && a.syncState === "needs_reauth")}
          onChange={(e) => setSenderName(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && dirty) void save();
          }}
        />

        <FxFormField
          label={t("settings:accounts.nameLabel")}
          hint={t("settings:accounts.nameHint")}
          className={inputCls}
          value={name}
          placeholder={accountLabel(a)}
          maxLength={24}
          spellCheck={false}
          onChange={(e) => setName(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && dirty) void save();
          }}
        />

        <div className="flex flex-col gap-2">
          <span className={beta ? fx.settingLabel : "text-xs font-medium text-ink-faint"}>
            {t("settings:accounts.colorLabel")}
          </span>
          <div className="flex flex-wrap items-center gap-2">
            <FxButton
              type="button"
              onClick={() => setColor("")}
              aria-pressed={!color}
              fx={fx.chip}
              className={`flex h-7 items-center gap-1.5 rounded-full border px-2.5 text-xs transition-colors ${
                !color ? "border-accent text-ink" : "border-hairline text-ink-muted hover:bg-bg2"
              }`}
            >
              <span className="size-2.5 rounded-full" style={{ background: accountColor(a) }} />
              {t("settings:accounts.colorAuto")}
            </FxButton>
            {/* Any colour, beyond the presets (#165). */}
            <label
              className={`relative flex size-7 cursor-pointer items-center justify-center overflow-hidden rounded-full transition ${
                color && !SWATCHES.includes(color) ? "ring-2 ring-accent ring-offset-2 ring-offset-bg1" : "hover:scale-110"
              }`}
              style={{
                background: color && !SWATCHES.includes(color)
                  ? color
                  : "conic-gradient(#ef4444, #f59e0b, #22c55e, #06b6d4, #6366f1, #d946ef, #ef4444)",
              }}
              title={t("settings:accounts.colorCustom")}
            >
              <input
                type="color"
                aria-label={t("settings:accounts.colorCustom")}
                className="absolute inset-0 size-full cursor-pointer opacity-0"
                value={/^#[0-9a-f]{6}$/i.test(color) ? color : accountColor(a)}
                onChange={(e) => setColor(e.target.value)}
              />
              {color && !SWATCHES.includes(color) && <Icon name="check" size={12} className="text-white" />}
            </label>
            {SWATCHES.map((c) => (
              <button
                key={c}
                type="button"
                aria-label={c}
                aria-pressed={color === c}
                onClick={() => setColor(c)}
                className={`flex size-7 items-center justify-center rounded-full transition ${
                  color === c ? "ring-2 ring-accent ring-offset-2 ring-offset-bg1" : "hover:scale-110"
                }`}
                style={{ background: c }}
              >
                {color === c && <Icon name="check" size={12} className="text-white" />}
              </button>
            ))}
          </div>
        </div>

        {a.provider === "microsoft" && a.authKind === "oauth2" && <OrgPhotosRow accountId={a.id} />}

        <div className="flex flex-col gap-2">
          <span className={beta ? fx.settingLabel : "text-xs font-medium text-ink-faint"}>
            {t("settings:accounts.themeLabel")}
          </span>
          <div>
            <Segmented<AccountTheme>
              value={theme}
              onChange={setTheme}
              options={[
                { value: "system", label: t("settings:accounts.themeInherit") },
                { value: "snow", label: t("settings:theme.light") },
                { value: "carbon", label: t("settings:theme.dark") },
              ]}
            />
          </div>
        </div>

        <div className="flex items-center justify-between gap-4 rounded-card border border-danger/25 bg-danger/5 px-4 py-3">
          <div className="min-w-0">
            <div className="text-base font-medium text-ink">{t("settings:accounts.dangerTitle")}</div>
            <div className="mt-0.5 text-xs text-ink-faint">{t("settings:accounts.dangerHint")}</div>
          </div>
          <ConfirmButton
            label={t("settings:accounts.remove")}
            confirmLabel={t("settings:accounts.reallyRemove")}
            onConfirm={() => void remove()}
          />
        </div>
      </div>

      <footer
        className={
          beta
            ? "mt-6 flex items-center justify-end gap-2"
            : "flex items-center justify-end gap-2 border-t border-hairline px-5 py-3"
        }
      >
        <Button variant="ghost" onClick={onClose}>
          {t("settings:accounts.cancel")}
        </Button>
        <Button variant="primary" busy={saving} disabled={!dirty} onClick={() => void save()}>
          {t("settings:accounts.save")}
        </Button>
      </footer>
    </Modal>
  );
}

/** A new password for an account that signs in with one. It is stored only
 *  after the mail server has accepted it. */
function PasswordRow({ account: a }: { account: Account }) {
  const { t } = useTranslation();
  const pushToast = useUi((s) => s.pushToast);
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const save = async () => {
    if (!password || busy) return;
    setBusy(true);
    setError("");
    try {
      await call("set_account_password", { accountId: a.id, password });
      setPassword("");
      void queryClient.invalidateQueries({ queryKey: ["accounts"] });
      pushToast({ kind: "info", message: t("settings:accounts.passwordSaved") });
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="flex flex-col gap-2">
      <FxFormField
        type="password"
        autoComplete="new-password"
        label={t(a.syncState === "needs_reauth" ? "settings:accounts.passwordNew" : "settings:accounts.password")}
        hint={t("settings:accounts.passwordHint")}
        className={inputCls}
        value={password}
        autoFocus={a.syncState === "needs_reauth"}
        onChange={(e) => setPassword(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") void save();
        }}
      />
      {error && <p role="alert" className="text-xs text-danger">{error}</p>}
      <div>
        <Button size="sm" busy={busy} disabled={!password} onClick={() => void save()}>
          {t("settings:accounts.passwordSave")}
        </Button>
      </div>
    </div>
  );
}

/** Microsoft 365: colleagues' photos from the organization's directory. Shown
 *  once the account can tell; "Allow" asks for the permission in the browser. */
function OrgPhotosRow({ accountId }: { accountId: number }) {
  const { t } = useTranslation();
  const beta = useBetaUi();
  const pushToast = useUi((s) => s.pushToast);
  const [busy, setBusy] = useState(false);
  const { data: status, refetch } = useQuery({
    queryKey: ["orgPhotos", accountId],
    queryFn: () => call("org_photos_status", { accountId }),
    staleTime: 60_000,
    retry: false,
  });
  if (status !== "on" && status !== "off") return null;
  const allow = async () => {
    setBusy(true);
    try {
      await call("allow_org_photos", { accountId });
      await refetch();
      // Senders looked up before now were answered without the directory.
      void queryClient.invalidateQueries({ queryKey: ["senderAvatar"] });
    } catch (err) {
      const message = errorMessage(err);
      if (!message.includes("sign-in cancelled")) pushToast({ kind: "error", message });
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="flex items-center justify-between gap-4">
      <div className="min-w-0">
        <div className={beta ? fx.settingLabel : "text-xs font-medium text-ink-faint"}>
          {t("settings:accounts.orgPhotos")}
        </div>
        <div className={beta ? fx.settingHint : "mt-0.5 text-xs text-ink-faint"}>
          {t(status === "on" ? "settings:accounts.orgPhotosOn" : "settings:accounts.orgPhotosOff")}
        </div>
      </div>
      {status === "on" ? (
        <span className="inline-flex shrink-0 items-center gap-1 text-sm text-ok">
          <Icon name="check" size={14} />
          {t("settings:accounts.orgPhotosAllowed")}
        </span>
      ) : (
        <Button variant="secondary" busy={busy} onClick={() => void allow()}>
          {t("settings:accounts.orgPhotosAllow")}
        </Button>
      )}
    </div>
  );
}

/** The account's own picture over its initial, when one is found (#173). */
function AccountPhoto({ email, enabled }: { email: string; enabled: boolean }) {
  const { data: src } = useSenderAvatar(email, enabled);
  const [failed, setFailed] = useState<string | null>(null);
  if (!src || failed === src) return null;
  return (
    <img
      src={src}
      alt=""
      draggable={false}
      className="absolute inset-0 size-full bg-white object-cover"
      onError={() => setFailed(src)}
    />
  );
}
