import { describe, expect, it } from "vitest";
import { cleanReason, describeSendFailure } from "./sendError";

const OUTLOOK_DISABLED =
  "auth failed: smtp auth: permanent error (535): 5.7.139 Authentication unsuccessful, " +
  "SmtpClientAuthentication is disabled for the Tenant. Visit https://aka.ms/smtp_auth_disabled " +
  "for more information. [KL1PR0401CA0035.apcprd04.prod.outlook.com 2026-12-14T08:01:22.695Z 08DF59087FC49ED9]";

describe("describeSendFailure", () => {
  it("says an admin turned SMTP off instead of asking to sign in again", () => {
    expect(describeSendFailure(OUTLOOK_DISABLED)).toEqual({
      kind: "adminDisabledSmtp",
      reason: "",
      helpUrl: "https://aka.ms/smtp_auth_disabled",
    });
  });

  it("treats a refused password as a sign-in problem, without the codes", () => {
    expect(
      describeSendFailure("auth failed: smtp auth: permanent error (535): 5.7.3 Authentication unsuccessful [AB12.prod.outlook.com]"),
    ).toEqual({ kind: "signInRefused", reason: "Authentication unsuccessful" });
  });

  it("keeps other reasons, trimmed", () => {
    expect(describeSendFailure("smtp send: permanent error (552): 5.3.4 Message size exceeds fixed limit")).toEqual({
      kind: "other",
      reason: "Message size exceeds fixed limit",
    });
    expect(describeSendFailure(null)).toEqual({ kind: "other", reason: "" });
  });

  it("caps very long reasons", () => {
    expect(cleanReason("x".repeat(400)).length).toBe(138);
  });
});
