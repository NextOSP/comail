import { describe, expect, it } from "vitest";
import type { FolderInfo } from "../ipc/types";
import { moveDestination, sharedMoveFolders } from "./moveFolders";

function folder(id: number, accountId: number, imapName: string, role: string | null = null, delimiter = "/"): FolderInfo {
  return { id, accountId, imapName, displayName: imapName, role, delimiter };
}

describe("move destinations for a selection", () => {
  const archive = folder(1, 1, "Archive", "archive");
  const folders = [
    archive, folder(2, 1, "Receipts"), folder(3, 1, "Private"),
    folder(4, 2, "[Gmail]/All Mail", "archive"), folder(5, 2, "Receipts"),
  ];
  it("offers common special-use folders and exact custom paths", () => {
    expect(sharedMoveFolders(folders, [1, 2, 1]).map(f => f.id)).toEqual([1, 2]);
    expect(moveDestination(folders, archive, 2)?.id).toBe(4);
    expect(sharedMoveFolders(folders, [2]).map(f => f.id)).toEqual([4, 5]);
  });
  it("excludes ambiguous matches, unknown accounts and different folder hierarchies", () => {
    expect(sharedMoveFolders([...folders, folder(6, 2, "Other", "archive")], [1, 2]).map(f => f.id)).toEqual([2]);
    expect(sharedMoveFolders(folders, [1, undefined])).toEqual([]);
    expect(moveDestination([folder(7, 2, "Receipts", null, ".")], folders[1], 2)).toBeUndefined();
  });
});
