// The browser fixture keeps its virtual files in memory for the current session.
import type { Settings, SettingsFileInfo, SettingsTransferKind } from "./types";

export const MOCK_SETTINGS_PATH = "comail-demo-settings.json";

interface Payload {
  settings: Partial<Settings>;
  hasAiKey: boolean;
}

interface FileEntry {
  kind: SettingsTransferKind;
  exportedAt: number;
  contents: Payload | { ciphertext: ArrayBuffer; salt: Uint8Array<ArrayBuffer>; iv: Uint8Array<ArrayBuffer> };
}

const files = new Map<string, FileEntry>();
const encoder = new TextEncoder();
const localKeys = new Set(["signatures", "signatureList", "signatureDefaults", "accountThemes",
  "accountColors", "accountShortNames", "voiceProfile", "voiceLearnedAt"]);
const secretKeys = new Set(["googleClientSecret", "msClientSecret", "zoomClientSecret"]);

function permitted(key: string, kind: SettingsTransferKind, includeSecrets: boolean) {
  return !localKeys.has(key) && (includeSecrets || !secretKeys.has(key)) &&
    (kind === "all" || /^(ai|decision|embedding|translate)/.test(key) || key === "voiceDrafting" || key === "autoLabelsEnabled");
}

async function encryptionKey(password: string, salt: Uint8Array<ArrayBuffer>) {
  const raw = await crypto.subtle.importKey("raw", encoder.encode(password), "PBKDF2", false, ["deriveKey"]);
  return crypto.subtle.deriveKey({ name: "PBKDF2", hash: "SHA-256", iterations: 210_000, salt },
    raw, { name: "AES-GCM", length: 256 }, false, ["encrypt", "decrypt"]);
}

export async function exportMockSettings(path: string, kind: SettingsTransferKind, settings: Settings,
  hasAiKey: boolean, includeSecrets: boolean, password: string | null) {
  const values = Object.fromEntries(Object.entries(settings).filter(([key]) => permitted(key, kind, includeSecrets)));
  const payload: Payload = { settings: structuredClone(values), hasAiKey: includeSecrets && hasAiKey };
  const file: FileEntry = { kind, exportedAt: Date.now(), contents: payload };
  if (password) {
    const salt = crypto.getRandomValues(new Uint8Array(16));
    const iv = crypto.getRandomValues(new Uint8Array(12));
    const key = await encryptionKey(password, salt);
    const ciphertext = await crypto.subtle.encrypt({ name: "AES-GCM", iv }, key, encoder.encode(JSON.stringify(payload)));
    file.contents = { ciphertext, salt, iv };
  }
  files.set(path, file);
}

function getFile(path: string): FileEntry {
  const file = files.get(path);
  if (!file) throw new Error("not_settings_file");
  return file;
}

async function unlock(file: FileEntry, password: string | null): Promise<Payload> {
  if (!("ciphertext" in file.contents)) return structuredClone(file.contents);
  if (!password) throw new Error("password_required");
  const { salt, iv, ciphertext } = file.contents;
  const key = await encryptionKey(password, salt);
  try {
    const bytes = await crypto.subtle.decrypt({ name: "AES-GCM", iv }, key, ciphertext);
    return JSON.parse(new TextDecoder().decode(bytes)) as Payload;
  } catch {
    throw new Error("wrong_password");
  }
}

export async function inspectMockSettings(path: string, password: string | null): Promise<SettingsFileInfo> {
  const file = getFile(path);
  const encrypted = "ciphertext" in file.contents;
  const payload = encrypted && !password ? null : await unlock(file, password);
  return { kind: file.kind, exportedAt: file.exportedAt, appVersion: "demo", encrypted,
    settingCount: payload ? Object.keys(payload.settings).length : null,
    secretNames: payload ? (payload.hasAiKey ? ["aiApiKey"] : []) : null };
}

export async function importMockSettings(path: string, password: string | null, includeSecrets: boolean) {
  const file = getFile(path);
  const payload = await unlock(file, password);
  const settings: Partial<Settings> = Object.fromEntries(Object.entries(payload.settings)
    .filter(([key]) => permitted(key, file.kind, includeSecrets)));
  return { settings, summary: { kind: file.kind, settingsApplied: Object.keys(settings).length,
    secretsApplied: Number(includeSecrets && payload.hasAiKey) } };
}
