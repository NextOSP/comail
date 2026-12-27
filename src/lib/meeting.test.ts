import { describe, expect, it } from "vitest";
import { isTeamsLink, meetingAsked, meetingBlock, nextMeetingStart } from "./meeting";

describe("meetings", () => {
  it("finds the service a text asks for", () => {
    expect(meetingAsked("Zoom with Bob tomorrow 2pm")).toBe("zoom");
    expect(meetingAsked("họp Teams ngày mai 9h")).toBe("teams");
    expect(meetingAsked("online meeting friday")).toBe("any");
    expect(meetingAsked("google meet at 3")).toBeNull();
    expect(meetingAsked("lunch with the team")).toBeNull();
  });

  it("recognizes Teams links by host only", () => {
    expect(isTeamsLink("https://teams.microsoft.com/l/meetup-join/1")).toBe(true);
    expect(isTeamsLink("https://teams.live.com/meet/1")).toBe(true);
    expect(isTeamsLink("https://evil.example/teams.microsoft.com")).toBe(false);
    expect(isTeamsLink("https://teams.microsoft.com.evil.example/")).toBe(false);
    expect(isTeamsLink(null)).toBe(false);
  });

  it("starts on a half hour that is still ahead", () => {
    const at = (h: number, m: number) => Date.UTC(2027, 0, 5, h, m);
    expect(nextMeetingStart(at(9, 10))).toBe(at(9, 30));
    expect(nextMeetingStart(at(9, 28))).toBe(at(10, 0));
  });

  it("escapes what goes into the email", () => {
    const html = meetingBlock(
      { title: "A <b> & c", startsAt: 0, endsAt: 1_800_000, joinUrl: 'https://x.test/"a' },
      "Join",
    );
    expect(html).toContain("A &lt;b&gt; &amp; c");
    expect(html).not.toContain('/"a');
  });
});
