// Budynek pierwszego spotkania (docs/HQ.md „Pierwsze spotkanie”, pakiet „budynek”, wczytuje go tylko 37-poznajmy.js):
// ciąg dalszy pikselowego budynku z jarvo.pl, już w środku. Cztery piętra jedno pod drugim: hol z drzwiami (ciemno, dopóki
// ktoś nie zapali światła; imię staje na szyldzie nad drzwiami), jasna pracownia (lampki zapalają się razem z opowieścią),
// cztery pokoje z pokazem pracy (37-budynek-pokaz.js) i ulica z wieżą zespołu (śpi, dopóki nie ma mózgu; po podłączeniu zapala się okno po oknie i wschodzi słońce).
// Jarvo stoi na windzie, a świat przesuwa się za nim, jak na stronie. Wszystko rysuje kod w buforze Uint32 (1 piksel
// rysunku = całkowita liczba pikseli ekranu), także Jarvo: głowa i tułów to mapy pikseli niżej, a ręce liczy budReka.
// Bez ruchu (prefers-reduced-motion) stoją gotowe kadry: rysujemy tylko po zmianie stanu.

const budKolor = (h) => (255 << 24 | parseInt(h.slice(4, 6), 16) << 16 | parseInt(h.slice(2, 4), 16) << 8 | parseInt(h.slice(0, 2), 16)) >>> 0;
const BUD_K = Object.fromEntries(Object.entries({ m0: "0A0D14", m1: "0E121A", m2: "171D29", m3: "232B3B", m4: "343D50", m5: "525C72", m6: "747D90",
  m7: "A7AEBE", w0: "FFFDF4", w1: "F2F1E8", w2: "DEDBCD", w3: "C2BDAC", w4: "9A9484", c0: "24090F", c1: "3D0D19", c2: "6A1024", c3: "98162C",
  c4: "D4213D", c5: "EE4457", c6: "FF7E6B", c7: "FFB58F", c8: "FFD9AE", l1: "5C8518", l2: "8FCB26", l3: "B8FF3D", l4: "E2FF9E" })
  .map(([k, v]) => [k, budKolor(v)]));
const budK = (c) => (typeof c === "number" ? c : BUD_K[c] || budKolor(c));
const BUD_BAYER = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5].map((v) => (v + 0.5) / 16);
// kurtki zespołu: odcienie agentów z panelu (--j-barwa-0…9)
const BUD_KURTKI = ["E8B56D", "7FCDC1", "A9CC8A", "BBA7E6", "8DBBE8", "E3A08F", "D8C79C", "D9A3BF", "AEB8C8", "9C9CA5"];

// ---------------------------------------------------------------- krój nagłówków marki: 9 rzędów, znaki diakrytyczne z NFD
const BUD_LITERY = {
  A: "..####../.######./###..###/###..###/########/########/###..###/###..###/###..###",
  B: "#######./########/###..###/#######./########/###..###/###..###/########/#######.",
  C: ".######./########/###..###/###...../###...../###...../###..###/########/.######.",
  D: "#######./########/###..###/###..###/###..###/###..###/###..###/########/#######.",
  E: "#######/#######/###..../######./######./###..../###..../#######/#######",
  F: "#######/#######/###..../######./######./###..../###..../###..../###....",
  G: ".######./########/###...../###...../###.####/###..###/###..###/########/.######.",
  H: "###..###/###..###/###..###/########/########/###..###/###..###/###..###/###..###",
  I: "###/###/###/###/###/###/###/###/###",
  J: "....###/....###/....###/....###/....###/###.###/###.###/#######/.#####.",
  K: "###..###/###.###./######../#####.../#####.../######../###.###./###..###/###..###",
  L: "###..../###..../###..../###..../###..../###..../###..../#######/#######",
  "Ł": ".###..../.###..../.###.##./.#####../.####.../#####.../####..../.#######/.#######",
  M: "###....###/####..####/##########/##########/###.##.###/###....###/###....###/###....###/###....###",
  N: "###..###/####.###/########/########/########/###.####/###..###/###..###/###..###",
  // O i Q mają ścięte rogi, bo z prostymi po lewej czytało się D („OLA” jak „DLA”)
  O: "..####../.######./###..###/###..###/###..###/###..###/###..###/.######./..####..",
  P: "#######./########/###..###/###..###/########/#######./###...../###...../###.....",
  Q: "..####../.######./###..###/###..###/###..###/###.#.##/###..###/.#######/..###.##",
  R: "#######./########/###..###/###..###/#######./########/###..###/###..###/###..###",
  S: ".#######/########/###...../#######./########/.#######/.....###/########/#######.",
  T: "#########/#########/...###.../...###.../...###.../...###.../...###.../...###.../...###...",
  U: "###..###/###..###/###..###/###..###/###..###/###..###/###..###/########/.######.",
  V: "###..###/###..###/###..###/###..###/###..###/###..###/.######./..####../...##...",
  W: "###...###/###...###/###.#.###/###.#.###/###.#.###/#########/#########/.###.###./.##...##.",
  X: "###..###/###..###/.######./..####../..####../..####../.######./###..###/###..###",
  Y: "###..###/###..###/###..###/.######./..####../..####../..####../..####../..####..",
  Z: "########/########/....####/...####./..####../.####.../####..../########/########",
  1: "..###/#####/#####/..###/..###/..###/..###/..###/..###",
  2: ".######./########/###..###/....####/..#####./.####.../####..../########/########",
  3: "#######./########/.....###/..#####./..######/.....###/.....###/########/#######.",
  4: "###..###/###..###/###..###/###..###/########/########/.....###/.....###/.....###",
  5: "########/########/###...../#######./########/.....###/###..###/########/.######.",
  6: ".######./########/###...../#######./########/###..###/###..###/########/.######.",
  7: "########/########/.....###/....####/...####./...###../..###.../..###.../..###...",
  8: ".######./########/###..###/.######./########/###..###/###..###/########/.######.",
  9: ".######./########/###..###/###..###/########/.#######/.....###/########/.######.",
  ".": ".../.../.../.../.../.../###/###/###", ",": ".../.../.../.../.../.../###/###/.##", "!": "###/###/###/###/###/.../###/###/###",
  "?": ".######./########/###..###/....####/..#####./..###.../......../..###.../..###...",
  "'": "###/###/.##/.../.../.../.../.../...", "-": "...../...../...../...../#####/#####/...../...../.....",
  "&": ".####.../######../###.##../.####.../######.#/###.####/###..##./########/.####.##",
};
BUD_LITERY[0] = BUD_LITERY.O;
const BUD_WYS_LITER = 14;          // 3 rzędy na znaki nad literą, 9 litery, 2 na ogonek

