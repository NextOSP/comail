import { describe, expect, it } from "vitest";
import { isWebhookToken, isWebhookUrl, webhookHost } from "./webhook";

describe("webhook rule action", () => {
  it("accepts absolute http(s) URLs only", () => {
    expect(isWebhookUrl(" https://hooks.example.com/a/b?key=1 ")).toBe(true);
    expect(isWebhookUrl("http://127.0.0.1:5678/webhook/mail")).toBe(true);
    for (const bad of [
      "",
      "   ",
      "hooks.example.com/a",
      "/hooks/mail",
      "ftp://example.com/a",
      "file:///etc/passwd",
      "javascript:alert(1)",
      "mailto:me@example.com",
      "https://",
      `https://example.com/${"a".repeat(2048)}`,
    ]) {
      expect(isWebhookUrl(bad), bad).toBe(false);
    }
  });

  it("summarizes a target by host, never the secret path or query", () => {
    expect(webhookHost("https://hooks.example.com/services/T0/B0/s3cret?key=1")).toBe("hooks.example.com");
    expect(webhookHost("http://localhost:5678/webhook/abc")).toBe("localhost:5678");
    expect(webhookHost("not a url")).toBe("");
  });

  it("accepts tokens that can travel in a header", () => {
    expect(isWebhookToken("s3cret_Key-123.~+/=")).toBe(true);
    for (const bad of ["", "two words", "line\nbreak", "tab\t", "clé", "a".repeat(4097)]) {
      expect(isWebhookToken(bad), bad).toBe(false);
    }
  });
});
