import { describe, expect, it } from "vitest";
import { moveRecipient, type RecipientLists } from "./recipients";

const ada = { name: "Ada", email: "ada@example.com" };
const bob = { name: null, email: "bob@example.com" };
const lists = (over: Partial<RecipientLists> = {}): RecipientLists => ({ to: [ada, bob], cc: [], bcc: [], ...over });

describe("moveRecipient", () => {
  it("moves a recipient and keeps its name", () => {
    expect(moveRecipient(lists(), ada.email, "to", "cc")).toEqual({ to: [bob], cc: [ada] });
  });

  it("appends after the recipients already there", () => {
    expect(moveRecipient(lists({ to: [ada], bcc: [bob] }), ada.email, "to", "bcc")).toEqual({
      to: [],
      bcc: [bob, ada],
    });
  });

  it("does not duplicate an address the target already has, in any case", () => {
    const upper = { name: null, email: "ADA@example.com" };
    expect(moveRecipient(lists({ cc: [upper] }), ada.email, "to", "cc")).toEqual({ to: [bob], cc: [upper] });
  });

  it("ignores a drop on the same field", () => {
    expect(moveRecipient(lists(), ada.email, "to", "to")).toBeNull();
  });

  it("ignores an address that is no longer in the source", () => {
    expect(moveRecipient(lists(), "gone@example.com", "to", "cc")).toBeNull();
  });
});
