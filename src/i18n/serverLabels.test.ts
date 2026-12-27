import { describe, expect, it } from "vitest";
import en from "./locales/en/server.json";
import es from "./locales/es/server.json";
import fr from "./locales/fr/server.json";
import vi from "./locales/vi/server.json";
import zh from "./locales/zh/server.json";

type Tree = { [key: string]: string | Tree };
const flat = (tree: Tree, at = ""): [string, string][] =>
  Object.entries(tree).flatMap(([key, value]) =>
    typeof value === "string" ? [[at + key, value] as [string, string]] : flat(value, `${at}${key}.`));
const isPlural = (key: string) => /_(one|many)$/.test(key);
const placeholders = (text: string) => [...text.matchAll(/\{\{\w+\}\}/g)].map((m) => m[0]).sort();

describe("server labels", () => {
  const english = new Map(flat(en));

  it.each(Object.entries({ es, fr, vi, zh }))("%s has every text with the same placeholders", (_, catalog) => {
    const own = new Map(flat(catalog));
    const keys = (m: Map<string, string>) => [...m.keys()].filter((k) => !isPlural(k)).sort();
    expect(keys(own)).toEqual(keys(english));
    for (const [key, text] of own) {
      const source = english.get(key) ?? english.get(key.replace(/_many$/, "_other"))!;
      expect(text, key).toBeTruthy();
      expect(placeholders(text), key).toEqual(placeholders(source));
    }
  });
});
