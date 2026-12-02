import { describe, expect, it } from "vitest";
import type { WebhookTestResult } from "../ipc/types";
import {
  isWebhookToken,
  isWebhookUrl,
  normalizeWebhookToken,
  webhookHost,
  webhookOrigin,
  webhookTestOutcome,
} from "./webhook";

describe("webhook rule action", () => {
  it("accepts https URLs, and http to this computer only", () => {
    expect(isWebhookUrl(" https://hooks.example.com/a/b?key=1 ")).toBe(true);
    for (const local of [
      "http://127.0.0.1:5678/webhook/mail",
      "http://localhost:5678/webhook/mail",
      "http://LocalHost/hook",
      "http://[::1]:5678/webhook/mail",
    ]) {
      expect(isWebhookUrl(local), local).toBe(true);
    }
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
      // Plain http that leaves this computer.
      "http://hooks.example.com/a",
      "http://192.168.1.20:5678/webhook/mail",
      "http://10.0.0.1/hook",
      "http://localhost.example.com/hook",
      "http://[::ffff:127.0.0.1]/hook",
    ]) {
      expect(isWebhookUrl(bad), bad).toBe(false);
    }
  });

  it("summarizes a target by host, never the secret path or query", () => {
    expect(webhookHost("https://hooks.example.com/services/T0/B0/s3cret?key=1")).toBe("hooks.example.com");
    expect(webhookHost("http://localhost:5678/webhook/abc")).toBe("localhost:5678");
    expect(webhookHost("not a url")).toBe("");
  });

  it("keys a token to the scheme, host and port, not the path", () => {
    const origin = webhookOrigin("https://one.example/hook?key=1");
    expect(origin).toBe("https://one.example");
    expect(webhookOrigin("https://one.example:443/v2")).toBe(origin);
    for (const moved of [
      "https://two.example/hook",
      "https://one.example:8443/hook",
      "http://localhost/hook",
    ]) {
      expect(webhookOrigin(moved), moved).not.toBe(origin);
    }
    expect(webhookOrigin("http://hooks.example.com/a")).toBe("");
  });

  it("accepts tokens that can travel in a header", () => {
    expect(isWebhookToken("s3cret_Key-123.~+/=")).toBe(true);
    for (const bad of ["", "two words", "line\nbreak", "tab\t", "clé", "a".repeat(4097)]) {
      expect(isWebhookToken(bad), bad).toBe(false);
    }
  });

  it("drops a pasted Bearer prefix, which Comail adds itself", () => {
    expect(normalizeWebhookToken("  a1B2c3D4e5f6 ")).toBe("a1B2c3D4e5f6");
    expect(normalizeWebhookToken("Bearer a1B2c3D4e5f6")).toBe("a1B2c3D4e5f6");
    expect(normalizeWebhookToken("bearer   a1B2c3D4e5f6")).toBe("a1B2c3D4e5f6");
    // Only a prefix followed by the token: a token that starts with the word
    // stays whole.
    expect(normalizeWebhookToken("BearerToken123")).toBe("BearerToken123");
    expect(normalizeWebhookToken("")).toBe("");
    expect(isWebhookToken(normalizeWebhookToken("Bearer a1B2c3D4e5f6"))).toBe(true);
  });

  it("explains what a test POST got back", () => {
    const answer = (status: number | null, extra: Partial<WebhookTestResult> = {}) =>
      webhookTestOutcome({
        ok: status != null && status >= 200 && status < 300,
        status,
        latencyMs: 120,
        failure: null,
        detail: null,
        sentToken: true,
        ...extra,
      });
    expect(answer(204)).toEqual({
      ok: true,
      key: "webhookTestOk",
      values: { status: 204, ms: 120 },
      withoutToken: false,
    });
    expect(answer(200, { sentToken: false }).withoutToken).toBe(true);
    expect(answer(401).key).toBe("webhookTestAuth");
    expect(answer(403, { sentToken: false }).withoutToken).toBe(true);
    expect(answer(404).key).toBe("webhookTestUrl");
    expect(answer(405).key).toBe("webhookTestUrl");
    expect(answer(302).key).toBe("webhookTestRedirect");
    expect(answer(500)).toEqual({
      ok: false,
      key: "webhookTestStatus",
      values: { status: 500 },
      withoutToken: false,
    });
    expect(answer(null, { failure: "timeout" }).key).toBe("webhookTestTimeout");
    expect(answer(null, { failure: "connect", detail: "tcp connect error" })).toEqual({
      ok: false,
      key: "webhookTestConnect",
      values: { detail: "tcp connect error" },
      withoutToken: false,
    });
    expect(answer(null, { failure: "network" }).key).toBe("webhookTestNetwork");
  });
});
