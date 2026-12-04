import { describe, expect, it } from "vitest";
import { fillSnippet, OPEN_PLACEHOLDER } from "./snippetFill";

const to = { name: "Ada Lovelace", email: "ada@example.com" };
const from = { name: "Grace Hopper", email: "grace@example.com" };

describe("fillSnippet", () => {
  it("fills the recipient's and the sender's names", () => {
    expect(fillSnippet("Hi {first_name}, {full_name} <{email}>. {my_first_name}", { to, from })).toBe(
      "Hi Ada, Ada Lovelace <ada@example.com>. Grace",
    );
  });

  it("accepts double braces and any case", () => {
    expect(fillSnippet("Dear {{First_Name}} {{LAST_NAME}}", { to })).toBe("Dear Ada Lovelace");
  });

  it("reads 'Last, First' names the right way round", () => {
    expect(fillSnippet("{first_name} / {last_name}", { to: { name: "Lovelace, Ada", email: "a@x" } })).toBe(
      "Ada / Lovelace",
    );
  });

  it("leaves unknown values and custom placeholders to fill in", () => {
    const out = fillSnippet("Hi {first_name}, about {project}", { to: { name: null, email: "a@x" } });
    expect(out).toBe("Hi {first_name}, about {project}");
    expect(OPEN_PLACEHOLDER.exec(out)?.[0]).toBe("{first_name}");
  });
});