// napis → { w, rz: [[x, y, długość]] } w pikselach albo null, gdy krój nie ma któregoś znaku (cyrylica, emoji)
// wasko: pnie liter o piksel cieńsze (długie imię na szyldzie)
function budNapis(tekst, wasko = false) {
  const rz = [];
  let x = 0;
  const t = String(tekst).toUpperCase().replace(/[’‘`]/g, "'").replace(/Ø/g, "O").replace(/Đ/g, "D").replace(/Æ/g, "AE").normalize("NFD");
  let ost = null;                  // ostatnia litera: do niej idą znaki diakrytyczne
  for (const z of t) {
    if (/\s/.test(z)) { x += 5; ost = null; continue; }
    if (/[\u0300-\u036f]/.test(z)) {
      if (!ost) return null;
      const s = ost.x + (ost.w >> 1), m = { "\u0301": [[s, 0, 3], [s - 1, 1, 3]], "\u0300": [[s - 3, 0, 3], [s - 2, 1, 3]],
        "\u0307": [[s - 2, 0, 3], [s - 2, 1, 3]], "\u0308": [[ost.x, 0, 3], [ost.x, 1, 3], [ost.x + ost.w - 3, 0, 3], [ost.x + ost.w - 3, 1, 3]],
        "\u030c": [[s - 3, 0, 2], [s + 1, 0, 2], [s - 2, 1, 4]], "\u0328": [[ost.x + ost.w - 4, 12, 2], [ost.x + ost.w - 3, 13, 3]],
        "\u0327": [[s - 1, 12, 2], [s - 2, 13, 2]] }[z] || [[s - 2, 1, 4]];
      rz.push(...m);
      continue;
    }
    const g = BUD_LITERY[z];
    if (!g) return null;
    const rzedy = g.split("/").map((r) => (!wasko ? r : r.length > 6 ? r[0] + r.slice(2, -2) + r.slice(-1) : r[0] + r.slice(2)));
    rzedy.forEach((r, j) => { for (const m of r.matchAll(/#+/g)) rz.push([x + m.index, j + 3, m[0].length]); });
    ost = { x, w: rzedy[0].length };
    x += ost.w + 1;
  }
  return { w: Math.max(0, x - 1), rz };
}

// nagłówek z pikseli: słowa to osobne rysunki, więc łamią się jak tekst; „*słowo*” = kolor akcentu. Czytnik ekranu
// dostaje zwykłe zdanie, a tekst spoza kroju zostaje zwykłym nagłówkiem.
function Napis({ tekst, klasa, tag: Tag = "h1" }) {
  const czysty = tekst.replace(/\*/g, "");
  let akcent = false;
  const slowa = tekst.split(" ").map((s) => {
    if (s.startsWith("*")) akcent = true;
    const w = { a: akcent, n: budNapis(s.replace(/\*/g, "")) };
    if (s.endsWith("*")) akcent = false;
    return w;
  });
  if (slowa.some((s) => !s.n)) return html`<${Tag} class=${cx("j-napis is-tekst", klasa)}>${czysty}</${Tag}>`;
  return html`<${Tag} class=${cx("j-napis", klasa)} aria-label=${czysty}>${slowa.map((s, i) => html`<svg key=${i} class=${cx(s.a && "is-akcent")}
    viewBox=${`0 0 ${s.n.w} ${BUD_WYS_LITER}`} style=${{ "--w": s.n.w }} shape-rendering="crispEdges" aria-hidden="true" focusable="false">
    <path fill="currentColor" d=${s.n.rz.map(([x, y, d]) => `M${x} ${y}h${d}v1h-${d}z`).join("")}/></svg>`)}</${Tag}>`;
}

// mały rysunek z pikseli do przycisku: rzędy znaków, każdy znak to kolor z palety
const BUD_RYSUNKI = {
  sklep: ["..mmmmmmmmmmmmmmmmmmmm..", ".mrrrwwwrrrwwwrrrwwwrrrm", ".mrrrwwwrrrwwwrrrwwwrrrm", "mrrrrwwwrrrwwwrrrwwwrrrm", "mrrrrwwwrrrwwwrrrwwwrrrm", "mdddmsssmdddmsssmdddmssm", ".mmm.mmm.mmm.mmm.mmm.mm.", "..mggggggggmmggggggggm..",
    "..mglllllggmmgkkkkkkgm..", "..mgllllgggmmgkkkkkkgm..", "..mglllggglmmgkkkkkkgm..", "..mgllggglllmgkkkkkkgm..", "..mglggglllmmgkkkkylgm..", "..mgggglllgmmgkkkkkkgm..", "..mmmmmmmmmmmgkkkkkkgm..", "..msssssssssmgkkkkkkgm..", "mmmmmmmmmmmmmmmmmmmmmmmm"],
  biurko: ["....mmm.................", "...myyym................", "..myyyyym...............", ".myyyyyyym......mmmmmm..", ".mmmmmmmmm.....mwwwwwwm.", "...llmlll......mwkkkkwm.", "..lllmllll.....mwwwwwwm.", ".llllmlllll....mwkkkwwm.", ".....m.........mwwwwwwm.",
    ".....m....mmmm.mwkkkkwm.", ".....m...mrrrrmmwwwwwwm.", "...mmmmm.mrrrrm.mmmmmm..", "mmmmmmmmmmmmmmmmmmmmmmmm", "mbbbbbbbbbbbbbbbbbbbbbbm", "mmmmmmmmmmmmmmmmmmmmmmmm", ".mbm................mbm.", ".mbm................mbm."] };
const BUD_FARBY = { m: "#0E121A", r: "#D4213D", d: "#98162C", w: "#FFFDF4", s: "#C2BDAC", g: "#525C72", l: "#E2FF9E", k: "#98162C", y: "#B8FF3D", b: "#B98A5E" };
function Rysunek({ co }) {
  return html`<svg class="j-poz-rys" viewBox="0 0 24 17" shape-rendering="crispEdges" aria-hidden="true" focusable="false">${BUD_RYSUNKI[co].flatMap((r, y) =>
    [...r.matchAll(/([^.])\1*/g)].map((m) => html`<path key=${`${m.index}:${y}`} fill=${BUD_FARBY[m[1]]} d=${`M${m.index} ${y}h${m[0].length}v1h-${m[0].length}z`}/>`))}</svg>`;
}

// ---------------------------------------------------------------- plansza: bufor z prostym rysowaniem (jak site/tools)
function budPlansza(w, h, d) {
  const B = { w, h, d: d || new Uint32Array(w * h) };
  B.dot = (x, y, c) => { if (x >= 0 && y >= 0 && x < w && y < h) B.d[y * w + x] = budK(c); };
  B.rect = (x, y, ww, hh, c) => {
    const k = budK(c), x0 = Math.max(0, x), x1 = Math.min(w, x + ww);
    if (x1 <= x0) return;
    for (let j = Math.max(0, y), e = Math.min(h, y + hh); j < e; j++) B.d.fill(k, j * w + x0, j * w + x1);
  };
  B.box = (x, y, ww, hh, c, obrys, hi, lo) => {
    B.rect(x, y, ww, hh, obrys); B.rect(x + 1, y + 1, ww - 2, hh - 2, c);
    if (hi) { B.rect(x + 1, y + 1, ww - 2, 1, hi); B.rect(x + 1, y + 1, 1, hh - 2, hi); }
    if (lo) { B.rect(x + 1, y + hh - 2, ww - 2, 1, lo); B.rect(x + ww - 2, y + 1, 1, hh - 2, lo); }
  };
  // wzór Bayera o gęstości f(x, y) 0..1
  B.dith = (x, y, ww, hh, c, f) => {
    const k = budK(c);
    for (let j = Math.max(0, y); j < Math.min(h, y + hh); j++) for (let i = Math.max(0, x); i < Math.min(w, x + ww); i++)
      if ((typeof f === "function" ? f(i, j) : f) > BUD_BAYER[(j & 3) * 4 + (i & 3)]) B.d[j * w + i] = k;
  };
  B.vgrad = (y, hh, kol) => {
    const n = kol.length - 1, ks = kol.map(budK);
    for (let j = Math.max(0, y); j < Math.min(h, y + hh); j++) {
      const t = (j - y) / Math.max(1, hh - 1) * n, k = Math.min(n - 1, t | 0), f = t - k;
      for (let i = 0; i < w; i++) B.d[j * w + i] = f > BUD_BAYER[(j & 3) * 4 + (i & 3)] ? ks[k + 1] : ks[k];
    }
  };
  B.disc = (cx0, cy, r, c) => {
    for (let j = Math.floor(cy - r); j <= cy + r; j++) for (let i = Math.floor(cx0 - r); i <= cx0 + r; i++)
      if ((i - cx0) ** 2 + (j - cy) ** 2 <= r * r) B.dot(i, j, c);
  };
  B.line = (x0, y0, x1, y1, c, t = 1) => {
    const n = Math.max(Math.abs(x1 - x0), Math.abs(y1 - y0), 1);
    for (let k = 0; k <= n; k++) B.rect(Math.round(x0 + (x1 - x0) * k / n) - (t >> 1), Math.round(y0 + (y1 - y0) * k / n) - (t >> 1), t, t, c);
  };
  B.napis = (n, x, y, c, s = 1) => { for (const [a, b, d2] of n.rz) B.rect(x + a * s, y + b * s, d2 * s, s, c); };
  // światło z ditheringiem, bez rozmycia
  B.blask = (x, y, r, moc, c) => B.dith(x - r, y - r, 2 * r, 2 * r, c, (i, j) => { const q = 1 - Math.hypot(i - x, j - y) / r; return q > 0 ? q * q * moc : 0; });
  return B;
}
const budLos = (s) => () => { s = (s * 1103515245 + 12345) & 0x7fffffff; return s / 0x7fffffff; };

// ---------------------------------------------------------------- piętra: tła rysowane raz na rozmiar ekranu
const BUD_PODLOGA = 16;            // strop z belką pod każdym piętrem

function budStrop(B, c, hi, lo) {
  const y = B.h - BUD_PODLOGA;
  B.rect(0, y, B.w, 16, c); B.rect(0, y, B.w, 2, hi); B.rect(0, y + 11, B.w, 5, lo); B.rect(0, y + 15, B.w, 1, "m0");
  for (let x = 6; x < B.w; x += 20) { B.rect(x, y + 5, 2, 2, hi); B.dot(x + 1, y + 6, lo); }
}

function budMiasto(B, base, od, kol, okna, gest, ziarno, [hMin, hMax], [wMin, wMax], os) {
  const q = budLos(ziarno);
  for (let x = od; x < B.w;) {
    const w = wMin + Math.floor(q() * (wMax - wMin)), k = q();
    let h = hMin + Math.floor(q() * (hMax - hMin));
    if (Math.abs(x + w / 2 - os) < 60) h = Math.round(h * 0.5);
    B.rect(x, base - h, w, h, kol);
    if (k < 0.25) B.rect(x + (w >> 1), base - h - 7, 1, 7, kol); else if (k < 0.45) B.rect(x + 3, base - h - 3, Math.max(2, w - 6), 3, kol);
    for (let y = base - h + 4; y < base - 2; y += 5) for (let i = x + 2; i < x + w - 2; i += 4) if (q() < gest) B.rect(i, y, 2, 2, okna[Math.floor(q() * okna.length)]);
    x += w;
  }
}

function budHol(W, H, cx0, szeroko) {
  const B = budPlansza(W, H), f = H - BUD_PODLOGA;
  B.rect(0, 0, W, H, "m3");
  for (let x = cx0 % 40; x < W; x += 40) { B.rect(x, 0, 1, f, "m2"); B.rect(x + 1, 0, 1, f, "2A3346"); }
  for (const y of [f - 146, f - 226, f - 306]) { B.rect(0, y, W, 1, "m2"); B.rect(0, y + 1, W, 1, "2A3346"); }
  B.rect(0, f - 40, W, 40, "1C2331"); B.rect(0, f - 42, W, 2, "m5"); B.rect(0, f - 40, W, 1, "m1");      // boazeria
  for (let x = (cx0 + 20) % 40; x < W; x += 40) B.box(x - 17, f - 34, 34, 26, "1F2737", "m1", "m3");
  B.rect(0, f - 4, W, 4, "m1");
  // drzwi
  const dx = cx0 + 16, dg = f - 102;
  B.box(dx - 5, dg - 4, 70, 106, "m4", "m0", "m6", "m2");
  B.box(dx, dg + 1, 60, 101, "c3", "m0", "c5", "c2");
  for (const [y, h] of [[8, 38], [54, 38]]) for (const x of [7, 33]) { B.box(dx + x, dg + y, 20, h, "c2", "c1"); B.rect(dx + x + 1, dg + y + h - 2, 18, 1, "c4"); }
  B.box(dx + 50, dg + 48, 6, 10, "m6", "m0", "m7"); B.rect(dx + 51, dg + 51, 4, 2, "w1");
  B.rect(dx - 5, f - 2, 70, 2, "m6");
  // skrzynka z włącznikiem przy ręce Jarva
  B.box(cx0 - 8, f - 52, 10, 14, "m5", "m0", "m7", "m4"); B.rect(cx0 - 5, f - 48, 4, 6, "m1");
  if (szeroko) {
    // okno na miasto o zmierzchu i kartony po przeprowadzce
    const ox = cx0 + 94, oy = f - 146, ow = 48, oh = 78;
    const S = budPlansza(ow, oh);
    S.vgrad(0, oh, ["m1", "17111F", "c0", "c1", "c2", "c3", "c4", "c6"]);
    budMiasto(S, oh, -3, budKolor("19101C"), ["c6", "c8", "c3"], 0.3, 9, [10, 34], [8, 16], 999);
    B.rect(ox - 4, oy - 4, ow + 8, oh + 8, "m0"); B.rect(ox - 3, oy - 3, ow + 6, oh + 6, "m5"); B.rect(ox - 3, oy - 3, ow + 6, 1, "m7");
    for (let j = 0; j < oh; j++) for (let i = 0; i < ow; i++) B.dot(ox + i, oy + j, S.d[j * ow + i]);
    B.rect(ox + 23, oy, 2, oh, "m5"); B.rect(ox, oy + 30, ow, 2, "m5"); B.rect(ox - 6, oy + oh + 3, ow + 12, 3, "m6"); B.rect(ox - 6, oy + oh + 6, ow + 12, 1, "m0");
  }
  const kart = (x, w, h, y = 0) => {
    B.box(x, f - h - y, w, h, "B98A5E", "m0", "D9AE7E", "8A6240"); B.rect(x + (w >> 1) - 2, f - h - y + 1, 5, h - 2, "D9AE7E");
    B.rect(x + 4, f - y - 8, 6, 1, "5E4028"); B.rect(x + 4, f - y - 6, 4, 1, "5E4028");
  };
  if (szeroko) { kart(cx0 + 92, 34, 24); kart(cx0 + 98, 24, 17, 24); kart(cx0 + 128, 20, 15); }
  // lampy pod sufitem
  for (const x of [cx0 - 44, cx0 + 46]) {
    B.rect(x, 0, 1, f - 166, "m0");
    for (let j = 0; j < 8; j++) B.rect(x - 4 - j, f - 168 + j, 9 + j * 2, 1, j ? "c4" : "c6");
    B.rect(x - 12, f - 160, 25, 1, "c2"); B.rect(x - 4, f - 159, 9, 2, "w0");
  }
  budStrop(B, "m4", "m6", "m2");
  return B;
}

function budPracownia(W, H, cx0, szeroko) {
  const B = budPlansza(W, H), f = H - BUD_PODLOGA;
  B.rect(0, 0, W, H, "w1");
  for (let x = cx0 % 8; x < W; x += 8) B.rect(x, 0, 1, f, (x - cx0) % 40 ? "E9E7DC" : "DAD7CA");
  for (let y = f % 8; y < f; y += 8) B.rect(0, y, W, 1, (f - y) % 40 ? "E9E7DC" : "DAD7CA");
  B.rect(0, f - 3, W, 3, "w3");
  if (szeroko) {
    // szafka na rysunki, globus i kosz z rulonami
    const x = cx0 + 44;
    B.box(x, f - 46, 92, 46, "w3", "m3", "w0", "w4");
    for (let j = 0; j < 3; j++) { B.box(x + 4, f - 42 + j * 14, 84, 13, "w2", "w4", "w0"); B.rect(x + 38, f - 37 + j * 14, 14, 2, "m4"); }
    B.disc(x + 72, f - 64, 13, "m3"); B.disc(x + 72, f - 64, 11.6, "m6");
    for (const [a, b, c, d] of [[64, 72, 7, 4], [67, 68, 6, 5], [74, 64, 7, 6], [71, 58, 5, 4]]) B.rect(x + a, f - b, c, d, "l2");
    B.rect(x + 71, f - 51, 3, 3, "m3"); B.rect(x + 65, f - 49, 15, 3, "m3");
    [["c4", 30], ["m5", 26], ["c3", 32]].forEach(([c, w], j) => { B.box(x + 8 + (j % 2) * 2, f - 73 + j * 9, w + 8, 9, "m2", "m0", "m4"); B.rect(x + w + 8, f - 71 + j * 9, 6, 5, c); B.rect(x + 13, f - 69 + j * 9, 14, 2, "w1"); });
  }
  if (szeroko) {                               // na telefonie całą ścianę biorą kartki
    [[0, 40, "w0"], [8, 50, "w2"], [16, 36, "w0"], [23, 45, "c4"]].forEach(([a, h, c]) => { B.box(cx0 + 8 + a, f - h, 9, h, c, "m3"); B.rect(cx0 + 11 + a, f - h + 2, 3, 2, "m3"); });
    B.box(cx0 + 5, f - 25, 38, 25, "m4", "m1", "m6", "m2");
    for (let q = cx0 + 9; q < cx0 + 41; q += 6) B.rect(q, f - 21, 2, 17, "m3");
  }
  budStrop(B, "w3", "w0", "w4");
  return B;
}

function budUlica(W, H, cx0, szeroko, swit) {
  const B = budPlansza(W, H), f = H - BUD_PODLOGA, hz = Math.min(f, 230);
  B.rect(0, 0, W, H, "m0");
  B.vgrad(f - hz, hz, swit ? ["m1", "17111F", "c0", "c1", "c2", "c3", "c4", "c6"] : ["m0", "m0", "m1", "m1", "121A30", "16203E", "1E2750"]);
  if (swit) B.rect(0, 0, W, Math.max(0, f - hz), "m1");
  const q = budLos(41);
  for (let i = 0; i < W * H / 900; i++) {
    const x = Math.floor(q() * W), y = Math.floor(q() * (f - 70)), duza = i % 17 === 0;
    if (swit && y > f - 200) continue;
    if (szeroko && x < W * 0.48) { if (i % 3 === 0) B.dot(x, y, "m4"); continue; }      // pod napisami prawie bez gwiazd
    if (duza) { B.rect(x - 1, y, 3, 1, "m6"); B.rect(x, y - 1, 1, 3, "m6"); }
    B.dot(x, y, duza ? "w0" : ["m5", "m6", "m7", "m5"][i % 4]);
  }
  if (swit) { B.slonce = (S, y) => {
    const r = 80, x0 = cx0 - (szeroko ? 52 : 40);
    for (let j = Math.max(0, y - r); j < Math.min(f, y + r); j++) for (let i = Math.max(0, x0 - r); i < Math.min(W, x0 + r + 1); i++) {
      const d = Math.hypot(i - x0, j - y);
      if (d > r) continue;
      const t = (j - y + r) / (2 * r) * 3.4, k = t | 0;
      S.d[j * W + i] = [BUD_K.c5, BUD_K.c6, BUD_K.c7, BUD_K.c8, BUD_K.c8][Math.min(4, k + (t - k > BUD_BAYER[(j & 3) * 4 + (i & 3)] ? 1 : 0))];
    }
  }; }
  // miasto osobno: słońce wschodzi za nim
  const M = budPlansza(W, H);
  budMiasto(M, f, -6, budKolor(swit ? "6A1024" : "131A2C"), swit ? ["c4", "c3"] : ["m4", "1E2750"], 0.16, 3, [28, 62], [10, 26], cx0 - 20);
  budMiasto(M, f, -4, budKolor(swit ? "19101C" : "0C101A"), swit ? ["c6", "c8", "c3"] : ["m3", "m4", "4A3A2C"], 0.2, 11, [12, 40], [14, 30], cx0 - 20);
  M.rect(0, f, W, 16, "m4"); M.rect(0, f, W, 1, swit ? "c6" : "m6"); M.rect(0, f + 1, W, 1, "m5"); M.rect(0, f + 7, W, 9, "m2"); M.rect(0, f + 6, W, 1, "m1");
  for (let x = cx0 % 26; x < W; x += 26) M.rect(x, f + 2, 1, 4, "m2");
  B.miasto = M;
  return B;
}

// ---------------------------------------------------------------- wieża zespołu: pokoje 32 × 26, w każdym agent przy biurku
const BUD_POKOJ = { w: 34, h: 28 };
const BUD_SCIANY = [["c2", "581020"], ["m4", "m3"], ["w2", "w3"], ["l1", "4A6C12"], ["3B4A78", "2F3C64"], ["c3", "c2"]];
const BUD_OBRAZKI = [                          // plakat na ścianie pokoju: czym się tu pracuje
  "...../..#../.###./#####/.....", "#..../##.../###../##.../#....", "####./#..#./####./#..../#....", ".###./#...#/#...#/.###./....#",
  "....#/..#.#/#.#.#/#.#.#/.....", ".#.#./#####/#####/.###./..#..", ".#.../#..../.#.#./....#/...#.", "#####/#.#.#/#####/#.#.#/#####"];

// głowa agenta 13 × 10 z anteną: ta sama w wieży i w pokojach pokazu; śpi albo mruga = kreska zamiast oczu
function budGlowaMala(B, gx, gy, kurtka, skor, patrzy, jasno = true) {
  B.rect(gx, gy + 1, 13, 8, "m0"); B.rect(gx + 1, gy, 11, 10, "m0"); B.rect(gx + 1, gy + 1, 11, 8, skor); B.rect(gx + 2, gy + 2, 9, 6, "m0");
  B.rect(gx - 1, gy + 3, 2, 4, jasno ? kurtka : "m4"); B.rect(gx + 12, gy + 3, 2, 4, jasno ? kurtka : "m4");
  B.rect(gx + 9, gy - 2, 1, 2, "m5"); B.rect(gx + 9, gy - 3, 2, 2, jasno ? "l3" : "m4");
  if (patrzy) { B.rect(gx + 4, gy + 3, 1, 3, "l3"); B.dot(gx + 7, gy + 3, "l3"); B.dot(gx + 8, gy + 4, "l3"); B.dot(gx + 7, gy + 5, "l3"); }
  else B.rect(gx + 4, gy + 5, 5, 1, jasno ? "l3" : "m4");
}

function budPokoj(B, x, y, nr, agent, jasno, t, ruch) {
  const [sc, sc2] = BUD_SCIANY[(nr * 7 + (nr * nr >> 2)) % BUD_SCIANY.length], w = 32, h = 26, zie = y + h;
  B.rect(x, y, w, h, jasno ? sc : "m1");
  if (jasno) for (let j = 5; j < h; j += 6) B.rect(x, y + j, w, 1, sc2); else B.rect(x, y, w, 1, "m0");
  if (jasno) B.dith(x + 6, y, 20, 8, "w0", (i, j) => 0.5 - (j - y) / 16 - Math.abs(i - x - 16) / 30);
  B.rect(x + 13, y, 6, 1, jasno ? "w0" : "m3");
  if (agent < 0) {                             // pokoje bez agenta: serwerownia, kuchnia, archiwum
    const typ = (nr * 7 + (nr >> 2) * 2) % 3;
    if (typ === 0) for (const q of [3, 13, 23]) { B.box(x + q, y + 5, 8, 21, jasno ? "m2" : "m0", "m0"); for (let j = 0; j < 6; j++) B.rect(x + q + 2, y + 7 + j * 3, 3, 1, jasno && (ruch ? (t / 200 + j * 3 + q) % 5 < 3.4 : 1) ? (j + q) % 4 ? "l3" : "c5" : "m3"); }
    else if (typ === 1) { B.rect(x + 3, zie - 9, 26, 9, jasno ? "w3" : "m2"); B.rect(x + 3, zie - 10, 26, 1, jasno ? "w0" : "m3"); B.box(x + 6, zie - 18, 8, 8, jasno ? "m5" : "m2", "m0"); B.rect(x + 8, zie - 13, 3, 3, jasno ? "c6" : "m1"); B.rect(x + 19, zie - 14, 5, 4, jasno ? "c4" : "m3"); if (jasno && ruch) B.rect(x + 20 + ((t / 400 | 0) % 2), zie - 17, 1, 2, "w1"); }
    else for (const j of [6, 13, 20]) { B.rect(x + 3, y + j + 5, 26, 1, jasno ? "w4" : "m2"); for (let q = 0; q < 8; q++) B.rect(x + 4 + q * 3, y + j + (q * 7 + j) % 3, 2, 5 - (q * 7 + j) % 3, jasno ? ["c4", "w1", "m5", "l2"][(q + j) % 4] : "m3"); }
    return;
  }
  const ob = BUD_OBRAZKI[agent % BUD_OBRAZKI.length].split("/");
  B.rect(x + 22, y + 3, 7, 7, jasno ? "m1" : "m2");
  if (jasno) ob.forEach((r, j) => [...r].forEach((c, i) => c === "#" && B.dot(x + 23 + i, y + 4 + j, "l3")));
  // agent: ta sama głowa co Jarvo, kurtka w swoim kolorze; bez prądu śpi z opuszczoną głową
  const kurtka = jasno ? budKolor(BUD_KURTKI[agent % BUD_KURTKI.length]) : BUD_K.m3, sk = ruch && jasno ? Math.sin(t / 260 + nr * 2) > 0.2 : false;
  const gx = x + 4, gy = zie - 21 + (jasno ? (sk ? 1 : 0) : 3), skor = jasno ? "w1" : "m5";
  B.rect(gx + 2, zie - 12, 9, 6, "m0"); B.rect(gx + 3, zie - 12, 7, 6, kurtka);
  budGlowaMala(B, gx, gy, kurtka, skor, jasno && !(ruch && (t / 130 + nr * 11 | 0) % 29 === 0), jasno);
  B.rect(x + 2, zie - 7, 28, 2, jasno ? "w4" : "m3"); B.rect(x + 2, zie - 7, 28, 1, jasno ? "w0" : "m4"); B.rect(x + 4, zie - 5, 2, 5, jasno ? "m5" : "m2"); B.rect(x + 26, zie - 5, 2, 5, jasno ? "m5" : "m2");
  B.box(x + 19, zie - 14, 9, 7, jasno ? "l4" : "m0", jasno ? "m1" : "m3");
  if (jasno) for (let j = 0; j < 3; j++) B.rect(x + 21, zie - 12 + j * 2, ruch ? 2 + ((t / 180 + j * 3 + nr) | 0) % 4 : 4, 1, "m2");
  if (jasno) { B.rect(gx + 10, zie - 9 + (sk ? 1 : 0), 3, 2, "w0"); B.rect(gx + 2, zie - 9 + (sk ? 0 : 1), 3, 2, "w0"); }
}

// ---------------------------------------------------------------- Jarvo: źródło postaci, z którego site/tools/robot.js robi też atlas strony
const BUD_PALETA = { "#": "m0", "@": "m1", "%": "m2", "&": "m3", "=": "m4", "-": "m5", "~": "m6", "^": "m7", W: "w0", w: "w1", v: "w2", u: "w3",
  1: "c1", 2: "c2", 3: "c3", 4: "c4", 5: "c5", L: "l3", l: "l2", M: "l4" };
// głowa 56 × 43 (antena osobno się kiwa) i tułów z nogami 56 × 48, bez rąk
const BUD_GLOWA = (""
  + "...........................................#######....../...........................................#MMMMM#....../"
  + "...........................................#LLLLL#....../...........................................#LLLLL#....../"
  + "...........................................#LLLLL#....../...........................................#LLLLL#....../"
  + "...........................................###l###....../.............................................#l#......../"
  + "..............#############################..#l#......../............##WWWWWWWWWWWWWWWWWWWWWWWWWWwvu##.........../"
  + "..........##WWWWWWWWWWWWWWWWWWWWWWWWWWWWWWwvu##........./.........#uWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWwvuu#......../"
  + ".........#WWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWwvu#......../........#WWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWwvu#......./"
  + "........#WWWWWWuuuuuuuuuuuuuuuuuuuuuuuuuWWWWWwvu#......./.......#WWWWWuu#########################uuWWWWwvu#....../"
  + ".......#WWWWw#############################wWWWwvu#....../....####WWWWw######@@#####################wWWWwvu###..../"
  + "..##443#WWWu######@@##@####################wWWwvu#44##../.#45553#WWWu#####@@##@#####################wWWwvu#4553#./"
  + ".#44443#WWWu####@@##@######################wWWwvu#4543#./#455443#WWWu####@##@#######################wWWwvu#45433#/"
  + "#455443#WWWu######@########################wWWwvu#45433#/#455443#WWWu#####@#########################wWWwvu#45413#/"
  + "#455443#WWWu###############################wWWwvu#44413#/#455443#WWWu###############################wWWwvu#44413#/"
  + "#444443#WWWu###############################wWWwvu#44413#/#444443#WWWu###############################wWWwvu#44413#/"
  + "#444443#WWWu###############################wWWwvu#44413#/#444443#WWWu###############################wWWwvu#44413#/"
  + "#444443#WWWu###############################wWWwvu#44433#/#444443#WWWu###############################wWWwvu#44433#/"
  + "#444443#WWWu###############################wWWwvu#44433#/.#33333#wWWu###############################wWwwvu#3333#./"
  + ".#33333#vWWWw#############################wWWwvvu#3333#./..##333#uwWWw#############################wWwwvuu#33##../"
  + "....###.#vwWWww#########################wwWwwvvu####..../........#uvwWWWwwwwwwwwwwwwwwwwwwwwwwwwwWWwwvvuu#......./"
  + ".........#uvwwWWWWWWWWWWWWWWWWWWWWWWWWWWwwwvvuu#......../.........#uuvvwwwwwwwwwwwwwwwwwwwwwwwwwwwvvvuuu#......../"
  + "..........##uuvvvvvvvvvvvvvvvvvvvvvvvvvvvvuuu##........./............##uuuuuuuuuuuuuuuuuuuuuuuuuuuuu##.........../"
  + "..............#############################............."
).split("/");
const BUD_TULOW = (""
  + "................#1444441@@@@@1444433331#................/...............#155444441@@@144444443331#.............../"
  + "...............#1554444431@@144444443331#.............../..............#144333444431%%1344433332221#............./"
  + "..............#443222344431@@1344332234443#............./..............#444443234431@@1344323344443#............./"
  + "..............#44444444431@@@1344444444443#............./..............#55444444431@@@1355444444443#............./"
  + "..............#54444444431@@@@135444444443#............./..............#44444444431@@@@13lLLLL44443#............./"
  + "..............#44444444431@@@@13lLLLL44443#............./..............#44444444431@@@@133333344443#............./"
  + "..............#44444444431@@@@134444444443#............./..............#44444444431@%@@134444444443#............./"
  + "..............#44444434431@%@@134434444443#............./..............#44444324431@@@@134423444443#............./"
  + "..............#44443244431@@@@134442344443#............./..............#44432444431@@@@134444234443#............./"
  + "..............#44444444431@@@@134444444443#............./..............#44444444331@@@@134444444433#............./"
  + "..............#33333333321@@@@123333333332#............./..............#42424242421@@@@124242424242#............./"
  + "..............#32323232321@@@@123232323232#............./..............#############################............./"
  + "...............#%%%%%%%%%%%%%%%%%%%%%%%%%#............../...............#=========&&&%==========&&#............../"
  + "...............#--%-=====&&&%-----====%&&#............../...............#-%--=====&&&%-----=====%&#............../"
  + "...............#%---=====&&&%-----=====&%#............../...............#----=====&&&%-----=====&&#............../"
  + "...............#----=====&&#.#----=====&&#............../...............#----=====&&#.#----=====&&#............../"
  + "...............#~~--==&&&&&#.#~~--==&&&&&#............../...............#~---&&&==&&#.#~---&&&==&&#............../"
  + "...............#----=====&#...#---=====&&#............../...............#----==&&&&#...#---==&&&&&#............../"
  + "...............#~-&&&&&==&#...~-&&&&&==&&#............../...............#&&&&&&&&&&#...#&&&&&&&&&&#............../"
  + "................#=&=&=&=&#.....#=&=&=&=&#.............../................#&%&%&%&%#.....#&%&%&%&%#.............../"
  + ".................##vWWWWu#.....#uWWWWv##................/................##W44WWWv#.....#vWWW44W##.............../"
  + "...............#W44WWWWWv3#...#3vWWWWW44W#............../..............#wWWWWWWW344#...#443WWWWWWWw#............./"
  + ".............#vwWWWWWw3444#...#4443wWWWWWwv#............/.............#uuuuuuuuuuuv#...#vuuuuuuuuuuu#............/"
  + ".............#wWWWWWWWWWWW#...#WWWWWWWWWWWw#............/..............############.....############............."
).split("/");
// dłonie kreskowane ręcznie: [rzędy, x i y nadgarstka]
const BUD_DLONIE = {
  biodro: [["..#####..", ".#vWWWu#.", "#uWWWWWu#", "#=wuwuwu#", "#=wuwuwu#", ".#vuvuv#.", "..#####.."], 6, 1],
  palec: [[".#####......", "#vWWWW#####.", "#wWWWWWWWWW#", "#wWWuuvvvvu#", "#vWWWWu####.", "#uwuuuu#....", ".#vWWv#.....", "..####......"], 0, 3],
  skos: [[".......##.", "......#WW#", ".....#WWv#", ".###.#Wwu#", "#wWW#WWv#.", "#WuWWWWu#.", "#WWuWWwu#.", "#vWWuWu#..", ".#uvvu#...", "..####...."], 2, 8],
  spod: [["..........##.", "##......##Wv#", "#Ww#..##WWwu#", "#WWW##WWWwu#.", "#vWWWWWWwu#..", ".#uWWWWwu#...", "..#uvvuu#....", "...#####....."], 3, 7],
  otwarta: [["..##.##.....", ".#Ww#Wv###..", ".#Ww#Wv#Wv#.", ".#Ww#Wv#Wv#.", ".#WwuWvuWv##", ".#WWWWWWWvW#", "#WWWWWWWWWw#", "#wWWWWWWWwu#", ".#vWWWWWwu#.", "..#uvvvuu#..", "...######..."], 5, 10],
  luzna: [["#######.", "#vWWWu#.", "#wWWWWu#", "#wWuWuu#", "#vWuWuv#", ".#uvuv#.", "..####.."], 3, 0],
  kieszen: [["1.", "#1", "##", "#1", "1."], 1, 1],
  piesc: [[".######..", "#vWWWWv#.", "#WWuWuWu#", "#WWuWuWu#", "#vWWWWwu#", ".#uvvuu#.", "..#####.."], 1, 4],
};
// pozy prawej ręki (na ekranie) w układzie tułowia: bark, łokieć, nadgarstek, dłoń; lewa to odbicie
const BUD_POZY = {
  luz: [[41, 7], [44, 14], [44, 20], "luzna"], kieszen: [[41, 7], [45, 14], [41, 18], "kieszen"], biodro: [[41, 7], [47, 14], [42, 19], "biodro"],
  siega: [[41, 7], [48, 13], [57, 6], "palec"], naciska: [[41, 7], [49, 12], [59, 6], "palec"], wskazuje: [[41, 7], [51, 8], [57, 0], "skos"],
  trzyma: [[41, 7], [47, 15], [56, 12], "spod"], unosi: [[41, 7], [51, 9], [57, 0], "spod"], macha: [[41, 7], [51, 10], [57, 2], "otwarta"], macha2: [[41, 7], [51, 10], [60, 4], "otwarta"],
  radosc: [[41, 6], [52, 5], [58, -4], "otwarta"], radosc2: [[41, 6], [52, 4], [59, -6], "otwarta"],
};
// jedna ręka: luźny rękaw kurtki równej szerokości od barku do ściągacza, fałdy przy łokciu, obrys i dłoń; światło
// zawsze z lewej z góry. Zwraca [x, y, znak palety] w układzie tułowia.
const BUD_REKAW = 3.7;
function budReka([S, E, H, dlon], lewa) {
  if (lewa) [S, E, H] = [S, E, H].map(([x, y]) => [55 - x, y]);
  const pola = new Map(), klucz = (x, y) => (x + 40) * 200 + y + 80, out = [];
  const L = [Math.hypot(E[0] - S[0], E[1] - S[1]) || 1, Math.hypot(H[0] - E[0], H[1] - E[1]) || 1];
  const zgiecie = Math.sign((E[0] - S[0]) * (H[1] - E[1]) - (E[1] - S[1]) * (H[0] - E[0]));
  const x0 = Math.floor(Math.min(S[0], E[0], H[0])) - 7, x1 = Math.ceil(Math.max(S[0], E[0], H[0])) + 7, y0 = Math.floor(Math.min(S[1], E[1], H[1])) - 7, y1 = Math.ceil(Math.max(S[1], E[1], H[1])) + 7;
  for (let y = y0; y <= y1; y++) for (let x = x0; x <= x1; x++) {
    let n = null;
    for (const [k, A, B] of [[0, S, E], [1, E, H]]) {
      const ux = (B[0] - A[0]) / L[k], uy = (B[1] - A[1]) / L[k], al = (x - A[0]) * ux + (y - A[1]) * uy;
      if (k && al > L[1]) continue;                                   // rękaw kończy się prosto, dalej jest dłoń
      const t = Math.max(0, Math.min(1, al / L[k])), r = BUD_REKAW, dx = x - A[0] - ux * t * L[k], dy = y - A[1] - uy * t * L[k], q = Math.hypot(dx, dy) - r;
      if (q < 0 && (!n || q < n.q)) n = { q, k, al, jasno: -(0.6 * dx + 0.8 * dy) / r, bok: (ux * dy - uy * dx) / r };
    }
    if (!n) continue;
    const { k, al, jasno, bok } = n, wew = Math.sign(bok) === zgiecie, s = Math.abs(bok);
    let c = jasno > 0.62 && (al + k * 3) % 5 < 2.6 ? "5" : jasno > -0.42 ? "4" : jasno > -0.8 ? "3" : "2";
    if (!k && !wew && Math.abs(al - L[0] * 0.52) < 0.55 && s > 0.1 && s < 0.85) c = "3";
    if (wew && s > 0.15 && (k ? al > 1.6 && al < 2.7 : al > L[0] - 1.6 && al < L[0] - 0.4)) c = s > 0.55 ? "2" : "3";
    if (k && al > L[1] - 2.2) c = al > L[1] - 1.1 ? "2" : jasno > 0 ? "4" : "3";
    pola.set(klucz(x, y), 1); out.push([x, y, c]);
  }
  const obrys = [];
  for (const [x, y] of out) for (const [i, j] of [[1, 0], [-1, 0], [0, 1], [0, -1]]) {
    if (pola.has(klucz(x + i, y + j))) continue;
    pola.set(klucz(x + i, y + j), 1);
    const t = (BUD_TULOW[y + j] || "")[x + i] || ".";
    obrys.push([x + i, y + j, t === "." || t === "#" ? "#" : "1"]);        // na kurtce szew, poza nią obrys
  }
  const [rz, ax, ay] = BUD_DLONIE[dlon], hx = Math.round(H[0]), hy = Math.round(H[1]), palce = [];
  rz.forEach((r, j) => [...r].forEach((c, i) => c !== "." && palce.push([hx + (lewa ? ax - i : i - ax), hy + j - ay, c])));
  return [...out, ...obrys, ...palce];
}

// ---------------------------------------------------------------- scena
const BUD_PIETRA = { witaj: 0, imie: 0, zajecie: 1, firma: 1, cel: 1, historia: 1, pokaz: 2, mozg: 3 };

function budScena(plotno, dom, naUklad) {
  const ctx = plotno.getContext("2d"), bezRuchu = window.matchMedia("(prefers-reduced-motion: reduce)");
  const S = { krok: "witaj", imie: "", lampki: 0, prad: 0, final: false, mowi: false, agenci: 9, patrz: null, pokaz: null, nazwa: "" };
  let P = 2, W = 0, H = 0, cx0 = 0, gy = 0, szeroko = false, buf = null, obraz = null, pietra = null, wieza = null, swiatlo = null;
  let poz = 0, z = 0, ku = 0, jazda = -1e9, finalOd = 0, lampaOd = -1e9, zyje = true, raf = 0, ostatni = 0, zajety = 0, mrugnij = 1500, hop = -1e9, macha = -1e9, przypina = -1e9;
  let okoX = 0, okoY = 0, jasnosc = 0, szyld = 0, lampkiTeraz = 0, pradTeraz = 0, klucz = "";
  let sale = null, plansze = [];                // pokoje pokazu: miejsce na ekranie i ostatnio narysowane plansze
  const rob = { x: 0, y: 0, ox: 0, oy: 0, dx: 0, dy: 0, od: -1e9, ms: 1 };      // Jarvo: gdzie stoi (y < 0 = na windzie przy górnych pokojach)
  const iskry = [];
  const ptr = { x: 0, y: 0, t: -1e9 };
  const ruch = () => !bezRuchu.matches;
  const gladko = (t) => (t < 0 ? 0 : t > 1 ? 1 : t * t * (3 - 2 * t));
  const iskra = (x, y, n, kol, moc = 60) => { if (ruch()) for (let i = 0; i < n && iskry.length < 260; i++) { const a = Math.random() * 6.283, v = 14 + Math.random() * moc; iskry.push({ x, y, vx: Math.cos(a) * v, vy: Math.sin(a) * v - 30, t: 0.5 + Math.random() * 0.8, c: budK(kol[i % kol.length]) }); } };

  function zmierz() {
    const r = dom.getBoundingClientRect(), dpr = window.devicePixelRatio || 1, vw = r.width, vh = r.height;
    if (vw < 2 || vh < 2) { W = 0; return; }
    const ekran = dom.closest(".j-poz-ekran"), cale = ekran ? ekran.clientHeight : vh;
    const jedenPokoj = vw < 560 && S.krok === "pokaz", k0 = [vw, vh, dpr, cale, jedenPokoj].join();
    if (k0 === klucz) return;
    klucz = k0;
    szeroko = vw >= 1024;
    // telefon w pokazie: Jarvo i jeden pokój na całą szerokość; reszta kroków ma stałą szerokość rysunku
    const k = jedenPokoj ? Math.max(1, Math.floor(Math.min(vw / 166, vh / 118) * dpr)) : Math.max(1, Math.min(Math.round((szeroko ? vw / 480 : vw < 560 ? vw / 195 : vw / 250) * dpr), Math.floor(vh / (szeroko ? 214 : 138) * dpr)));
    P = k / dpr;
    W = Math.ceil(vw / P); H = Math.ceil(vh / P); gy = H - BUD_PODLOGA;
    cx0 = Math.round(szeroko ? W * 0.7 : Math.min(W / 2, W / 2));
    plotno.width = W; plotno.height = H; plotno.style.width = `${W * P}px`; plotno.style.height = `${H * P}px`;
    obraz = ctx.createImageData(W, H);
    buf = budPlansza(W, H, new Uint32Array(obraz.data.buffer));
    sale = budSaleUklad(W, H, szeroko);
    plansze = [];
    pietra = [budHol(W, H, cx0, szeroko), budPracownia(W, H, cx0, szeroko), budPokazPietro(W, H, sale), budUlica(W, H, cx0, szeroko, false), budUlica(W, H, cx0, szeroko, true)];
    swiatlo = { moc: -1, d: new Uint32Array(W * H) };
    // wieża: tyle pięter, ile mieści cały ekran (na telefonie finał rośnie z paska na cały ekran)
    const pelna = Math.ceil((szeroko ? vh : Math.max(vh, cale - 270)) / P);
    const kol = szeroko ? 3 : 2, n = Math.max(3, Math.min(szeroko ? 7 : 8, Math.floor((pelna - BUD_PODLOGA - 78) / BUD_POKOJ.h)));
    const w = kol * BUD_POKOJ.w + 18, x = szeroko ? cx0 + 8 : Math.min(cx0 + 2, W - w - 4);
    const pokoje = [];
    for (let j = 0; j < n; j++) for (let i = 0; i < kol; i++) pokoje.push([x + 2 + i * BUD_POKOJ.w + (i >= kol - 1 ? 14 : 0), (j + 1) * BUD_POKOJ.h, pokoje.length]);
    // agenci od dołu, co któryś pokój wspólny
    const ile = Math.min(S.agenci, pokoje.length), wolne = pokoje.length - ile, co = wolne > 0 ? pokoje.length / wolne : Infinity;
    let a = 0, nast = co / 2;
    pokoje.forEach((p, i) => { if (i >= nast && pokoje.length - i > ile - a) { p.push(-1); nast += co; } else p.push(a < ile ? a++ : -1); });
    wieza = { x, w, n, szyb: x + 2 + (kol - 1) * BUD_POKOJ.w, h: n * BUD_POKOJ.h, pokoje };
    ustawRobota(-1e9);
    naUklad({ p: P, os: cx0 * P, grunt: vh - (gy * P), szeroko, sale: sale.x * P, tresc: szeroko ? (sale.robot - 7) * P - 20 : vw });
  }

  // miejsce Jarva: na środku sceny, a w pokazie przy pokoju, o którym mówi (górny rząd = winda na wysokości tego rzędu)
  function ustawRobota(t, ms = 460) {
    const wPokazie = S.krok === "pokaz", rzad = wPokazie && S.pokaz ? sale.miejsce(S.pokaz.nr)[1] : 0;
    const dx = wPokazie ? sale.robot : cx0 - 74, dy = wPokazie ? rzad - sale.dol : 0;
    if (dx === rob.dx && dy === rob.dy && t > 0) return;
    Object.assign(rob, { ox: rob.x, oy: rob.y, dx, dy, od: t, ms });
    if (t < 0 || !ruch()) { rob.x = rob.ox = dx; rob.y = rob.oy = dy; }
  }

  // światło na piętrze: ambient i stożki lamp, 5 poziomów z ditheringiem (kolor × mnożnik)
  const POZIOMY = [[30, 32, 50], [84, 88, 112], [150, 153, 172], [212, 212, 216], [256, 256, 256]];
  const przyciemnij = (c, p) => { const [r, g, b] = POZIOMY[p]; return (255 << 24 | ((c >> 16 & 255) * b >> 8) << 16 | ((c >> 8 & 255) * g >> 8) << 8 | ((c & 255) * r >> 8)) >>> 0; };
  function oswietl(moc) {
    const m = Math.round(moc * 24) / 24;
    if (swiatlo.moc === m) return;
    swiatlo.moc = m;
    const src = pietra[0].d, d = swiatlo.d, lampy = [[cx0 - 44, gy - 158], [cx0 + 46, gy - 158]];
    for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) {
      const i = y * W + x;
      let l = m * 0.25;
      if (m) for (const [lx, ly] of lampy) {
        const dy = y - ly;
        const pol = 18 + Math.max(0, dy) * 0.5, q = 1 - Math.abs(x - lx) / pol, r = 1 - Math.hypot(x - lx, (y - ly) * 1.2) / 210;
        if (q > 0 && dy > -4) l += m * Math.min(0.8, q * 1.6) * (1 - Math.max(0, dy) / 420);
        if (r > 0) l += m * r * 0.28;
      }
      const t = Math.min(3.999, l * 4), k = t | 0;
      d[i] = przyciemnij(src[i], t - k > BUD_BAYER[(y & 3) * 4 + (x & 3)] ? k + 1 : k);
    }
  }

  // Jarvo rusza się w 10 klatkach na sekundę: ręce przechodzą między pozami przez klatki pośrednie, klatka piersiowa
  // oddycha, antena kiwa się po ruchu. Oczy i antena świecą same, także w ciemnym holu.
  const dlon = [0, 0], RUCH = { r: null, l: null };
  let taktRobota = -1, taktUst = -1e9, rece = null, antena = 0, podskok = 0, ustaRys = [0, 0, 0, 0, 0], glosno = 0;
  function pozy(t) {
    const f = S.final ? t - finalOd : -1, kiw = ruch() && (t / 260 | 0) % 2;
    if (f >= 0) {
      if (f < 700) return ["unosi", "kieszen"];
      if (f > 2100 && (f < 5600 || !ruch())) return kiw ? ["radosc", "radosc2"] : ["radosc2", "radosc"];
      return f < 2100 ? ["luz", "kieszen"] : ["biodro", "biodro"];
    }
    if (S.krok === "witaj") return ["siega", "kieszen"];
    if (t - lampaOd < 320) return ["naciska", "kieszen"];
    if (t - przypina < 1100) return ["wskazuje", "kieszen"];
    if (t - macha < 1500) return [kiw ? "macha" : "macha2", "kieszen"];
    if (S.krok === "pokaz" && S.pokaz) { const q = postep(S.pokaz.nr, t); return q > 0.02 && q < 0.93 ? [(q * 5 | 0) % 2 ? "wskazuje" : "siega", "kieszen"] : ["luz", "kieszen"]; }
    if (S.krok === "mozg" && poz > 2.6) return ["trzyma", "kieszen"];
    return ["luz", "kieszen"];            // na luzie: jedna ręka swobodnie, druga w kieszeni
  }
  function reka(ktora, cel, t, oddech) {
    const m = RUCH[ktora], q = BUD_POZY[cel];
    if (!m || !ruch()) RUCH[ktora] = { cel, od: q, teraz: q, start: -1e9 };
    else if (m.cel !== cel) { m.od = m.teraz; m.cel = cel; m.start = t; }
    const n = RUCH[ktora], e = gladko((t - n.start) / 340);
    n.teraz = q.map((p, i) => (i === 3 ? (e > 0.45 ? p : n.od[3]) : p.map((v, j) => n.od[i][j] + (v - n.od[i][j]) * e)));
    // ręka idzie z oddechem, tylko dłoń oparta na biodrze albo w kieszeni stoi
    const oparta = cel === "biodro" || cel === "kieszen";
    return budReka(n.teraz.map((p, i) => (i === 3 ? p : [p[0], p[1] + (i === 2 && oparta ? 0 : oddech)])), ktora === "l");
  }
  const kropka = (x, y, c, poziom) => { if (x >= 0 && y >= 0 && x < W && y < H) buf.d[y * W + x] = poziom < 4 ? przyciemnij(BUD_K[BUD_PALETA[c]], poziom) : BUD_K[BUD_PALETA[c]]; };
  function robot(t0) {
    const t = ruch() ? Math.floor(t0 / 100) * 100 : t0, x = Math.round(rob.x), f = S.final ? t - finalOd : -1;
    const ciemno = poz < 0.5 ? jasnosc : 1, pm = ciemno > 0.7 ? 4 : ciemno > 0.35 ? 2 : 1;
    if (t !== taktRobota) {
      const przed = podskok, oddech = ruch() && Math.sin(t / 620) > 0.35 ? 1 : 0, [r, l] = pozy(t);
      taktRobota = t;
      podskok = t - hop < 460 ? Math.round(Math.sin((t - hop) / 460 * Math.PI) * 10) : 0;
      rece = [reka("l", l, t, oddech), reka("r", r, t, oddech), oddech];
      const [, , H0] = RUCH.r.teraz;
      dlon[0] = H0[0]; dlon[1] = H0[1];
      antena = !ruch() ? 0 : podskok !== przed ? Math.sign(przed - podskok) : (t / 100 | 0) % 37 < 2 ? 1 : (t / 100 | 0) % 37 < 4 ? -1 : 0;
    }
    // usta co 40 ms, żeby szły równo z dźwiękiem, a nie z klatką postaci
    if (t0 - taktUst >= 40) {
      taktUst = t0;
      if (S.mowi && S.widmo) { const w = S.widmo(3).map((v) => Math.max(1, Math.round(v * 7))); ustaRys = [w[2], w[1], w[0], w[1], w[2]]; glosno = Math.max(...ustaRys); } else glosno = 0;
    }
    const by = gy + Math.round(rob.y) - podskok - 48, [lewa, prawa, oddech] = rece, gx = x + Math.round(okoX / 3.4), gl = by - 43 + oddech;
    if (pm === 1) buf.blask(x + 28, gl + 26, 58, 0.42, "0F2410");
    BUD_TULOW.forEach((rz, j) => { const jj = j < 22 ? j + oddech : j; if (j === 22 && oddech) return; for (let i = 0; i < 56; i++) if (rz[i] !== ".") kropka(x + i, by + jj, rz[i], pm); });
    for (const [i, j, c] of lewa) kropka(x + i, by + j, c, pm);
    for (const [i, j, c] of prawa) kropka(x + i, by + j, c, pm);
    BUD_GLOWA.forEach((rz, j) => { for (let i = 0; i < 56; i++) if (rz[i] !== "." && !(j < 9 && i > 42 && i < 50)) kropka(gx + i, gl + j, rz[i], pm); });
    const puls = glosno > 3, ax = gx + antena;
    for (let j = 0; j < 9; j++) for (let i = 43; i < 50; i++) if (BUD_GLOWA[j][i] !== ".") kropka((j < 6 ? ax : gx) + i, gl + j, puls && BUD_GLOWA[j][i] === "L" ? "W" : BUD_GLOWA[j][i], 4);
    if (puls || pm < 4) buf.blask(ax + 46, gl + 3, pm < 4 ? 15 : 11, 0.5, "l2");
    // oczy: kierunek spojrzenia, mrugnięcie, radość; przy mówieniu rosną z głośnością, a pod nimi idzie fala dźwięku
    const ox = Math.round(okoX), g = glosno > 4 ? 1 : 0, oy = Math.round(okoY) - (glosno ? 3 : 0), L0 = gx + 17 + ox, R0 = gx + 29 + ox, T0 = gl + 20 + oy, c = BUD_K.l3;
    if (f > 700 || t - hop < 800 || t - przypina < 900 || (S.krok === "pokaz" && S.pokaz && ruch() && postep(S.pokaz.nr, t) > 0.93 && postep(S.pokaz.nr, t) < 1)) for (const X of [L0 - 1, R0]) for (let k = 0; k < 4; k++) { buf.rect(X + k, T0 + 6 - k, 2, 3, c); buf.rect(X + 7 - k, T0 + 6 - k, 2, 3, c); }
    else if (ruch() && t > mrugnij && t < mrugnij + 130) { buf.rect(L0, T0 + 5, 4, 2, c); buf.rect(R0, T0 + 5, 8, 2, c); }
    else { buf.rect(L0, T0 - g, 4, 12 + g, c); for (let k = 0; k < 6; k++) buf.rect(R0 + (k < 3 ? k * 2 : (5 - k) * 2), T0 + k * 2, 4 + g, 2, c); }
    if (glosno) ustaRys.forEach((h, i) => buf.rect(gx + 17 + i * 4 + ox, gl + 35 - (h >> 1), 3, h, c));
  }

  // szyld nad drzwiami: puste miejsce na imię, a po pierwszej literze zapala się lampka
  function rysujSzyld(oy) {
    const max = szeroko ? 132 : 2 * Math.min(W - cx0 - 46 - 3, 60), pierwsze = S.imie.split(/\s+/)[0];
    // całe imię; gdy się nie mieści, węższe litery, potem samo pierwsze słowo
    const proby = S.imie ? [budNapis(S.imie), budNapis(S.imie, true), budNapis(pierwsze), budNapis(pierwsze, true)] : [];
    const n = proby.find((p) => p && p.w <= max - 8) || proby[3], w = Math.max(64, n ? Math.min(max, n.w + 12) : 64), x = cx0 + 46 - (w >> 1), y = oy + gy - 125, on = szyld > 0.5, k = jasnosc > 0.5 ? 4 : 0;
    const q = (c) => (k === 4 ? budK(c) : przyciemnij(budK(c), 0));
    if (on && k) for (const lx of [x + 10, x + w - 13]) {          // dwie lampki nad szyldem
      buf.rect(lx, y - 7, 1, 7, "m0"); buf.rect(lx - 3, y - 9, 7, 3, "m0"); buf.rect(lx - 2, y - 8, 5, 1, "c5"); buf.rect(lx - 2, y - 6, 5, 1, "c8");
    }
    if (on && k) buf.dith(x - 9, y - 5, w + 18, 28, "c8", (i, j) => 0.34 - Math.max(0, x - i, i - x - w) / 26 - Math.max(0, y - j, j - y - 18) / 26);
    buf.box(x, y, w, 18, q(on ? "w0" : "m2"), q("m0"), q(on ? "w0" : "m4"), q(on ? "w3" : "m1"));
    buf.rect(x + 2, y + 2, 1, 1, q("m5")); buf.rect(x + w - 3, y + 2, 1, 1, q("m5"));
    if (n && on) {
      const s = budPlansza(Math.max(1, n.w), BUD_WYS_LITER);
      s.napis(n, 0, 0, "c3");
      const dl = Math.min(n.w, w - 8);
      for (let j = 0; j < BUD_WYS_LITER; j++) for (let i = 0; i < dl; i++) if (s.d[j * s.w + i]) buf.dot(x + ((w - dl) >> 1) + i, y + 2 + j, s.d[j * s.w + i]);
    } else for (let i = 0; i < 5; i++) buf.rect(x + (w >> 1) - 23 + i * 10, y + 12, 6, 2, q(ruch() && (ostatni / 500 | 0) % 2 && i === 0 && k === 4 ? "l3" : "m5"));
  }
  function rysujLampki(oy) {
    const x0 = szeroko ? cx0 - 104 : -8, x1 = W + 6, n = szeroko ? 14 : 12, zap = lampkiTeraz * n;
    let py = 0;
    for (let x = x0; x < x1; x++) {
      const t = ((x - x0) / (x1 - x0) * 2) % 1, y = oy + (szeroko ? 24 : 0) + Math.round(26 * t * (1 - t) * (szeroko ? 2 : 0.9));
      buf.rect(x, Math.min(y, py || y), 1, Math.max(1, Math.abs(y - (py || y))), "m3"); py = y;
      const i = (x - x0) * n / (x1 - x0), nr = i | 0;
      if (Math.abs(i - nr - 0.5) * (x1 - x0) / n < 0.5) {
        const on = nr < zap, c = ["c4", "l2", "c6"][nr % 3];
        buf.rect(x, y + 1, 1, 2, "m3"); buf.box(x - 2, y + 3, 5, 6, on ? c : "w2", "m3", on ? "w0" : "w1");
        if (on) buf.blask(x, y + 6, 9, 0.5, ["c7", "l3", "c8"][nr % 3]);
      }
    }
  }
  // kostka = mózg: pusta ramka na dłoni, napełnia się z pobieraniem modelu, po podłączeniu leci do wieży
  function rysujKostke(t, f) {
    if (S.krok !== "mozg" || poz < 2.6 || f > 1100) return;
    const s = 13, cel = [wieza.szyb + 7, gy - 20];
    let x = Math.round(rob.x) + dlon[0] + 4, y = gy - 48 - podskok + dlon[1] - 15 + (ruch() ? Math.round(Math.sin(t / 420) * 1.6) : 0);
    if (f > 450) { const e = gladko((f - 450) / 600); x += (cel[0] - x) * e; y += (cel[1] - y) * e - Math.sin(e * Math.PI) * 34; }
    x = Math.round(x) - 6; y = Math.round(y) - 6;
    const pelne = f >= 0 ? s : Math.round(s * pradTeraz);
    if (f >= 0) buf.blask(x + 6, y + 6, 34, 0.9, "l3");
    buf.rect(x - 1, y - 1, s + 2, s + 2, "m0");
    for (let i = 0; i < s; i++) if (f >= 0 || ((i + (ruch() ? t / 160 | 0 : 0)) % 4) < 2) { for (const [a, b] of [[i, 0], [s - 1 - i, s - 1], [0, s - 1 - i], [s - 1, i]]) buf.dot(x + a, y + b, "l3"); }
    if (pelne) { buf.rect(x + 1, y + s - pelne, s - 2, pelne - 1, "l3"); buf.rect(x + 1, y + s - pelne, s - 2, 1, "l4"); }
    if (f >= 0) { buf.rect(x + 1, y + 1, s - 2, s - 2, "l3"); buf.rect(x + 1, y + 1, s - 2, 3, "l4"); buf.rect(x + 1, y + 1, 3, s - 2, "l4"); }
  }
  // finał w czasie (ms od podłączenia): kostka wpada do wieży, okna zapalają się od dołu, potem szyld i trzy fajerwerki
  const START_OKIEN = 1050, NA_OKNO = 110;
  let wystrzelone = 0;
  function rysujFinal(t, f) {
    if (f < 0 || !ruch()) return;
    const okna = START_OKIEN + wieza.pokoje.length * NA_OKNO, wx = wieza.szyb + 7, zdarzenia = [[START_OKIEN, () => iskra(wx, gy - 20, 46, ["l3", "l4", "w0"], 110)],
      [okna + 40, () => { for (const q of [0.1, 0.4, 0.6, 0.9]) iskra(wieza.x + wieza.w * q, gy - wieza.h - 34, 12, ["l3", "c5", "w0", "c7"], 70); }],
      ...[[500, -0.3, 0.72, "l3"], [1150, 0.5, 0.86, "c7"], [1750, -0.62, 0.56, "c5"]].map(([o, x, y, c]) => [okna + o, () => { const px = cx0 + x * (szeroko ? 130 : 60) - 40, py = gy * (1 - y); iskra(px, py, 34, [c, "w0", c], 90); }])];
    while (wystrzelone < zdarzenia.length && f > zdarzenia[wystrzelone][0]) { if (f < zdarzenia[wystrzelone][0] + 300) zdarzenia[wystrzelone][1](); wystrzelone++; }
    // błysk i krótki wstrząs, gdy kostka trafia w bezpieczniki
    if (f > START_OKIEN && f < START_OKIEN + 340) buf.blask(wx, gy - 20, 70, 1.1 - (f - START_OKIEN) / 340, "l4");
  }
  function rysujWieze(oy, t, f) {
    const { x, w, n, h, szyb, pokoje } = wieza, dol = oy + gy, gora = dol - h, zap = f < 0 ? 0 : (f - START_OKIEN) / NA_OKNO, caly = zap >= pokoje.length;
    buf.rect(x - 2, gora - 4, w + 4, h + 4, "m0"); buf.rect(x - 1, gora - 3, w + 2, h + 3, "m5"); buf.rect(x - 1, gora - 3, 1, h + 3, "m7"); buf.rect(x + w, gora - 3, 1, h + 3, "m3");
    buf.rect(x, gora - 1, w, h + 1, "m4");
    pokoje.forEach(([px, py, nr, agent]) => budPokoj(buf, px, dol - py + 1, nr, agent, nr < zap && !(ruch() && zap - nr < 1.6 && (t / 45 | 0) % 2), t, ruch()));
    // szyb windy z kabiną
    buf.rect(szyb, gora, 12, h, "m1"); buf.rect(szyb + 5, gora, 1, h, "m3"); buf.rect(szyb + 7, gora, 1, h, "m3");
    if (zap > 0) for (let j = 0; j < Math.min(h, zap / pokoje.length * h); j += 4) buf.rect(szyb + 1, dol - 3 - j, 1, 2, "l2");
    const kab = caly && ruch() ? Math.round((0.5 - 0.5 * Math.cos((t - finalOd) / 1900)) * (h - 26)) : 0;
    buf.box(szyb + 1, dol - 23 - kab, 11, 21, caly ? "c8" : "m2", "m0", caly ? "w0" : "m4");
    if (caly) { buf.rect(szyb + 4, dol - 11 - kab, 5, 9, "c4"); buf.rect(szyb + 3, dol - 18 - kab, 7, 6, "w1"); buf.rect(szyb + 4, dol - 17 - kab, 5, 4, "m0"); buf.dot(szyb + 5, dol - 16 - kab, "l3"); buf.dot(szyb + 7, dol - 16 - kab, "l3"); }
    // dach i szyld: imię właściciela, pod nim Jarvo
    buf.rect(x - 4, gora - 7, w + 8, 4, "m0"); buf.rect(x - 3, gora - 6, w + 6, 2, "m5"); buf.rect(x - 3, gora - 6, w + 6, 1, "m7");
    const imie = (S.imie || "JARVO").split(/\s+/)[0], nap = budNapis(imie) || budNapis("JARVO"), s = nap.w * 2 + 12 <= w + 8 ? 2 : 1, sw = Math.min(nap.w * s, W - 8), sx = Math.max(3, Math.min(W - 3 - sw, x + (w >> 1) - (sw >> 1))), sh = 14 * s;
    const od = START_OKIEN + pokoje.length * NA_OKNO, on = f > od, blysk = on && ruch() && f - od < 700 && (t / 60 | 0) % 3 === 0, y = gora - 15 - sh;
    for (const q of [0.15, 0.5, 0.85]) buf.rect(Math.round(sx + sw * q), y + sh - 2, 2, gora - 7 - y - sh + 2, "m0");
    buf.rect(sx - 5, gora - 11, sw + 10, 2, "m0"); buf.rect(sx - 5, gora - 11, sw + 10, 1, "m5");
    if (on && !blysk) buf.dith(sx - 14, y - 8, sw + 28, sh + 18, "c4", (i, j) => 0.42 - Math.max(0, sx - i, i - sx - sw) / 34 - Math.max(0, y - j + 4, j - y - sh) / 30);
    buf.napis(nap, sx + 1, y + 1, "m0", s);
    buf.napis(nap, sx, y, on && !blysk ? "w0" : "m4", s);
  }

  // pokaz: pokój nr w trakcie pracy ma postęp 0..1, wcześniejsze stoją gotowe, dalsze czekają po ciemku (-1)
  function postep(i, t) {
    const k = S.pokaz;
    if (!ruch()) return 1;
    return !k ? -1 : i === k.nr ? Math.max(0, Math.min(1, (t - k.od) / k.ms)) : i < k.gotowe ? 1 : -1;
  }
  function rysujSale(oy, t) {
    for (let i = 0; i < 4; i++) {
      const m = sale.miejsce(i, S.pokaz ? S.pokaz.nr : 0);
      if (!m) continue;
      const p = postep(i, t), [x, y] = m, stara = plansze[i], teraz = S.pokaz && S.pokaz.nr === i;
      if (!stara || stara.p !== p || stara.nazwa !== S.nazwa || (p > 0 && p < 1)) plansze[i] = { p, nazwa: S.nazwa, b: budSala(i, p, t, ruch(), { nazwa: S.nazwa }) };
      const b = plansze[i].b, gora = y + oy;
      for (let j = Math.max(0, -gora); j < Math.min(b.h, H - gora); j++) buf.d.set(b.d.subarray(j * b.w, j * b.w + Math.min(b.w, W - x)), (gora + j) * W + x);
      if (teraz && szeroko) for (const [a, c, w, h] of [[-2, -2, b.w + 4, 1], [-2, b.h + 1, b.w + 4, 1], [-2, -2, 1, b.h + 4], [b.w + 1, -2, 1, b.h + 4]]) buf.rect(x + a, gora + c, w, h, "l3");
    }
  }

  function rysuj(t) {
    if (!W) return;
    const f = S.final ? t - finalOd : -1, swit = f < 0 ? 0 : ruch() ? gladko((f - 1500) / 2600) : 1;
    oswietl(jasnosc);
    // piętra pod kamerą, górne na końcu: zasłania wieżę, która na telefonie jest wyższa niż jej piętro
    const p0 = Math.min(3, Math.floor(poz)), przes = Math.round((poz - p0) * H);
    for (const [nr, oy] of [[p0 + 1, H - przes], [p0, -przes]]) {
      if (nr > 3 || oy >= H) continue;
      const src = nr === 0 ? swiatlo.d : pietra[nr].d, od = Math.max(0, -oy), ile = H - Math.max(0, -oy) - Math.max(0, oy);
      buf.d.set(src.subarray(od * W, (od + ile) * W), Math.max(0, oy) * W);
      if (nr === 0) rysujSzyld(oy);
      if (nr === 1) rysujLampki(oy);
      if (nr === 2) rysujSale(oy, t);
      if (nr === 3) {
        const noc = pietra[3], dzien = pietra[4];
        if (swit > 0) for (let i = 0; i < W * H; i++) if (swit > BUD_BAYER[((i / W | 0) & 3) * 4 + (i % W & 3)]) buf.d[i] = dzien.d[i];
        if (swit > 0) dzien.slonce(buf, Math.round(gy + 78 - 128 * (ruch() ? gladko((f - 1800) / 3200) : 1)));
        for (let j = Math.max(0, gy - 72); j < H; j++) for (let i = 0; i < W; i++) {
          const y = j + oy;
          if (y < 0 || y >= H) continue;
          const c = (swit > BUD_BAYER[(j & 3) * 4 + (i & 3)] ? dzien : noc).miasto.d[j * W + i];
          if (c) buf.d[y * W + i] = c;
        }
        rysujWieze(oy, t, f);
      }
    }
    // platformę windy widać w drodze i wtedy, gdy Jarvo stoi przy górnych pokojach
    if (Math.abs(poz - ku) > 0.004 || rob.y < -0.5) {
      const x0 = Math.round(rob.x) - 5, y0 = gy + Math.round(rob.y);
      buf.rect(x0, y0, 66, 7, "m0"); buf.rect(x0 + 1, y0, 64, 2, "m6"); buf.rect(x0 + 1, y0 + 2, 64, 3, "m4");
      for (let x = x0 + 5; x < x0 + 60; x += 8) buf.rect(x, y0 + 3, 4, 1, "l3");
      buf.rect(x0 + 27, y0 + 7, 12, H, "m0"); buf.rect(x0 + 28, y0 + 7, 10, H, "m5"); buf.rect(x0 + 29, y0 + 7, 2, H, "m7");
    }
    if (poz < 0.5 && jasnosc < 0.5) { buf.rect(cx0 - 5, gy - 50, 4, 2, "l3"); if (ruch() && (t / 600 | 0) % 2) buf.blask(cx0 - 3, gy - 49, 9, 0.7, "l2"); }
    robot(t);
    rysujKostke(t, f);
    rysujFinal(t, f);
    for (const s of iskry) buf.rect(Math.round(s.x), Math.round(s.y), 2, 2, s.c);
    const wstrzas = ruch() && f > START_OKIEN && f < START_OKIEN + 240 ? ((f / 40 | 0) % 2 ? 1 : -1) : 0;
    ctx.putImageData(obraz, 0, wstrzas);
  }

  // stan goni cel: jazda windy, zapalanie lamp, oczy, iskry; zwraca, czy coś się jeszcze rusza
  function krok(t, dt) {
    if (!ruch()) { rob.x = rob.dx; rob.y = rob.dy; poz = ku; jasnosc = S.krok === "witaj" ? 0 : 1; szyld = S.imie ? 1 : 0; lampkiTeraz = S.lampki; pradTeraz = S.prad; return false; }
    const j = (t - jazda) / (380 + 380 * Math.abs(ku - z));
    poz = j >= 1 ? ku : z + (ku - z) * gladko(j);
    const jr = gladko((t - rob.od) / rob.ms);
    rob.x = rob.ox + (rob.dx - rob.ox) * jr; rob.y = rob.oy + (rob.dy - rob.oy) * jr;
    const bl = t - lampaOd - 90;              // palec dochodzi do włącznika, świetlówka: mignie dwa razy i świeci
    jasnosc = S.krok === "witaj" || bl < 0 ? 0 : bl < 60 ? 0.8 : bl < 140 ? 0.1 : bl < 220 ? 1 : bl < 330 ? 0.25 : 1;
    szyld = S.imie ? 1 : 0;
    lampkiTeraz += Math.sign(S.lampki - lampkiTeraz) * Math.min(Math.abs(S.lampki - lampkiTeraz), dt * 0.5);
    pradTeraz += (S.prad - pradTeraz) * Math.min(1, dt * 4);
    for (let i = iskry.length - 1; i >= 0; i--) { const s = iskry[i]; s.t -= dt; s.vy += 90 * dt; s.x += s.vx * dt; s.y += s.vy * dt; if (s.t <= 0) iskry.splice(i, 1); }
    const widac = t - ptr.t < 2200, gx = rob.x + 29, ox = widac ? ptr.x - gx : S.patrz ? S.patrz[0] * 100 : 0, oy = widac ? ptr.y - (gy + rob.y - 64) : S.patrz ? S.patrz[1] * 100 : 0, q = 1 - Math.exp(-dt * 9);
    okoX += (Math.max(-3, Math.min(3, ox / 34)) - okoX) * q; okoY += (Math.max(-3, Math.min(3, oy / 40)) - okoY) * q;
    if (t > mrugnij + 130) mrugnij = t + 2200 + Math.random() * 3800;
    return S.mowi || j < 1 || jr < 1 || (S.krok === "pokaz" && S.pokaz && t < S.pokaz.od + S.pokaz.ms + 200) || bl < 400 || iskry.length > 0 || widac || t - hop < 700 || (S.final && t - finalOd < 9000) || Math.abs(S.lampki - lampkiTeraz) > 0.001;
  }
  function klatka(t) {
    raf = 0;
    if (!zyje || document.hidden) { ostatni = 0; return; }
    if (ruch()) raf = requestAnimationFrame(klatka);
    if (ruch() && t > zajety && t - ostatni < 78) return;       // w spoczynku ok. 12 klatek
    const dt = Math.min(0.05, ostatni ? (t - ostatni) / 1000 : 0.016);
    ostatni = t;
    if (krok(t, dt)) zajety = t + 200;
    rysuj(t);
  }
  const budz = () => { zajety = performance.now() + 300; if (zyje && !raf) raf = requestAnimationFrame(klatka); };

  const wskaznik = (e) => { const r = plotno.getBoundingClientRect(); ptr.x = (e.clientX - r.left) / P; ptr.y = (e.clientY - r.top) / P; ptr.t = performance.now(); if (e.pointerType === "mouse") budz(); };
  const obs = new ResizeObserver(() => { zmierz(); rysuj(performance.now()); budz(); });
  zmierz();
  obs.observe(dom);
  window.addEventListener("pointermove", wskaznik, { passive: true });
  document.addEventListener("visibilitychange", budz);
  bezRuchu.addEventListener("change", budz);

  return {
    stan(n) {
      const t = performance.now();
      if (n.agenci !== undefined && n.agenci !== S.agenci) { S.agenci = n.agenci; klucz = ""; zmierz(); }
      if (n.krok && n.krok !== S.krok) {
        const cel = BUD_PIETRA[n.krok];
        if (S.krok === "witaj") { lampaOd = t; }
        if (cel !== ku) { z = poz; ku = cel; jazda = t; }
      }
      if (n.final && !S.final) { wystrzelone = 0; finalOd = ruch() ? Math.max(t, jazda + 900) : -1e9; hop = finalOd + 2200; }
      if (n.imie && !S.imie) { hop = t; macha = t; }
      const pokaz = n.pokaz === null ? S.pokaz : n.pokaz;       // po wyjściu z pokazu pokoje jadą dalej z ostatnim wynikiem
      const inny = n.krok && n.krok !== S.krok;
      Object.assign(S, n);
      if (n.krok) S.pokaz = pokaz;
      if (inny) zmierz();
      if (W) ustawRobota(t, Math.abs(ku - z) && t - jazda < 60 ? 380 + 380 * Math.abs(ku - z) : 460);
      budz();
    },
    odRazu(k) { poz = z = ku = BUD_PIETRA[k]; lampaOd = -1e9; S.krok = k; if (W) ustawRobota(-1e9); },
    przypnij() { przypina = performance.now(); budz(); },
    koniec() { zyje = false; if (raf) cancelAnimationFrame(raf); obs.disconnect(); window.removeEventListener("pointermove", wskaznik); document.removeEventListener("visibilitychange", budz); bezRuchu.removeEventListener("change", budz); },
  };
}

// Scena w React: `krok`, `imie`, `lampki` (0..1 z długości opowieści), `prad` (0..1 pobierania modelu), `final` (mózg
// podłączony), `kartki` (ile wisi na ścianie: nowa = Jarvo ją przypina), `patrz` ([x, y] kierunek oczu). Dzieci (dymek,
// kartki) dostają w stylu --p (piksel rysunku), --os (oś sceny) i --grunt (wysokość podłogi) w pikselach CSS, a --sale
// i --tresc to lewy brzeg pokojów pokazu i miejsce na tekst obok nich. `pokaz` = { nr, gotowe, od, ms }: pokój, w którym
// trwa praca, ile pokojów skończyło, kiedy zaczęła się scena (performance.now) i ile trwa; `nazwa` trafia na stronę w pokoju.
function Budynek({ krok, imie, lampki = 0, prad = 0, final = false, kartki = 0, mowi = false, agenci = 9, patrz = null, pokaz = null, nazwa = "", widmo, children }) {
  const dom = useRef(null), plotno = useRef(null), scena = useRef(null), bylo = useRef(kartki);
  useEffect(() => {
    const s = scena.current = budScena(plotno.current, dom.current, (u) => {
      const st = dom.current.parentElement.style;
      st.setProperty("--sale", `${u.sale}px`); st.setProperty("--tresc", `${u.tresc}px`);
      st.setProperty("--p", `${u.p}px`); st.setProperty("--os", `${u.os}px`); st.setProperty("--grunt", `${u.grunt}px`);
    });
    s.stan({ widmo });
    s.odRazu(krok);
    return () => s.koniec();
  }, []);
  useEffect(() => { scena.current.stan({ krok, imie, lampki, prad, final, mowi, agenci, patrz, pokaz, nazwa }); },
    [krok, imie, lampki, prad, final, mowi, agenci, patrz && patrz.join(), pokaz && Object.values(pokaz).join(), nazwa]);
  useEffect(() => { if (kartki > bylo.current) scena.current.przypnij(); bylo.current = kartki; }, [kartki]);
  return html`<div class="j-bud" ref=${dom}><canvas ref=${plotno} aria-hidden="true"></canvas>${children}</div>`;
}

Zasoby.daj({ Budynek, Napis, Rysunek });
