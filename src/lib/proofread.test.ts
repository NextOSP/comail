import { describe, expect, it } from "vitest";
import { setPicturesAside } from "./proofread";

const logo = `data:image/png;base64,${"iVBORw0KGgo/+A".repeat(1000)}==`;
const body = `<div>Helo Ana</div><img src="${logo}" alt="Logo"><p style="background:url(data:image/gif;base64,R0lGOD==)">x</p>`;

describe("setPicturesAside", () => {
  it("keeps pictures out of the text and puts them back unchanged", () => {
    const { text, putBack } = setPicturesAside(body);
    expect(text).not.toContain("base64");
    expect(text.length).toBeLessThan(200);
    expect(putBack(text)).toBe(body);
    expect(putBack(text.replace("Helo", "Hello"))).toBe(body.replace("Helo", "Hello"));
  });

  it("notices a picture that went missing", () => {
    const { text, putBack } = setPicturesAside(body);
    expect(putBack(text.replace(/<img[^>]*>/, ""))).toBeNull();
  });

  it("leaves an email without pictures alone", () => {
    const { text, putBack } = setPicturesAside('<p>data: 5 items, <img src="https://a.test/b.png"></p>');
    expect(putBack(text)).toBe('<p>data: 5 items, <img src="https://a.test/b.png"></p>');
  });
});
