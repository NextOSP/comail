import { describe, expect, it } from "vitest";
import { displaySubject, forwardSubject, replySubject } from "./subject";

describe("displaySubject", () => {
  it.each([
    ["Re: Plans", "Plans"],
    ["RE: AW: Re: AW: Termin", "Termin"],
    ["Fwd: Re: Plans", "Plans"],
    ["WG: FW: Angebot", "Angebot"],
    ["Re[2]: Plans", "Plans"],
    ["Re : Tr : Facture", "Facture"],
    ["Trả lời: RE: Báo giá tem RFID", "Báo giá tem RFID"],
    ["Trả lời: Báo giá".normalize("NFD"), "Báo giá"],
    ["回复：转发: 会议", "会议"],
    ["Re: [team] Re: Standup", "[team] Standup"],
    ["[team] AW: Standup", "[team] Standup"],
  ])("%s -> %s", (subject, shown) => expect(displaySubject(subject)).toBe(shown));

  it.each([
    "Plans",
    "Regarding: the plan",
    "Response: yes",
    "Ref: 12345",
    "Re-think the plan",
    "Plans Re: Monday",
    "[team] Standup",
    "[NextOSP/comail] Bug: search",
  ])("leaves %s alone", (subject) => expect(displaySubject(subject)).toBe(subject));

  it("never turns a subject into nothing", () => {
    expect(displaySubject("Re:")).toBe("Re:");
    expect(displaySubject("Re: Fwd: ")).toBe("Re: Fwd:");
    expect(displaySubject("")).toBe("");
    expect(displaySubject(null)).toBe("");
  });
});

describe("reply and forward subjects", () => {
  it("adds one marker, and none when it's there already", () => {
    expect(replySubject("Plans", (s) => `Re: ${s}`)).toBe("Re: Plans");
    expect(replySubject("RE: Plans", (s) => `Re: ${s}`)).toBe("RE: Plans");
    expect(forwardSubject("Plans", (s) => `Fwd: ${s}`)).toBe("Fwd: Plans");
    expect(forwardSubject("Fwd: Plans", (s) => `Fwd: ${s}`)).toBe("Fwd: Plans");
  });

  it("recognizes the app's own French and Spanish markers", () => {
    expect(replySubject("Re : Facture", (s) => `Re : ${s}`)).toBe("Re : Facture");
    expect(forwardSubject("Tr : Facture", (s) => `Tr : ${s}`)).toBe("Tr : Facture");
    expect(forwardSubject("Rv: Factura", (s) => `Rv: ${s}`)).toBe("Rv: Factura");
  });
});
