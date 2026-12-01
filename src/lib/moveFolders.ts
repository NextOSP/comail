import type { FolderInfo } from "../ipc/types";

/** Match special-use folders by role and custom folders by their exact wire path. */
export function moveDestination(
  folders: FolderInfo[],
  selected: FolderInfo,
  accountId: number,
): FolderInfo | undefined {
  if (selected.accountId === accountId) return selected;
  const matches = folders.filter((folder) => folder.accountId === accountId &&
    (selected.role != null
      ? folder.role === selected.role
      : folder.role == null && folder.imapName === selected.imapName && folder.delimiter === selected.delimiter));
  return matches.length === 1 ? matches[0] : undefined;
}

export function sharedMoveFolders(folders: FolderInfo[], accounts: (number | undefined)[]): FolderInfo[] {
  const [first, ...rest] = new Set(accounts);
  if (first == null || rest.includes(undefined)) return [];
  return folders.filter((folder) => folder.accountId === first &&
    rest.every((account) => account != null && moveDestination(folders, folder, account)));
}
