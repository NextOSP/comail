import { open as openFileDialog, save as saveFileDialog } from "@tauri-apps/plugin-dialog";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { call } from "../../ipc/commands";
import { MOCK_MODE } from "../../ipc/mock";
import { MOCK_SETTINGS_PATH } from "../../ipc/mockTransfer";
import { parseError } from "../../ipc/errors";
import type { SettingsFileInfo, SettingsTransferKind } from "../../ipc/types";
import {
  applyPortablePrefs,
  AUTOSTART_PREF,
  autostartPref,
  collectPortablePrefs,
} from "../../lib/portablePrefs";
import { queryClient } from "../../queries/client";
import { useUi } from "../../stores/ui";
import { Button } from "../ui/Button";
import { Segmented, Toggle } from "../ui/Field";
import { FxInput, useBetaUi } from "./betaKit";
import { SettingRow, SettingsGroup } from "./panelKit";
import { dateLocale } from "../../lib/dateLocale";

/** Stable ids from settings_transfer.rs -> translated text. */
const KNOWN_ERRORS = new Set([
  "not_settings_file",
  "newer_version",
  "damaged",
  "unknown_encryption",
  "password_required",
  "wrong_password",
  "incompatible",
]);

const inputCls =
  "w-full rounded-control border border-hairline bg-bg0 px-3 py-1.5 text-base text-ink outline-none placeholder:text-ink-faint focus:border-accent/60";

/**
 * Settings > About > "Export and import settings": write the AI section or
 * every setting to a JSON file (optionally with the AI keys, optionally
 * password-encrypted) to keep as a backup or share with a friend, and read
 * one back.
 */
/** This device's interface preferences, plus "Open at login" (#204). */
async function localPrefs(): Promise<Record<string, string>> {
  const prefs = collectPortablePrefs();
  if (!MOCK_MODE) {
    try {
      prefs[AUTOSTART_PREF] = (await call("autostart_enabled", {})) ? "1" : "0";
    } catch {
      /* no login item support here */
    }
  }
  return prefs;
}

