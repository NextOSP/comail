// Generated media for the browser mock: sender portraits, brand tiles and
// attachment artwork. Everything is inline SVG, so the mock stays offline and
// every image is distinct (a thumbnail strip of identical PNGs hides layout bugs).

const svgUri = (svg: string) => `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;

function hash(s: string): number {
  let h = 2166136261;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return h >>> 0;
}
const pick = <T,>(list: readonly T[], seed: number, salt = 0): T =>
  list[(seed >>> salt) % list.length] as T;

// ---------------------------------------------------------------------------
// Portraits
// ---------------------------------------------------------------------------

type Hair = "short" | "long" | "bun" | "curly" | "buzz" | "bald" | "bob";
interface Face {
  skin: string;
  hair: Hair;
  hairColor: string;
  shirt: string;
  bg: string;
  glasses?: boolean;
  beard?: boolean;
}

const SKINS = ["#f6d7c3", "#eac0a2", "#d9a27e", "#b97a56", "#8d5a3b", "#5f3b26"];
const HAIR_COLORS = ["#2a1f1a", "#4a3022", "#7a4a2a", "#b5824a", "#d9b26a", "#9a9a9a", "#a1442b"];
const SHIRTS = ["#3b5bdb", "#0f766e", "#b45309", "#7c3aed", "#be123c", "#334155", "#15803d", "#0369a1"];
const BACKDROPS = ["#dbe4ff", "#d3f9d8", "#fff3bf", "#ffe3e3", "#e5dbff", "#d0ebff", "#ffe8cc", "#e6fcf5"];
const HAIRS: Hair[] = ["short", "long", "bun", "curly", "buzz", "bob", "short", "long"];

/** Hand-picked looks for the recurring cast, so they stay recognisable. */
const CAST: Record<string, Face | null> = {
  "ana@northbeam.com": { skin: SKINS[0]!, hair: "long", hairColor: "#4a3022", shirt: "#0f766e", bg: "#d3f9d8" },
  "priya@northbeam.com": { skin: SKINS[3]!, hair: "long", hairColor: "#1c1512", shirt: "#b45309", bg: "#fff3bf" },
  "tom@northbeam.com": { skin: SKINS[5]!, hair: "buzz", hairColor: "#1c1512", shirt: "#334155", bg: "#d0ebff", beard: true },
  "mei@northbeam.com": { skin: SKINS[1]!, hair: "bun", hairColor: "#1c1512", shirt: "#7c3aed", bg: "#e5dbff", glasses: true },
  "jonas.wehrli@helvetic.io": { skin: SKINS[0]!, hair: "short", hairColor: "#d9b26a", shirt: "#3b5bdb", bg: "#dbe4ff", beard: true },
  "sofia@brightline.se": { skin: SKINS[0]!, hair: "long", hairColor: "#e3c27a", shirt: "#be123c", bg: "#ffe3e3" },
  "elena@quietloop.dev": { skin: SKINS[0]!, hair: "bob", hairColor: "#a1442b", shirt: "#15803d", bg: "#e6fcf5" },
  "r.chen1958@gmail.com": { skin: SKINS[2]!, hair: "bald", hairColor: "#b0b0b0", shirt: "#0369a1", bg: "#ffe8cc", glasses: true },
  "lea.fontaine@ensci.fr": { skin: SKINS[1]!, hair: "curly", hairColor: "#4a3022", shirt: "#b45309", bg: "#ffe8cc" },
  "kenji@studio-ma.jp": { skin: SKINS[1]!, hair: "short", hairColor: "#1c1512", shirt: "#334155", bg: "#e5dbff", glasses: true },
  "noor.haddad@northbeam.com": { skin: SKINS[3]!, hair: "curly", hairColor: "#1c1512", shirt: "#3b5bdb", bg: "#dbe4ff" },
  "bd@northbeam.com": { skin: SKINS[1]!, hair: "short", hairColor: "#2a1f1a", shirt: "#7c3aed", bg: "#e5dbff" },
  "bd.chen.dev@gmail.com": { skin: SKINS[1]!, hair: "short", hairColor: "#2a1f1a", shirt: "#7c3aed", bg: "#e5dbff" },
  // No photo on file: these stay initials, so both looks show up in lists.
  "marcus.bell@atlaslegal.com": null,
  "dmitri@ferrous.systems": null,
};

function faceFor(email: string): Face {
  const h = hash(email);
  return {
    skin: pick(SKINS, h),
    hair: pick(HAIRS, h, 3),
    hairColor: pick(HAIR_COLORS, h, 6),
    shirt: pick(SHIRTS, h, 9),
    bg: pick(BACKDROPS, h, 12),
    glasses: (h >>> 15) % 4 === 0,
    beard: (h >>> 17) % 5 === 0,
  };
}

function portrait(f: Face): string {
  const hairBack =
    f.hair === "long"
      ? `<path d="M19 29c0-11 6-17 13-17s13 6 13 17v17H19z" fill="${f.hairColor}"/>`
      : f.hair === "bob"
        ? `<path d="M19.5 29c0-11 5.5-16.5 12.5-16.5S44.5 18 44.5 29v9h-25z" fill="${f.hairColor}"/>`
        : "";
  const hairFront: Record<Hair, string> = {
    short: `<path d="M21 28c0-9.5 5-15 11-15s11 5.5 11 15c-1.6-5.4-5.6-8-11-8s-9.4 2.6-11 8z" fill="${f.hairColor}"/>`,
    long: `<path d="M21 27c1-8.5 5.2-13 11-13s10 4.5 11 13c-4-3.5-7-6.5-11-6.5S25 23.5 21 27z" fill="${f.hairColor}"/>`,
    bob: `<path d="M21 27c1-8.5 5.2-13 11-13s10 4.5 11 13c-3.5-2-7.5-4-11-4s-7.5 2-11 4z" fill="${f.hairColor}"/>`,
    bun: `<circle cx="32" cy="11.5" r="5.5" fill="${f.hairColor}"/><path d="M21 27c0-8.5 5-13.5 11-13.5S43 18.5 43 27c-2.5-4.5-6-6.5-11-6.5S23.5 22.5 21 27z" fill="${f.hairColor}"/>`,
    curly: [
      [22, 23, 5],
      [25, 17, 5.5],
      [32, 14.5, 6],
      [39, 17, 5.5],
      [42, 23, 5],
    ]
      .map(([x, y, r]) => `<circle cx="${x}" cy="${y}" r="${r}" fill="${f.hairColor}"/>`)
      .join(""),
    buzz: `<path d="M21.3 25.5c.8-7 5-11.5 10.7-11.5s9.9 4.5 10.7 11.5c-3-2.2-6.4-3.2-10.7-3.2s-7.7 1-10.7 3.2z" fill="${f.hairColor}"/>`,
    bald: `<path d="M21 30c-1.2-1.5-1.2-5 0-6M43 30c1.2-1.5 1.2-5 0-6" stroke="${f.hairColor}" stroke-width="2.4" stroke-linecap="round" fill="none"/>`,
  };
  const beard = f.beard
    ? `<path d="M21.2 30c0 9 5 13.2 10.8 13.2S42.8 39 42.8 30c-2 4.2-5.2 6.4-10.8 6.4S23.2 34.2 21.2 30z" fill="${f.hairColor}" opacity=".92"/>`
    : "";
  const glasses = f.glasses
    ? `<g fill="none" stroke="#1f2937" stroke-width="1.1"><circle cx="27.6" cy="29" r="3.4"/><circle cx="36.4" cy="29" r="3.4"/><path d="M31 29h2"/></g>`
    : "";
  return svgUri(
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="7 5 50 50"><rect x="7" y="5" width="50" height="50" fill="${f.bg}"/>${hairBack}` +
      `<path d="M11 64c0-11.5 9.4-18.5 21-18.5S53 52.5 53 64z" fill="${f.shirt}"/>` +
      `<rect x="27.5" y="37" width="9" height="10" rx="4" fill="${f.skin}" style="filter:brightness(.9)"/>` +
      `<ellipse cx="32" cy="29" rx="11" ry="13" fill="${f.skin}"/>${hairFront[f.hair]}${beard}` +
      `<circle cx="27.6" cy="29.4" r="1.25" fill="#2b2b2b"/><circle cx="36.4" cy="29.4" r="1.25" fill="#2b2b2b"/>` +
      `<path d="M29 35q3 2.2 6 0" stroke="#2b2b2b" stroke-width="1.2" fill="none" stroke-linecap="round"/>${glasses}</svg>`,
  );
}

