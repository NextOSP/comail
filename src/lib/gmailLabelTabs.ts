import type { Account, FolderInfo } from "../ipc/types";
import { isUserFolder } from "./folders";

/** Gmail labels shown in IMAP are already synced as folders. Never mix labels
 * across accounts or show Gmail's system folders as user label tabs. */
export function gmailLabelFolders(
  enabled: boolean,
  accountId: number | null,
  accounts: Account[] | undefined,
  folders: FolderInfo[] | undefined,
): FolderInfo[] {
  if (!enabled || !accounts || !folders) return [];
  const account = accountId == null
    ? accounts.length === 1 ? accounts[0] : undefined
    : accounts.find((item) => item.id === accountId);
  if (account?.provider !== "gmail") return [];
  return folders
    .filter((folder) => {
      if (folder.accountId !== account.id || !isUserFolder(folder)) return false;
      const root = folder.imapName.split(folder.delimiter ?? "/")[0].toLowerCase();
      return root !== "[gmail]" && root !== "[google mail]";
    })
    .sort((a, b) => a.displayName.localeCompare(b.displayName) || a.id - b.id);
}