export function TransferSettings() {
  const { t } = useTranslation();
  const pushToast = useUi((s) => s.pushToast);
  const beta = useBetaUi();
  const errorText = (err: unknown) => {
    const { message } = parseError(err);
    return KNOWN_ERRORS.has(message) ? t(`settings:transfer.errors.${message}`) : message;
  };

  // ---- export ----
  const [kind, setKind] = useState<SettingsTransferKind>("ai");
  const [withKeys, setWithKeys] = useState(true);
  const [encrypt, setEncrypt] = useState(true);
  const [pw, setPw] = useState("");
  const [pw2, setPw2] = useState("");
  const [exporting, setExporting] = useState(false);
  const pwMismatch = encrypt && pw2.length > 0 && pw !== pw2;
  // Say why Export is greyed out as soon as something is typed.
  const pwTooShort = encrypt && pw.length > 0 && pw.length < 6;
  const exportBlocked = encrypt && (pw.length < 6 || pw !== pw2);

  async function onExport() {
    if (exportBlocked) return;
    const dest = MOCK_MODE ? MOCK_SETTINGS_PATH : await saveFileDialog({
      defaultPath: kind === "ai" ? "comail-ai-settings.json" : "comail-settings.json",
      filters: [{ name: "JSON", extensions: ["json"] }],
    });
    if (!dest) return;
    setExporting(true);
    try {
      await call("export_settings", {
        kind,
        includeSecrets: withKeys,
        password: encrypt ? pw : null,
        path: dest,
        local: kind === "all" ? await localPrefs() : undefined,
      });
      pushToast({ kind: "info", message: t(MOCK_MODE ? "settings:transfer.exportedDemo" : "settings:transfer.exported") });
      setPw("");
      setPw2("");
    } catch (err) {
      pushToast({ kind: "error", message: errorText(err) });
    } finally {
      setExporting(false);
    }
  }

  // ---- import ----
  const [file, setFile] = useState<{ path: string; info: SettingsFileInfo } | null>(null);
  const [importPw, setImportPw] = useState("");
  const [importKeys, setImportKeys] = useState(true);
  const [busy, setBusy] = useState(false);
  const [importError, setImportError] = useState<string | null>(null);
  const unlocked = file != null && file.info.settingCount != null;

  async function onPick() {
    const picked = MOCK_MODE ? MOCK_SETTINGS_PATH : await openFileDialog({
      multiple: false,
      directory: false,
      filters: [{ name: "JSON", extensions: ["json"] }],
    });
    if (typeof picked !== "string") return;
    setImportError(null);
    setImportPw("");
    try {
      const info = await call("inspect_settings_file", { path: picked, password: null });
      setFile({ path: picked, info });
      setImportKeys(true);
    } catch (err) {
      setFile(null);
      pushToast({ kind: "error", message: errorText(err) });
    }
  }

  async function onUnlock() {
    if (!file || !importPw) return;
    setBusy(true);
    setImportError(null);
    try {
      const info = await call("inspect_settings_file", { path: file.path, password: importPw });
      setFile({ path: file.path, info });
    } catch (err) {
      setImportError(errorText(err));
    } finally {
      setBusy(false);
    }
  }

  async function onApply() {
    if (!file) return;
    setBusy(true);
    setImportError(null);
    try {
      const summary = await call("import_settings", {
        path: file.path,
        password: file.info.encrypted ? importPw : null,
        includeSecrets: importKeys,
      });
      await queryClient.invalidateQueries({ queryKey: ["settings"] });
      // AI status (configured / model), the model list (fetched with the old
      // endpoint or key, maybe refused) and usage all follow the new setup.
      await Promise.all(
        ["aiStatus", "aiModels", "aiUsage"].map((key) =>
          queryClient.invalidateQueries({ queryKey: [key] }),
        ),
      );
      pushToast({
        kind: "info",
        message: t("settings:transfer.imported", {
          settings: summary.settingsApplied,
          keys: summary.secretsApplied,
        }),
      });
      setFile(null);
      setImportPw("");
      // An "all" file may also bring snippets, labels and inbox tabs, which
      // change what the inbox shows: refresh everything.
      await queryClient.invalidateQueries();
      const autostart = autostartPref(summary.local);
      if (autostart != null && !MOCK_MODE) {
        try {
          if ((await call("autostart_enabled", {})) !== autostart) {
            await call("set_autostart", { enabled: autostart });
          }
        } catch {
          /* the OS refused the login item: the rest still applies */
        }
      }
      // Interface preferences are read once at startup: reload to apply them.
      if (applyPortablePrefs(summary.local)) {
        pushToast({ kind: "info", message: t("settings:transfer.reloading") });
        window.setTimeout(() => window.location.reload(), 1500);
      }
    } catch (err) {
      setImportError(errorText(err));
    } finally {
      setBusy(false);
    }
  }

  const fileName = file?.path.split(/[\\/]/).pop() ?? "";
  const hasKeys = (file?.info.secretNames?.length ?? 0) > 0;

  return (
    <SettingsGroup
      title={t("settings:transfer.section")}
      description={t(MOCK_MODE ? "settings:transfer.descriptionDemo" : "settings:transfer.description")}
    >
      <SettingRow label={t("settings:transfer.what")} hint={t(`settings:transfer.whatHint.${kind}`)}>
        <Segmented<SettingsTransferKind>
          value={kind}
          onChange={setKind}
          options={[
            { value: "ai", label: t("settings:transfer.kind.ai") },
            { value: "all", label: t("settings:transfer.kind.all") },
          ]}
        />
      </SettingRow>
      <SettingRow label={t("settings:transfer.includeKeys")} hint={t(`settings:transfer.includeKeysHint.${kind}`)}>
        <Toggle checked={withKeys} onChange={setWithKeys} label={t("settings:transfer.includeKeys")} />
      </SettingRow>
      <SettingRow
        label={t("settings:transfer.encrypt")}
        hint={
          withKeys && !encrypt ? (
            <span className="text-danger">{t("settings:transfer.plainKeysWarning")}</span>
          ) : (
            t("settings:transfer.encryptHint")
          )
        }
      >
        <Toggle checked={encrypt} onChange={setEncrypt} label={t("settings:transfer.encrypt")} />
      </SettingRow>
      {encrypt && (
        <SettingRow label={t("settings:transfer.password")} hint={t("settings:transfer.passwordHint")} stacked>
          <div className="flex flex-wrap gap-2">
            <FxInput
              type="password"
              autoComplete="new-password"
              value={pw}
              onChange={(e) => setPw(e.target.value)}
              placeholder={t("settings:transfer.password")}
              aria-label={t("settings:transfer.password")}
              className={`${inputCls} max-w-[240px]`}
              fxClassName="min-w-[200px] flex-1"
              error={pwTooShort ? t("settings:transfer.tooShort") : undefined}
            />
            <FxInput
              type="password"
              autoComplete="new-password"
              value={pw2}
              onChange={(e) => setPw2(e.target.value)}
              placeholder={t("settings:transfer.confirmPassword")}
              aria-label={t("settings:transfer.confirmPassword")}
              className={`${inputCls} max-w-[240px]`}
              fxClassName="min-w-[200px] flex-1"
              error={pwMismatch ? t("settings:transfer.mismatch") : undefined}
            />
          </div>
          {pwTooShort && !beta && <p className="mt-1 text-xs text-danger">{t("settings:transfer.tooShort")}</p>}
          {pwMismatch && !beta && <p className="mt-1 text-xs text-danger">{t("settings:transfer.mismatch")}</p>}
        </SettingRow>
      )}
      <SettingRow label={t("settings:transfer.exportLabel")} hint={t("settings:transfer.exportHint")}>
        <Button size="sm" variant="primary" busy={exporting} disabled={exportBlocked} onClick={() => void onExport()}>
          {t("settings:transfer.export")}
        </Button>
      </SettingRow>

      <SettingRow label={t("settings:transfer.importLabel")} hint={t("settings:transfer.importHint")}>
        <Button size="sm" onClick={() => void onPick()}>
          {t("settings:transfer.chooseFile")}
        </Button>
      </SettingRow>
      {file && (
        <SettingRow
          label={fileName}
          hint={t("settings:transfer.fileSummary", {
            kind: t(`settings:transfer.kind.${file.info.kind}`),
            date: new Date(file.info.exportedAt).toLocaleString(dateLocale()),
            version: file.info.appVersion,
          })}
          stacked
        >
          <div className="flex flex-col gap-3">
            {file.info.encrypted && !unlocked ? (
              <form
                className="flex flex-wrap items-center gap-2"
                onSubmit={(e) => {
                  e.preventDefault();
                  void onUnlock();
                }}
              >
                <FxInput
                  type="password"
                  autoComplete="off"
                  value={importPw}
                  onChange={(e) => setImportPw(e.target.value)}
                  placeholder={t("settings:transfer.filePassword")}
                  aria-label={t("settings:transfer.filePassword")}
                  className={`${inputCls} max-w-[260px]`}
                  fxClassName="min-w-[220px] flex-1"
                />
                <Button size="sm" type="submit" busy={busy} disabled={!importPw}>
                  {t("settings:transfer.unlock")}
                </Button>
              </form>
            ) : (
              <>
                <p className="text-sm text-ink-muted">
                  {t("settings:transfer.contains", { count: file.info.settingCount ?? 0 })}
                  {hasKeys && ` ${t("settings:transfer.containsKeys", { count: file.info.secretNames!.length })}`}
                </p>
                {hasKeys && (
                  <div className="flex items-center justify-between gap-4">
                    <span className="text-sm text-ink">{t("settings:transfer.importKeys")}</span>
                    <Toggle checked={importKeys} onChange={setImportKeys} label={t("settings:transfer.importKeys")} />
                  </div>
                )}
                <p className="text-xs text-ink-faint">{t(`settings:transfer.replaceWarning.${file.info.kind}`)}</p>
                <div className="flex justify-end gap-2">
                  <Button size="sm" variant="ghost" onClick={() => setFile(null)}>
                    {t("settings:transfer.cancel")}
                  </Button>
                  <Button size="sm" variant="primary" busy={busy} onClick={() => void onApply()}>
                    {t("settings:transfer.apply")}
                  </Button>
                </div>
              </>
            )}
            {importError && <p className="text-xs text-danger">{importError}</p>}
          </div>
        </SettingRow>
      )}
    </SettingsGroup>
  );
}