// ---------------------------------------------------------------------------
// Brand tiles (generic marks in each service's colour, not their logos)
// ---------------------------------------------------------------------------

const tile = (bg: string, mark: string) =>
  svgUri(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64" fill="${bg}"/>${mark}</svg>`);
const letter = (ch: string, fill = "#fff") =>
  `<text x="32" y="42" text-anchor="middle" font-family="Inter,system-ui,sans-serif" font-size="28" font-weight="600" fill="${fill}">${ch}</text>`;

const BRANDS: Record<string, string> = {
  "github.com": tile("#24292f", `<circle cx="32" cy="32" r="14" fill="none" stroke="#fff" stroke-width="4"/><circle cx="32" cy="32" r="4" fill="#fff"/>`),
  "linear.app": tile("#5e6ad2", `<path d="M18 34l12 12M18 27l19 19M20 21l23 23M25 18l21 21" stroke="#fff" stroke-width="3.2" stroke-linecap="round"/>`),
  "stripe.com": tile("#635bff", letter("S")),
  "vercel.com": tile("#000", `<path d="M32 18l15 26H17z" fill="#fff"/>`),
  "figma.com": tile("#1e1e1e", `<circle cx="27" cy="22" r="5" fill="#f24e1e"/><circle cx="37" cy="22" r="5" fill="#ff7262"/><circle cx="27" cy="32" r="5" fill="#a259ff"/><circle cx="37" cy="32" r="5" fill="#1abcfe"/><circle cx="27" cy="42" r="5" fill="#0acf83"/>`),
  "spotify.com": tile("#1db954", `<path d="M20 27c8-3 17-2 24 2M22 33c6-2 13-1 19 2M24 39c5-1.5 10-1 14 1.5" stroke="#000" stroke-width="3" fill="none" stroke-linecap="round"/>`),
  "duolingo.com": tile("#58cc02", `<circle cx="26" cy="30" r="5" fill="#fff"/><circle cx="38" cy="30" r="5" fill="#fff"/><circle cx="26" cy="31" r="2.2" fill="#1f1f1f"/><circle cx="38" cy="31" r="2.2" fill="#1f1f1f"/><path d="M29 40l3 3 3-3z" fill="#ffc800"/>`),
  "amazon.com": tile("#232f3e", `<path d="M19 38c8 5 18 5 26 0" stroke="#ff9900" stroke-width="3.2" fill="none" stroke-linecap="round"/><path d="M41 35l4 3-4.5 2" stroke="#ff9900" stroke-width="2.6" fill="none" stroke-linecap="round"/>`),
  "notion.site": tile("#fff", `<rect x="18" y="16" width="28" height="32" rx="3" fill="none" stroke="#111" stroke-width="3"/>${letter("N", "#111").replace('font-size="28"', 'font-size="20"').replace('y="42"', 'y="39"')}`),
  "cloudflare.com": tile("#f38020", `<path d="M17 40h31c0-5-3.5-8-8-8-1-5-5-8-10-8-5.5 0-9.5 4-10 9-2 .5-3 3-3 7z" fill="#fff"/>`),
  "digitalocean.com": tile("#0080ff", `<path d="M32 46V38a6 6 0 1 0-6-6h-8a14 14 0 1 1 14 14z" fill="#fff"/><rect x="24" y="38" width="8" height="8" fill="#fff"/>`),
  "tailscale.com": tile("#242424", [20, 32, 44].flatMap((x) => [20, 32, 44].map((y) => `<circle cx="${x}" cy="${y}" r="4" fill="#fff" opacity="${y === 32 || x === 32 ? 1 : 0.35}"/>`)).join("")),
  "calendly.com": tile("#006bff", `<circle cx="32" cy="32" r="13" fill="none" stroke="#fff" stroke-width="4" stroke-dasharray="62 20" transform="rotate(30 32 32)"/>`),
  "substack.com": tile("#ff6719", `<path d="M20 20h24v4H20zM20 27h24v4H20zM20 34h24v12l-12-6-12 6z" fill="#fff"/>`),
  "pulsewatch.io": tile("#ff6a00", `<path d="M14 34h9l4-10 6 18 4-12 3 4h10" stroke="#fff" stroke-width="3.2" fill="none" stroke-linejoin="round" stroke-linecap="round"/>`),
  "linkedin.com": tile("#0a66c2", letter("in")),
  "skyway.air": tile("#0b3d91", `<path d="M14 36l36-10-6 6 4 8-6-2-10 6-2-6z" fill="#fff"/>`),
  "casadorio.pt": tile("#7c2d12", letter("R")),
  "fieldnotes.coffee": tile("#3f2a1d", `<path d="M22 26h18v10a9 9 0 0 1-18 0zM40 29h3a4 4 0 0 1 0 8h-3" stroke="#f5e6d3" stroke-width="3" fill="none"/>`),
  "acme.dev": tile("#111827", letter("A")),
  "margins.email": tile("#fef3c7", letter("M", "#92400e")),
  "northbeam.com": tile("#4c1d95", `<path d="M20 44V20l24 24V20" stroke="#fff" stroke-width="4" fill="none" stroke-linejoin="round"/>`),
};

/** Address the brand tile applies to: the org domain, minus mail subdomains. */
function brandFor(email: string): string | null {
  const domain = email.toLowerCase().split("@")[1] ?? "";
  for (const key of Object.keys(BRANDS)) {
    if (domain === key || domain.endsWith(`.${key}`)) return BRANDS[key]!;
  }
  return null;
}

const SERVICE_LOCALPART = /^(no-?reply|notifications?|news|updates?|billing|hello|info|team|alerts?|security|receipts?|bookings?|people|marketing|jobs)/i;

/** What `sender_avatar` answers for an address: a portrait for people, a brand
 *  tile for services, null (initials) for the rest. */
export function mockAvatar(email: string): string | null {
  const key = email.trim().toLowerCase();
  if (key in CAST) {
    const face = CAST[key];
    return face ? portrait(face) : null;
  }
  const [local = "", domain = ""] = key.split("@");
  const service = SERVICE_LOCALPART.test(local);
  // Colleagues share the company domain but are people, not the company.
  const brand = brandFor(key);
  if (brand && (service || domain !== "northbeam.com")) return brand;
  if (service) return null;
  // Strangers: most have a photo, about a third show initials.
  return hash(key) % 3 === 0 ? null : portrait(faceFor(key));
}

// ---------------------------------------------------------------------------
// Attachment artwork
// ---------------------------------------------------------------------------

const PALETTES = [
  { sky: ["#ffb88c", "#de6262"], hills: ["#7b3f61", "#4a2545", "#2b1630"], sun: "#ffe29a" }, // dusk
  { sky: ["#a1c4fd", "#c2e9fb"], hills: ["#6a9f7a", "#3f7357", "#24503a"], sun: "#fff6d5" }, // alpine morning
  { sky: ["#fbc2eb", "#a6c1ee"], hills: ["#8e7cc3", "#5e4b8b", "#3a2c5c"], sun: "#fff0f5" }, // pastel
  { sky: ["#f6d365", "#fda085"], hills: ["#c06c45", "#8a4a2f", "#55301f"], sun: "#fffbe6" }, // desert
];

function landscape(seed: number, w: number, h: number): string {
  const p = pick(PALETTES, seed);
  const ridge = (base: number, amp: number, salt: number) => {
    const pts: string[] = [`0,${h}`];
    for (let x = 0; x <= w; x += w / 8) {
      const y = base + Math.sin((x / w) * Math.PI * 2 + salt) * amp + (((seed >>> salt) % 17) - 8) * 2;
      pts.push(`${Math.round(x)},${Math.round(y)}`);
    }
    pts.push(`${w},${h}`);
    return pts.join(" ");
  };
  return (
    `<defs><linearGradient id="s" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="${p.sky[0]}"/><stop offset="1" stop-color="${p.sky[1]}"/></linearGradient></defs>` +
    `<rect width="${w}" height="${h}" fill="url(#s)"/><circle cx="${w * (0.25 + ((seed % 50) / 100))}" cy="${h * 0.36}" r="${h * 0.1}" fill="${p.sun}"/>` +
    `<polygon points="${ridge(h * 0.55, h * 0.08, 1)}" fill="${p.hills[0]}"/>` +
    `<polygon points="${ridge(h * 0.68, h * 0.06, 3)}" fill="${p.hills[1]}"/>` +
    `<polygon points="${ridge(h * 0.82, h * 0.04, 5)}" fill="${p.hills[2]}"/>`
  );
}

function interior(seed: number, w: number, h: number): string {
  const wall = pick(["#efe6da", "#e3ecef", "#f1e4e4", "#e9efe2"], seed);
  const wood = pick(["#a0724b", "#8a5a3b", "#b98b5e"], seed, 4);
  return (
    `<rect width="${w}" height="${h}" fill="${wall}"/><rect y="${h * 0.72}" width="${w}" height="${h * 0.28}" fill="${wood}"/>` +
    `<rect x="${w * 0.58}" y="${h * 0.12}" width="${w * 0.3}" height="${h * 0.42}" fill="#cfe8ff" stroke="#fff" stroke-width="8"/>` +
    `<path d="M${w * 0.73} ${h * 0.12}v${h * 0.42}M${w * 0.58} ${h * 0.33}h${w * 0.3}" stroke="#fff" stroke-width="5"/>` +
    // a stool / chair
    `<rect x="${w * 0.2}" y="${h * 0.5}" width="${w * 0.2}" height="${h * 0.05}" rx="4" fill="#6b4226"/>` +
    `<path d="M${w * 0.22} ${h * 0.55}l-${w * 0.02} ${h * 0.25}M${w * 0.38} ${h * 0.55}l${w * 0.02} ${h * 0.25}M${w * 0.22} ${h * 0.5}v-${h * 0.22}" stroke="#6b4226" stroke-width="7" stroke-linecap="round"/>` +
    // plant
    `<rect x="${w * 0.47}" y="${h * 0.6}" width="${w * 0.06}" height="${h * 0.12}" fill="#c2410c"/>` +
    `<ellipse cx="${w * 0.47}" cy="${h * 0.55}" rx="${w * 0.03}" ry="${h * 0.07}" fill="#2f855a" transform="rotate(-25 ${w * 0.47} ${h * 0.55})"/>` +
    `<ellipse cx="${w * 0.53}" cy="${h * 0.53}" rx="${w * 0.03}" ry="${h * 0.08}" fill="#38a169" transform="rotate(20 ${w * 0.53} ${h * 0.53})"/>`
  );
}

function screenshot(seed: number, w: number, h: number): string {
  const accent = pick(["#6e4fd6", "#2563eb", "#0f766e", "#db2777"], seed);
  const rows = Array.from({ length: 7 }, (_, i) => {
    const y = 78 + i * 40;
    const len = 160 + ((seed >>> i) % 140);
    return `<circle cx="${w * 0.27 + 14}" cy="${y + 10}" r="9" fill="${i === 1 ? accent : "#d4d4d8"}"/><rect x="${w * 0.27 + 32}" y="${y + 3}" width="${len}" height="7" rx="3.5" fill="#3f3f46" opacity=".75"/><rect x="${w * 0.27 + 32}" y="${y + 15}" width="${len + 80}" height="6" rx="3" fill="#a1a1aa" opacity=".6"/>`;
  }).join("");
  return (
    `<rect width="${w}" height="${h}" fill="#e4e4e7"/><rect x="16" y="16" width="${w - 32}" height="${h - 32}" rx="10" fill="#fff"/>` +
    `<circle cx="34" cy="34" r="5" fill="#ff5f57"/><circle cx="50" cy="34" r="5" fill="#febc2e"/><circle cx="66" cy="34" r="5" fill="#28c840"/>` +
    `<rect x="16" y="52" width="${w * 0.27 - 16}" height="${h - 68}" fill="#f4f4f5"/>` +
    [0, 1, 2, 3, 4].map((i) => `<rect x="30" y="${72 + i * 26}" width="${70 + ((seed >>> (i + 2)) % 40)}" height="8" rx="4" fill="${i === 0 ? accent : "#a1a1aa"}" opacity="${i === 0 ? 1 : 0.6}"/>`).join("") +
    rows +
    `<rect x="${w - 140}" y="${h - 70}" width="100" height="30" rx="8" fill="${accent}"/>`
  );
}

function chart(seed: number, w: number, h: number): string {
  const n = 10;
  const pts = Array.from({ length: n }, (_, i) => {
    const v = 0.35 + 0.45 * Math.abs(Math.sin(i * 0.8 + (seed % 7))) - i * 0.02;
    return [60 + (i * (w - 100)) / (n - 1), h - 50 - v * (h - 110)] as const;
  });
  const line = pts.map(([x, y], i) => `${i ? "L" : "M"}${x.toFixed(0)} ${y.toFixed(0)}`).join(" ");
  const area = `${line} L${pts[n - 1]![0].toFixed(0)} ${h - 50} L60 ${h - 50} Z`;
  return (
    `<rect width="${w}" height="${h}" fill="#fff"/>` +
    [0, 1, 2, 3].map((i) => `<path d="M60 ${50 + i * ((h - 100) / 3)}H${w - 40}" stroke="#e4e4e7"/>`).join("") +
    `<path d="${area}" fill="#6e4fd6" opacity=".12"/><path d="${line}" stroke="#6e4fd6" stroke-width="3" fill="none"/>` +
    pts.map(([x, y]) => `<circle cx="${x.toFixed(0)}" cy="${y.toFixed(0)}" r="3.5" fill="#6e4fd6"/>`).join("") +
    `<text x="60" y="34" font-family="Inter,system-ui,sans-serif" font-size="16" font-weight="600" fill="#18181b">p95 latency (ms)</text>`
  );
}

function mapArt(w: number, h: number): string {
  return (
    `<rect width="${w}" height="${h}" fill="#f2efe6"/><path d="M0 ${h * 0.7}C${w * 0.3} ${h * 0.55} ${w * 0.5} ${h * 0.9} ${w} ${h * 0.62}" stroke="#a5d8ff" stroke-width="26" fill="none"/>` +
    `<path d="M${w * 0.1} 0L${w * 0.35} ${h}M0 ${h * 0.3}H${w}M${w * 0.7} 0L${w * 0.55} ${h}" stroke="#fff" stroke-width="10"/>` +
    `<rect x="${w * 0.4}" y="${h * 0.08}" width="${w * 0.18}" height="${h * 0.16}" fill="#c3e6cb"/>` +
    `<path d="M${w * 0.62} ${h * 0.42}c0-14 22-14 22 0 0 12-11 24-11 24s-11-12-11-24z" fill="#e03131"/><circle cx="${w * 0.62 + 11}" cy="${h * 0.42}" r="4" fill="#fff"/>`
  );
}

function receiptArt(w: number, h: number): string {
  return (
    `<rect width="${w}" height="${h}" fill="#d6d3d1"/><path d="M${w * 0.3} 20h${w * 0.4}v${h - 50}l-12 10-12-10-12 10-12-10-12 10z" fill="#fff"/>` +
    Array.from({ length: 9 }, (_, i) => `<rect x="${w * 0.33}" y="${50 + i * 26}" width="${i % 3 === 2 ? w * 0.34 : w * 0.22}" height="7" rx="3" fill="#57534e" opacity=".55"/><rect x="${w * 0.6}" y="${50 + i * 26}" width="${w * 0.07}" height="7" rx="3" fill="#57534e" opacity=".7"/>`).join("")
  );
}

/** Artwork for an image attachment, chosen from what its name says it shows. */
export function mockImage(filename: string): string {
  const name = filename.toLowerCase();
  const seed = hash(name);
  const w = 640;
  const h = 420;
  const body = /screen|shot|mock|ui|onboarding|settings|figma/.test(name)
    ? screenshot(seed, w, h)
    : /chart|bench|latency|graph|metric/.test(name)
      ? chart(seed, w, h)
      : /map|route|direction/.test(name)
        ? mapArt(w, h)
        : /receipt|scan|invoice/.test(name)
          ? receiptArt(w, h)
          : /atelier|greenhouse|interior|room|venue|studio|kitchen/.test(name)
            ? interior(seed, w, h)
            : landscape(seed, w, h);
  return svgUri(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${w} ${h}" width="${w}" height="${h}">${body}</svg>`);
}

/** Small inline banner for HTML newsletters (data: images are allowed by the reader CSP). */
export function mockBanner(seed: string, label: string): string {
  const p = pick(PALETTES, hash(seed));
  return svgUri(
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 600 200" width="600" height="200"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="${p.sky[0]}"/><stop offset="1" stop-color="${p.sky[1]}"/></linearGradient></defs><rect width="600" height="200" fill="url(#g)"/><text x="40" y="118" font-family="Inter,system-ui,sans-serif" font-size="38" font-weight="600" fill="#fff">${label}</text></svg>`,
  );
}

// ---------------------------------------------------------------------------
// Document previews
// ---------------------------------------------------------------------------

const DOCS: Array<[RegExp, string]> = [
  [
    /postmortem/,
    `<h1>Postmortem: EU-West sync outage (SEV-2)</h1><p><strong>Date:</strong> 19 November 2026 · <strong>Duration:</strong> 2h 24m · <strong>Impact:</strong> ~38% of EU-West accounts could not sync</p>
<h2>Summary</h2><p>Accounts with very large Gmail "All Mail" folders held the per-account reconnect gate across a slow <code>SELECT</code>, starving every other folder on the account.</p>
<h2>Timeline (CET)</h2><table><tr><th>Time</th><th>Event</th></tr><tr><td>02:00</td><td>Connect success rate starts dropping</td></tr><tr><td>02:14</td><td>Alert fires, Tom paged</td></tr><tr><td>02:41</td><td>Root cause identified</td></tr><tr><td>03:20</td><td>Canary with narrower gate scope</td></tr><tr><td>04:24</td><td>Resolved</td></tr></table>
<h2>Action items</h2><table><tr><th>Item</th><th>Owner</th><th>Status</th></tr><tr><td>Bounded wait on the gate</td><td>Tom</td><td>Done (#644)</td></tr><tr><td>Lower alert threshold to 5 min</td><td>Mei</td><td>In review</td></tr><tr><td>Load test with 1M-message folders</td><td>B.D.</td><td>Open</td></tr></table>`,
  ],
  [
    /rfc-017|notify/,
    `<h1>RFC-017: NOTIFY-based multiplexer</h1><p>Status: <strong>Draft</strong> · Author: Fatima Zahra El Idrissi</p><h2>Motivation</h2><p>Each watched folder holds its own IMAP connection. At ~6 folders per account this multiplies connection count, backoff state and failure modes.</p><h2>Proposal</h2><ol><li>Probe for <code>NOTIFY</code> after login.</li><li>If present, subscribe to all watched folders on one connection.</li><li>Otherwise fall back to per-folder IDLE.</li></ol><h2>Compatibility</h2><table><tr><th>Server</th><th>NOTIFY</th></tr><tr><td>Dovecot 2.3+</td><td>Yes</td></tr><tr><td>Fastmail</td><td>Yes</td></tr><tr><td>Gmail</td><td>No</td></tr><tr><td>Exchange Online</td><td>No</td></tr></table>`,
  ],
  [
    /planning/,
    `<h1>2027 planning overview</h1><h2>Three bets</h2><ol><li><strong>Local-first sync everywhere</strong> - owner Priya</li><li><strong>On-device AI by default</strong> - owner B.D.</li><li><strong>Teams</strong> - owner Fatima</li></ol><h2>Quarterly check-ins</h2><p>Each bet reports one metric and one demo per quarter. Bets that miss two check-ins in a row get re-scoped, not extended.</p>`,
  ],
  [
    /offsite.*agenda/,
    `<h1>Eng offsite - Sintra, 9-11 December</h1><p><strong>Goal:</strong> agree the 2027 platform plan and ship one thing together.</p>
<h2>Day 1 - Context</h2><ul><li>09:30 Coffee and arrivals</li><li>10:00 Where we are: sync, search, AI (B.D.)</li><li>13:30 Customer panel: Meridian Health, Quietloop</li><li>16:00 Walk to the Quinta da Regaleira</li></ul>
<h2>Day 2 - Decide</h2><ul><li>09:30 Three bets for 2027 (Ana)</li><li>11:00 Hack block: offline outbox polish</li><li>19:30 Team dinner, Tascantiga</li></ul>
<h2>Day 3 - Commit</h2><ul><li>10:00 Owners and dates</li><li>12:00 Wrap, trains back to Lisbon</li></ul>
<table><tr><th>Item</th><th>Owner</th><th>Status</th></tr><tr><td>Venue contract</td><td>Priya</td><td>Signed</td></tr><tr><td>Flights</td><td>Mei</td><td>Booking</td></tr><tr><td>Dietary list</td><td>Tom</td><td>Open</td></tr></table>`,
  ],
  [
    /msa|redline|contract/,
    `<h1>Master Services Agreement - Quietloop / Northbeam</h1><p><em>Redline v3, counsel comments inline.</em></p>
<h2>7. Limitation of liability</h2><p>Except for breaches of Section 9, neither party's aggregate liability shall exceed <del>the fees paid in the six (6) months</del> <ins>the fees paid or payable in the twelve (12) months</ins> preceding the claim.</p>
<h2>9. Data protection</h2><p>Supplier shall notify Customer of a Personal Data Breach <del>without undue delay</del> <ins>within forty-eight (48) hours</ins> of becoming aware of it.</p>
<h2>12. Term</h2><p>This Agreement starts on the Effective Date and continues for <ins>an initial term of</ins> twenty-four (24) months.</p>`,
  ],
  [
    /resume|cv/,
    `<h1>Rina Sato</h1><p>Senior backend engineer · Osaka / remote</p><h2>Experience</h2><ul><li><strong>Mercari</strong> - Staff engineer, payments ledger (2021-2026)</li><li><strong>LINE</strong> - Backend engineer, messaging delivery (2017-2021)</li></ul><h2>Skills</h2><p>Rust, Go, PostgreSQL, Kafka, distributed tracing</p>`,
  ],
  [
    /readme|notes|\.md$/,
    `<h1>Design crit notes</h1><p>Focus layout, round 3.</p><ul><li>The reader should open in place, no page jump.</li><li>Command bar hints compete with the composer; hide them while typing.</li><li>Empty states: one sentence, one action.</li></ul><blockquote>Ship the calm version first, then add density as an option.</blockquote>`,
  ],
  [
    /payslip|payroll/,
    `<h1>Payslip - November 2026</h1><p>Northbeam GmbH · Employee 0142</p><table><tr><th>Item</th><th>Amount (EUR)</th></tr><tr><td>Base salary</td><td>8,750.00</td></tr><tr><td>Health insurance</td><td>-412.30</td></tr><tr><td>Pension</td><td>-813.75</td></tr><tr><td>Income tax</td><td>-2,104.18</td></tr><tr><th>Net pay</th><th>5,419.77</th></tr></table>`,
  ],
  [
    /lease/,
    `<h1>Lease renewal - 14 Rua das Flores, 2º Esq.</h1><p>Term: 1 January 2027 - 31 December 2027</p><p>Monthly rent: <strong>€1,480</strong> (was €1,420), due on the 8th.</p><p>Deposit carries over. Tenant may end the lease with 60 days' written notice.</p>`,
  ],
];

const GENERIC_DOC =
  "<h1>Document</h1><p>Rendered from a <em>sanitized</em> conversion.</p><table><tr><td>cell A</td><td>cell B</td></tr></table>";

export function mockDocHtml(filename: string): string {
  const name = filename.toLowerCase();
  return DOCS.find(([re]) => re.test(name))?.[1] ?? GENERIC_DOC;
}

/** Plain-text previews for small structured files, by name. */
export function mockText(filename: string): string | null {
  const name = filename.toLowerCase();
  if (name.endsWith(".ics")) {
    return [
      "BEGIN:VCALENDAR",
      "VERSION:2.0",
      "PRODID:-//comail mock//EN",
      "METHOD:REQUEST",
      "BEGIN:VEVENT",
      "UID:design-crit-3@studio-ma.jp",
      "DTSTART:20261203T140000Z",
      "DTEND:20261203T150000Z",
      "SUMMARY:Design crit - Focus layout, round 3",
      "LOCATION:https://meet.example.com/crit-3",
      "ORGANIZER;CN=Kenji Watanabe:mailto:kenji@studio-ma.jp",
      "ATTENDEE;CN=B.D. Chen;RSVP=TRUE:mailto:bd@northbeam.com",
      "END:VEVENT",
      "END:VCALENDAR",
    ].join("\n");
  }
  if (name.endsWith(".json")) {
    return JSON.stringify(
      {
        exportedAt: "2026-11-28T09:14:02Z",
        account: "bd@northbeam.com",
        counts: { threads: 16280, messages: 48211, attachments: 3904 },
        labels: ["Work", "Personal", "Follow up"],
        splits: [{ name: "GitHub", senders: ["@github.com", "@linear.app"] }],
      },
      null,
      2,
    );
  }
  if (name.endsWith(".eml")) {
    return [
      "From: Rui Costa <rui.costa@imobiliaria-baixa.pt>",
      "To: B.D. Chen <bd.chen.dev@gmail.com>",
      "Subject: Renovação do contrato - Rua das Flores 14",
      "Date: Mon, 16 Nov 2026 10:02:11 +0000",
      "",
      "Bom dia,",
      "",
      "Segue em anexo a proposta de renovação. A renda passa para 1.480 EUR.",
      "",
      "Cumprimentos,",
      "Rui",
    ].join("\n");
  }
  return null;
}

/** Spreadsheet previews by name; null falls back to the generic sheet. */
export function mockSheet(filename: string): { name: string; rows: string[][]; truncated: boolean }[] | null {
  const name = filename.toLowerCase();
  if (/timeline/.test(name)) {
    return [{ name: "Timeline", rows: [["time_cet", "event", "who"], ["02:00", "connect success rate drops below 95%", "monitor"], ["02:14", "alert fires, sync rotation paged", "Pager Bot"], ["02:21", "gate held across SELECT identified", "Tom"], ["03:20", "canary: narrower gate scope", "B.D."], ["03:42", "full rollout", "B.D."], ["04:24", "resolved", "Pager Bot"]], truncated: false }];
  }
  if (/metrics/.test(name)) {
    return [{ name: "Week 48", rows: [["day", "wau", "new", "paid", "crash_free"], ["Mon", "9,880", "212", "14", "99.74%"], ["Tue", "10,020", "240", "19", "99.70%"], ["Wed", "10,140", "198", "11", "99.69%"], ["Thu", "10,290", "251", "22", "99.73%"], ["Fri", "10,412", "230", "17", "99.71%"]], truncated: false }];
  }
  if (/transactions/.test(name)) {
    return [{ name: "Transactions", rows: [["date", "description", "amount_eur", "balance_eur"], ["2026-11-01", "Salary Northbeam GmbH", "5,419.77", "10,232.10"], ["2026-11-03", "Rent - Rua das Flores", "-1,420.00", "8,812.10"], ["2026-11-09", "Skyway Air", "-312.00", "8,500.10"], ["2026-11-12", "Pingo Doce", "-64.18", "8,435.92"], ["2026-11-28", "Fieldnotes Coffee", "-14.20", "5,204.90"]], truncated: true }];
  }
  if (/budget|offsite/.test(name)) {
    return [
      {
        name: "Budget",
        rows: [
          ["Line", "Per person", "People", "Total (EUR)", "Status"],
          ["Venue (3 days)", "", "", "6,900", "Signed"],
          ["Rooms (2 nights)", "190", "14", "5,320", "Held"],
          ["Flights", "240", "9", "2,160", "Booking"],
          ["Trains from Lisbon", "12", "14", "168", ""],
          ["Team dinner", "65", "14", "910", ""],
          ["Total", "", "", "15,458", ""],
        ],
        truncated: false,
      },
    ];
  }
  if (/expense/.test(name)) {
    return [
      {
        name: "November",
        rows: [
          ["Date", "Merchant", "Category", "Amount", "Receipt"],
          ["2026-11-03", "Fieldnotes Coffee", "Meals", "14.20", "yes"],
          ["2026-11-09", "Skyway Air", "Travel", "312.00", "yes"],
          ["2026-11-10", "Casa do Rio", "Lodging", "418.00", "yes"],
          ["2026-11-12", "Bolt", "Travel", "18.40", "no"],
        ],
        truncated: false,
      },
    ];
  }
  return null;
}
