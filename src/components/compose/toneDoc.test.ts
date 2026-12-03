import { describe, expect, it } from "vitest";
import { diffDoc, docText, instructionsFor, parseDoc, wordCount } from "./toneDoc";

describe("parseDoc / docText", () => {
  it("splits paragraphs into sentences and keeps sign-off lines", () => {
    const text = "Hi Ana,\n\nThanks for the deck. Slide 7 looks right!\n\nBest,\nDean";
    const doc = parseDoc(text);
    expect(doc).toEqual([
      { segments: ["Hi Ana,"] },
      { segments: ["Thanks for the deck.", "Slide 7 looks right!"] },
      { segments: ["Best,", "Dean"], lines: true },
    ]);
    expect(docText(doc)).toBe(text);
    expect(wordCount(doc)).toBe(12);
  });
});

describe("diffDoc", () => {
  it("flags only the words that are new", () => {
    const before = parseDoc("Hi Ana,\n\nThanks for the deck.");
    const after = parseDoc("Dear Ana Moreau,\n\nThank you for the deck.");
    expect(diffDoc(before, after)).toEqual([
      [[true, false, true]],
      [[true, true, false, false, false]],
    ]);
  });

  it("ignores case and punctuation when matching words", () => {
    const flags = diffDoc(parseDoc("thanks, ana"), parseDoc("Thanks Ana."));
    expect(flags.flat(2)).toEqual([false, false]);
  });
});

describe("instructionsFor", () => {
  it("asks for a Dear greeting when formal and Hi when casual", () => {
    expect(instructionsFor({ formality: 2, detail: 1, voice: "neutral" })).toContain("'Dear <first name> <last name>,'");
    expect(instructionsFor({ formality: 0, detail: 0, voice: "friendly" })).toMatch(/'Hi <first name>,'.*friendly voice/);
  });
});
