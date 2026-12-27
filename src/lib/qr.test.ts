import { describe, expect, it } from "vitest";
import { dataPlaces, encodeQr, gfMultiply, qrPath } from "./qr";

const size = (text: string) => encodeQr(text).length;

describe("encodeQr", () => {
  it("picks the smallest version that fits, by bytes and not characters", () => {
    expect(size("A")).toBe(21);
    expect(size("x".repeat(14))).toBe(21);
    expect(size("x".repeat(15))).toBe(25);
    expect(size("ư".repeat(8))).toBe(25);
    // Version 9 to 10 is where the length field grows to two bytes.
    expect(size("x".repeat(180))).toBe(53);
    expect(size("x".repeat(181))).toBe(57);
    expect(size("x".repeat(666))).toBe(97);
    expect(() => encodeQr("x".repeat(667))).toThrow();
  });

  it("draws the three finders and the fixed dark module", () => {
    const m = encodeQr("slimemail://pair");
    const row = (y: number, x: number) => m[y].slice(x, x + 7).map(Number).join("");
    for (const [x, y] of [[0, 0], [m.length - 7, 0], [0, m.length - 7]]) {
      expect(row(y, x)).toBe("1111111");
      expect(row(y + 1, x)).toBe("1000001");
      expect(row(y + 3, x)).toBe("1011101");
    }
    expect(m[m.length - 8][8]).toBe(true);
  });

  // The encoder's output for versions 1 to 20 was read back with a real
  // scanner when it was written; here the smallest one is decoded by hand.
  it("holds the text and a valid error correction block", () => {
    const m = encodeQr("Slim Email");
    const n = m.length;
    let format = 0;
    for (let i = 0; i < 8; i++) format |= Number(m[8][n - 1 - i]) << i;
    for (let i = 8; i < 15; i++) format |= Number(m[n - 15 + i][8]) << i;
    const mask = ((format ^ 0x5412) >>> 10) & 7;
    expect(((format ^ 0x5412) >>> 13)).toBe(0); // level M
    const rules: ((x: number, y: number) => number)[] = [
      (x, y) => (x + y) % 2, (_, y) => y % 2, (x) => x % 3, (x, y) => (x + y) % 3,
      (x, y) => (Math.floor(x / 3) + Math.floor(y / 2)) % 2, (x, y) => ((x * y) % 2) + ((x * y) % 3),
      (x, y) => (((x * y) % 2) + ((x * y) % 3)) % 2, (x, y) => (((x + y) % 2) + ((x * y) % 3)) % 2,
    ];
    const fixed = m.map((_, y) => m.map((__, x) =>
      x === 6 || y === 6 || (x < 9 && y < 9) || (x < 9 && y >= n - 8) || (x >= n - 8 && y < 9)));
    const bits = [...dataPlaces(n, fixed)].map(([x, y]) => Number(m[y][x] !== (rules[mask](x, y) === 0)));
    const bytes = Array.from({ length: 26 }, (_, i) => parseInt(bits.slice(i * 8, i * 8 + 8).join(""), 2));

    const text = bits.slice(12, 12 + 80);
    const chars = Array.from({ length: 10 }, (_, i) => parseInt(text.slice(i * 8, i * 8 + 8).join(""), 2));
    expect(String.fromCharCode(...chars)).toBe("Slim Email");
    // A valid codeword is a multiple of the generator: zero at each root.
    for (let i = 0, root = 1; i < 10; i++, root = gfMultiply(root, 2)) {
      expect(bytes.reduce((sum, b) => gfMultiply(sum, root) ^ b, 0)).toBe(0);
    }
  });

  it("turns rows into one path", () => {
    expect(qrPath([[true, true, false], [false, false, true]])).toBe("M0 0h2v1h-2zM2 1h1v1h-1z");
  });
});
