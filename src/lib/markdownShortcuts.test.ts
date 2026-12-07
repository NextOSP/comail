import { describe, expect, it } from "vitest";
import { matchBlockMarker, matchInlineMarkdown } from "./markdownShortcuts";

describe("matchBlockMarker", () => {
  it.each([
    ["- ", "ul"], ["* ", "ul"], ["1. ", "ol"], ["> ", "quote"],
    ["# ", "h1"], ["## ", "h2"], ["### ", "h3"], ["# ", "h1"],
  ])("%j starts %s", (line, kind) => expect(matchBlockMarker(line)).toBe(kind));

  it.each(["#### ", "x- ", "-", "2. ", "#hashtag "])("%j is left alone", (line) =>
    expect(matchBlockMarker(line)).toBeNull(),
  );
});

describe("matchInlineMarkdown", () => {
  it.each([
    ["Make it **bold**", { start: 8, text: "bold", style: "bold" }],
    ["__bold__", { start: 0, text: "bold", style: "bold" }],
    ["see *this one*", { start: 4, text: "this one", style: "italic" }],
    ["(_x_", { start: 1, text: "x", style: "italic" }],
    ["~~gone~~", { start: 0, text: "gone", style: "strikeThrough" }],
  ])("%j", (upto, expected) => expect(matchInlineMarkdown(upto)).toEqual(expected));

  it.each([
    "snake_case_name_",
    "2*3*",
    "* not italic *",
    "**bold*",
    "**",
    "a ** b **",
    "word_",
  ])("%j is left alone", (upto) => expect(matchInlineMarkdown(upto)).toBeNull());
});
