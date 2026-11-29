import { describe, expect, it } from "vitest";
import type { FolderInfo } from "../ipc/types";
import { buildFolderTree, folderLeafName } from "./folders";

const folder = (id: number, imapName: string, displayName: string): FolderInfo => ({
  id,
  accountId: 1,
  imapName,
  displayName,
  delimiter: "/",
  role: null,
});

describe("folder names", () => {
  it("labels folders with the decoded name, not the modified UTF-7 wire name", () => {
    const parent = folder(1, "&BB8EQAQ+BDUEOgRCBEs-", "Проекты");
    const child = folder(2, "&BB8EQAQ+BDUEOgRCBEs-/&BBAEQARFBDgEMg-", "Проекты/Архив");

    expect(folderLeafName(child)).toBe("Архив");

    const tree = buildFolderTree([child, parent]);
    expect(tree).toHaveLength(1);
    expect(tree[0].name).toBe("Проекты");
    expect(tree[0].folder?.imapName).toBe("&BB8EQAQ+BDUEOgRCBEs-");
    expect(tree[0].children.map((n) => n.name)).toEqual(["Архив"]);
    expect(tree[0].children[0].folder?.id).toBe(2);
  });
});
