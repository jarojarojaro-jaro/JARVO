// Budynek pierwszego spotkania (docs/HQ.md „Pierwsze spotkanie”, pakiet „budynek”, wczytuje go tylko 37-poznajmy.js):
// ciąg dalszy pikselowego budynku z jarvo.pl, już w środku. Cztery piętra jedno pod drugim: hol z drzwiami (ciemno, dopóki
// ktoś nie zapali światła; imię staje na szyldzie nad drzwiami), jasna pracownia (lampki zapalają się razem z opowieścią),
// cztery pokoje z pokazem pracy (37-budynek-pokaz.js) i ulica z wieżą zespołu (śpi, dopóki nie ma mózgu; po podłączeniu zapala się okno po oknie i wschodzi słońce).
// Jarvo stoi na windzie, a świat przesuwa się za nim, jak na stronie. Wszystko rysuje kod w buforze Uint32 (1 piksel
// rysunku = całkowita liczba pikseli ekranu). Jarvo (37-budynek-postac.js) i rekwizyty (37-budynek-rekwizyty.js) to
// atlasy w tej samej siatce, kładzione piksel w piksel, bez skalowania.
// Bez ruchu (prefers-reduced-motion) stoją gotowe kadry: rysujemy tylko po zmianie stanu.

const budKolor = (h) => (255 << 24 | parseInt(h.slice(4, 6), 16) << 16 | parseInt(h.slice(2, 4), 16) << 8 | parseInt(h.slice(0, 2), 16)) >>> 0;
const BUD_K = Object.fromEntries(Object.entries({ m0: "0A0D14", m1: "0E121A", m2: "171D29", m3: "232B3B", m4: "343D50", m5: "525C72", m6: "747D90",
  m7: "A7AEBE", w0: "FFFDF4", w1: "F2F1E8", w2: "DEDBCD", w3: "C2BDAC", w4: "9A9484", c0: "24090F", c1: "3D0D19", c2: "6A1024", c3: "98162C",
  c4: "D4213D", c5: "EE4457", c6: "FF7E6B", c7: "FFB58F", c8: "FFD9AE", l0: "2C3F10", l1: "5C8518", l2: "8FCB26", l3: "B8FF3D", l4: "E2FF9E",
  d0: "2E1B18", d1: "4A2C22", d2: "6E4430", d3: "93603F", d4: "B98A5E", d5: "D9B07E", n0: "10162E", n1: "1C2547", n2: "2F3C64", n3: "3B4A78",
  n4: "5B7BD0", n5: "8DBBE8", n6: "C9E4F6", t1: "1F5C58", t2: "3FA095", t3: "8AD8CB", v1: "4B3A78", v2: "8A72C4", v3: "C3B0EC", y1: "8C5A1E", y2: "E8A33D", y3: "FFD978", s0: "17111F" })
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

// ---------------------------------------------------------------- atlasy: rekwizyty i Jarvo jako piksele w pamięci
const BUD_ATLAS = { rekw: null, postac: null };
const budWczytaj = () => Promise.all([["rekw", BUD_REKWIZYTY.obraz], ["postac", BUD_POSTAC.obraz]].map(([co, obraz]) => new Promise((ok) => {
  if (BUD_ATLAS[co] || !obraz) { ok(); return; }
  const im = new Image();
  im.onload = () => {
    const c = document.createElement("canvas"), w = c.width = im.naturalWidth, h = c.height = im.naturalHeight, x = c.getContext("2d", { willReadFrequently: true });
    x.drawImage(im, 0, 0);
    BUD_ATLAS[co] = { w, h, d: new Uint32Array(x.getImageData(0, 0, w, h).data.buffer) };
    ok();
  };
  im.onerror = ok;
  im.src = obraz;
})).concat(budMiarka || !window.FontFace ? [] : (() => {
  const k = new FontFace("Jarvo Marker", `url(${BUD_KROJ})`);
  document.fonts.add(k);
  return k.load().then(() => { const c = document.createElement("canvas").getContext("2d"); c.font = '500 100px "Jarvo Marker"'; budMiarka = c; }, () => {});
})()));

// ---------------------------------------------------------------- plansza: bufor z prostym rysowaniem (jak site/tools)
function budPlansza(w, h, d) {
  const B = { w, h, d: d || new Uint32Array(w * h) };
  // pełna plansza bez przezroczystości: całe rzędy naraz
  B.kafel = (S, x, y) => {
    const a = Math.max(0, -x), n = Math.min(S.w, w - x) - a;
    if (n > 0) for (let j = Math.max(0, -y), e = Math.min(S.h, h - y); j < e; j++) B.d.set(S.d.subarray(j * S.w + a, j * S.w + a + n), (y + j) * w + x + a);
  };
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
  // kawałek atlasu 1:1 (przezroczysty albo pełny piksel): `kol` = Map zamian kolorów, `moc` = przyciemnienie
  // rysunku, `cien` zamiast rysować przyciemnia to, co pod spodem, `gest` < 1 = tylko część pikseli w kratkę (przenikanie; tablica = osobno dla każdego rzędu planszy), `tnij` = [od x, do x] widocznego pasa
  B.klocek = (A, sx, sy, sw, sh, x, y, { kol = null, moc = null, cien = null, gest = 1, tnij = null } = {}) => {
    if (!A) return;
    const pam = moc && (BUD_MOCE.get(moc) || BUD_MOCE.set(moc, new Map()).get(moc));      // kolory rysunków są z palety, więc wynik mnożenia wystarczy policzyć raz
    for (let j = Math.max(0, -y), e = Math.min(sh, h - y); j < e; j++) for (let g = typeof gest === "number" ? gest : gest[y + j], i = g > 0 ? Math.max(0, tnij ? tnij[0] - x : 0, -x) : sw, k = Math.min(sw, w - x, tnij ? tnij[1] - x : sw); i < k; i++) {
      let c = A.d[(sy + j) * A.w + sx + i];
      if (!(c >>> 24) || (g < 1 && g <= BUD_BAYER[((y + j) & 3) * 4 + ((x + i) & 3)])) continue;
      if (cien) { B.d[(y + j) * w + x + i] = budRazy(B.d[(y + j) * w + x + i], cien); continue; }
      if (kol && kol.has(c)) c = kol.get(c);
      if (moc) { let q = pam.get(c); if (q === undefined) pam.set(c, q = budRazy(c, moc)); c = q; }
      B.d[(y + j) * w + x + i] = c;
    }
  };
  // rekwizyt z atlasu: x to lewy brzeg, y to podłoga pod nim
  B.rekw = (nazwa, x, y, o) => { const r = BUD_REKWIZYTY.pola[nazwa]; if (r) B.klocek(BUD_ATLAS.rekw, r[0], r[1], r[2], r[3], x, y - r[3], o); };
  B.wklej = (S, x, y, o) => B.klocek(S, 0, 0, S.w, S.h, x, y, o);
  // cień: kolory pod prostokątem × mnożnik; f(i, j) wybiera piksele
  B.cien = (x, y, ww, hh, moc = BUD_CIEN, f = null) => {
    for (let j = Math.max(0, y); j < Math.min(h, y + hh); j++) for (let i = Math.max(0, x); i < Math.min(w, x + ww); i++)
      if (!f || f(i, j)) B.d[j * w + i] = budRazy(B.d[j * w + i], moc);
  };
  // cień pod nogami albo pod meblem: spłaszczona elipsa z twardym środkiem i kratką na brzegu
  B.cienPod = (sx, sy, rx, ry, moc = BUD_CIEN) => B.cien(sx - rx, sy - ry, 2 * rx + 1, 2 * ry + 1, moc, (i, j) => { const q = ((i - sx) / rx) ** 2 + ((j - sy) / ry) ** 2; return q < 0.62 || (q < 1 && (i + j) % 2 === 0); });
  // światło dodane do obrazu w sześciu stopniach, na granicy stopnia wąski pas kratki; moc(i, j) 0..1
  B.swiec = (x, y, ww, hh, c, f) => {
    const k = budK(c);
    for (let j = Math.max(0, y); j < Math.min(h, y + hh); j++) for (let i = Math.max(0, x); i < Math.min(w, x + ww); i++) { const n = budStopien(f(i, j), i, j); if (n) B.d[j * w + i] = budDodaj(B.d[j * w + i], k, n); }
  };
  // okrągła poświata: rozkład stopni liczony raz na (promień, moc, położenie w kratce)
  B.blask = (x, y, r, moc, c) => {
    const kl = `${r}|${moc.toFixed(2)}|${x & 3}|${y & 3}`;
    let S = BUD_BLASKI.get(kl);
    if (!S) {
      S = new Uint8Array(4 * r * r);
      for (let j = 0; j < 2 * r; j++) for (let i = 0; i < 2 * r; i++) { const q = 1 - Math.hypot(i - r, j - r) / r; if (q > 0) S[j * 2 * r + i] = budStopien(q * q * moc, x - r + i, y - r + j); }
      if (BUD_BLASKI.size > 200) BUD_BLASKI.clear();
      BUD_BLASKI.set(kl, S);
    }
    const k = budK(c);
    for (let j = Math.max(0, r - y); j < Math.min(2 * r, h - y + r); j++) for (let i = Math.max(0, r - x), o = j * 2 * r + i, p = (y - r + j) * w + x - r + i, e = Math.min(2 * r, w - x + r); i < e; i++, o++, p++) if (S[o]) B.d[p] = budDodaj(B.d[p], k, S[o]);
  };
  return B;
}
const BUD_BLASKI = new Map(), BUD_MOCE = new Map();
const budStopien = (moc, i, j) => { const t = moc * 6, k = t | 0; return t <= 0.2 ? 0 : Math.min(6, k + (t - k > (BUD_BAYER[(j & 3) * 4 + (i & 3)] - 0.5) * 0.4 + 0.5 ? 1 : 0)); };
const budDodaj = (d, k, n) => (255 << 24 | Math.min(255, (d >> 16 & 255) + ((k >> 16 & 255) * n / 7 | 0)) << 16 | Math.min(255, (d >> 8 & 255) + ((k >> 8 & 255) * n / 7 | 0)) << 8 | Math.min(255, (d & 255) + ((k & 255) * n / 7 | 0))) >>> 0;
// kolor × [r, g, b] / 256, a trzy następne liczby (ciepłe światło) dodają się na końcu
const budRazy = (c, [r, g, b, dr = 0, dg = 0, db = 0]) => (255 << 24 | Math.min(255, ((c >> 16 & 255) * b >> 8) + db) << 16 | Math.min(255, ((c >> 8 & 255) * g >> 8) + dg) << 8 | Math.min(255, ((c & 255) * r >> 8) + dr)) >>> 0;
const BUD_CIEN = [150, 156, 186], BUD_CIEN_JASNY = [206, 204, 208];
const budLos = (s) => () => { s = (s * 1103515245 + 12345) & 0x7fffffff; return s / 0x7fffffff; };

// ---------------------------------------------------------------- piętra: tła rysowane raz na rozmiar ekranu
// gy = linia, na której stoi Jarvo. Podłoga ma głębokość: zaczyna się BUD_GLAB pikseli wyżej, przy ścianie, a pod nią jest strop
const BUD_PODLOGA = 24, BUD_GLAB = 8;

// podłoga z desek w skrócie i czoło stropu z nitami; [ciemny, deska, jasny, krawędź] i kolory stali
function budPodloga(B, [lo, c, hi, kraw], [s2, s, s1, s0]) {
  const gy = B.h - BUD_PODLOGA, y0 = gy - BUD_GLAB, q = budLos(77);
  let y = y0;
  for (const [n, h] of [[0, 2], [1, 3], [2, 4], [3, 7]]) {          // rzędy desek, im bliżej, tym szersze
    budDrewno(B, 0, y, B.w, h, [lo, c, n % 2 ? hi : c], 31 + n);
    for (let x = Math.floor(q() * 60); x < B.w; x += 50 + n * 14 + Math.floor(q() * 40)) { B.rect(x, y, 1, h, lo); B.rect(x + 1, y, 1, h, hi); }
    y += h; B.rect(0, y - 1, B.w, 1, lo);
  }
  B.rect(0, y, B.w, 1, kraw); B.rect(0, y + 1, B.w, 2, lo); B.rect(0, y + 3, B.w, 1, "m0"); y += 4;
  B.rect(0, y, B.w, B.h - y, s); B.rect(0, y, B.w, 1, s1); B.rect(0, y + 1, B.w, 1, s0); B.rect(0, B.h - 2, B.w, 1, s2); B.rect(0, B.h - 1, B.w, 1, "m0");
  for (let x = 9; x < B.w; x += 26) budSruba(B, x, y + 3, s0, s1, s2);
}

// dalekie miasto: sylwety z jaśniejszą krawędzią od lewej i oknami; [ciemny, dom, światło krawędzi]
function budMiasto(B, base, od, [ciem, dom, kraw], okna, gest, ziarno, [hMin, hMax], [wMin, wMax]) {
  const q = budLos(ziarno);
  for (let x = od; x < B.w;) {
    const w = wMin + Math.floor(q() * (wMax - wMin)), h = hMin + Math.floor(q() * (hMax - hMin)), k = q(), y = base - h;
    B.rect(x, y, w, h, dom); B.rect(x, y, 1, h, kraw); B.rect(x, y, w, 1, kraw); B.rect(x + w - 2, y, 2, h, ciem);
    if (k < 0.3) { B.rect(x + (w >> 1), y - 11, 1, 11, dom); B.dot(x + (w >> 1), y - 12, okna[0]); } else if (k < 0.6) { B.rect(x + 3, y - 4, Math.max(3, w - 8), 4, dom); B.rect(x + 3, y - 4, Math.max(3, w - 8), 1, kraw); }
    for (let j = y + 5; j < base - 3; j += 6) for (let i = x + 3; i < x + w - 4; i += 5) if (q() < gest) { const c = okna[Math.floor(q() * okna.length)]; B.rect(i, j, 2, 3, c); }
    x += w;
  }
}

// lampy w holu: [x, dół żarówki, moc]. Pierwsza wisi nad Jarvem, a gdy scena jest niska (telefon), obok jego głowy, nad włącznikiem
const budHolLampy = (gy, cx0, szeroko) => { const y = Math.max(gy - 190, 30); return [[y < gy - 124 ? cx0 - 57 : cx0 - 9, y, 1], ...(szeroko ? [[cx0 + 160, gy - 214, 0.75]] : [])]; };
function budHol(W, H, cx0, szeroko) {
  const B = budPlansza(W, H), gy = H - BUD_PODLOGA, f = gy - BUD_GLAB, q = budLos(19);
  let miasto = null;
  // ściana z dużych płyt: szew, faza i nity w rogach
  budTynk(B, 0, 0, W, f, "m3", "2A3448", "1F2737", 3, 70);
  const PL = 64, x0 = ((cx0 + 59 + 32) % PL) - PL, rzedy = [f - 189, f - 253, f - 317];
  for (const y of rzedy) { B.rect(0, y, W, 1, "m1"); B.rect(0, y + 1, W, 1, "m4"); B.rect(0, y - 1, W, 1, "m2"); }
  for (let x = x0; x < W; x += PL) {
    B.rect(x, 0, 1, f, "m1"); B.rect(x + 1, 0, 1, f, "m4"); B.rect(x - 1, 0, 1, f, "m2");
    for (const y of [...rzedy, f - 60]) { budSruba(B, x + 5, y - 7, "m4", "m5", "m1"); budSruba(B, x + PL - 7, y - 7, "m4", "m5", "m1"); if (y !== f - 60) { budSruba(B, x + 5, y + 5, "m4", "m5", "m1"); budSruba(B, x + PL - 7, y + 5, "m4", "m5", "m1"); } }
  }
  for (let i = 0; i < W / 40; i++) { const x = Math.floor(q() * W), y = Math.floor(q() * (f - 70)), n = 3 + Math.floor(q() * 5); for (let k = 0; k < n; k++) B.dot(x + (k * 0.7 | 0), y + k, "m2"); }      // rysy
  // boazeria: listwa, kasetony i cokół
  B.rect(0, f - 58, W, 58, "m2"); B.cien(0, f - 52, W, 3);
  for (let x = x0; x < W; x += 32) { budPlyta(B, x + 2, f - 48, 29, 37, ["m0", "m1", "m2", "m3", "m4"], "m0"); budWneka(B, x + 7, f - 43, 19, 27, ["m0", "m1", "1F2737", "m4"]); B.dith(x + 9, f - 41, 15, 10, "m3", (i, j) => 0.55 - (j - f + 41) / 14); }
  budPlyta(B, -2, f - 60, W + 4, 8, ["m2", "m3", "m4", "m5", "m6"]);
  budPlyta(B, -2, f - 9, W + 4, 10, ["m0", "m1", "m2", "m3", "m4"]);
  budPodloga(B, ["d1", "d2", "d3", "d4"], ["m1", "m3", "m6", "m4"]);
  // smuga odbicia drzwi i chodniczek
  const dx = cx0 + 20;
  budDrzwi(B, dx, f - 133);
  B.rect(dx - 9, f, 96, 1, "d0"); B.cien(dx - 7, f, 92, 3);
  B.rect(dx - 4, gy - 4, 88, 7, "m0"); B.rect(dx - 3, gy - 3, 86, 5, "c2"); B.rect(dx - 3, gy - 3, 86, 1, "c3"); for (let i = 0; i < 86; i += 4) B.rect(dx - 3 + i, gy - 1, 2, 1, "c4"); B.rect(dx - 1, gy - 2, 82, 1, "y2"); B.rect(dx - 1, gy + 1, 82, 1, "y1");
  // skrzynka włącznika przy ręce Jarva i rurka z kablem do sufitu; dźwignię rysuje scena, bo przeskakuje
  const wx = cx0 - 17, wy = gy - 75;
  B.cien(wx + 19, wy + 3, 3, 31); B.cien(wx + 16, 0, 2, wy);
  B.rect(wx + 12, 0, 4, wy, "m0"); B.rect(wx + 13, 0, 2, wy, "m5"); B.rect(wx + 13, 0, 1, wy, "m7");
  for (let y = wy - 8; y > 0; y -= 46) budPlyta(B, wx + 9, y, 10, 5, ["m2", "m3", "m4", "m5", "m7"]);
  budPlyta(B, wx, wy, 19, 33, ["m3", "m4", "m5", "m6", "m7"]);
  for (const [a, b] of [[2, 2], [16, 2], [2, 30], [16, 30]]) B.dot(wx + a, wy + b, "m2");
  B.rect(wx + 6, wy + 4, 7, 21, "m0"); B.rect(wx + 7, wy + 5, 5, 19, "m1"); B.rect(wx + 7, wy + 23, 5, 1, "m3"); B.rect(wx + 13, wy + 5, 1, 20, "m7");
  if (szeroko) {
    // okno na miasto o zmierzchu, pod nim rzeczy po przeprowadzce
    const S = budPlansza(66, 98);
    S.vgrad(0, 98, ["m1", "s0", "c0", "c1", "c2", "c3", "c4", "c6", "c7"]);
    budMiasto(S, 98, -3, ["c0", "c1", "c2"], ["c4", "c6"], 0.18, 5, [26, 52], [9, 18]);
    budMiasto(S, 98, -5, ["m0", "s0", "2C1A28"], ["c8", "y3", "c6"], 0.26, 9, [10, 36], [11, 20]);
    budOkno(B, cx0 + 132, gy - 188, S, ["m2", "m3", "m4", "m5", "m7"]);
    miasto = [cx0 + 132, gy - 188, B.d.slice()];
    budSkrzynka(B, cx0 + 124, f + 4, 46, 33); budSkrzynka(B, cx0 + 131, f - 29, 33, 23);
    budMonstera(B, cx0 + 191, f + 5);
    budWieszak(B, cx0 - 138, f + 4); budGasnica(B, cx0 - 176, f - 62);
  }
  for (const [x, y] of budHolLampy(gy, cx0, szeroko)) budLampa(B, x, y);
  // szyby bez przyciemnienia: wieczorne miasto widać także w ciemnym holu
  B.okno = (d) => {
    if (!miasto) return;
    const [x, y, zr] = miasto;
    for (const [a, b, c, e] of [[0, 0, 31, 39], [36, 0, 30, 39], [0, 44, 31, 54], [36, 44, 30, 54]]) for (let j = y + b; j < y + b + e; j++) if (x + a < W) d.set(zr.subarray(j * W + x + a, j * W + Math.min(W, x + a + c)), j * W + x + a);
  };
  return B;
}
// biuro Jarva: gdzie są drzwi do holu (lewy brzeg skrzydła) i tablica (powierzchnia do pisania)
function budBiuroUklad(W, H, cx0, szeroko) {
  const gy = H - BUD_PODLOGA, x = cx0 - (szeroko ? 14 : 20), y = szeroko ? 62 : Math.max(8, Math.min(24, gy - 128));
  return { jarvo: szeroko ? x - 4 : cx0 - 55, drzwi: szeroko ? Math.max(Math.ceil(W * 0.47) + 6, cx0 - 152) : cx0 - 152, tab: { x, y, w: W - (szeroko ? 18 : 9) - x, h: gy - (szeroko ? 86 : 34) - y } };
}
function budPracownia(W, H, cx0, szeroko) {
  const B = budPlansza(W, H), gy = H - BUD_PODLOGA, f = gy - BUD_GLAB, { drzwi, tab } = budBiuroUklad(W, H, cx0, szeroko);
  budTynk(B, 0, 0, W, f, "w1", "w0", "E6E2D6", 21, 60);
  // boazeria z kremowych desek
  const od = szeroko ? drzwi - 2 : 0;           // pod pytaniem ściana jest gładka
  B.rect(od, f - 50, W, 50, "w2");
  for (let x = od + 4; x < W; x += 13) { B.rect(x, f - 45, 1, 37, "w4"); B.rect(x + 1, f - 45, 1, 37, "w0"); B.rect(x + 11, f - 45, 2, 37, "D0CBBC"); for (let k = 0; k < 3; k++) B.rect(x + 3 + (k * 5 + x) % 7, f - 40 + k * 11, 1, 5, "w3"); }
  budPlyta(B, od - 2, f - 52, W + 4, 7, ["w4", "w3", "w2", "w0", "w0"], "w4"); budPlyta(B, -2, f - 9, W + 4, 10, ["w4", "w3", "w2", "w1", "w0"], "w4");
  budPodloga(B, ["d2", "d3", "d4", "d5"], ["w4", "w3", "w0", "w1"]);
  budDrzwi(B, drzwi, f - 133, BUD_CIEN_JASNY);
  B.rect(drzwi - 9, f, 96, 1, "d1"); B.cien(drzwi - 7, f, 92, 3, BUD_CIEN_JASNY);
  budTablica(B, tab);
  const stoi = (n, x, y = f + 4) => { const r = BUD_REKWIZYTY.pola[n]; if (!r) return; B.klocek(BUD_ATLAS.rekw, r[0], r[1], r[2], r[3] - 6, x + 5, y - r[3] + 3, { cien: BUD_CIEN_JASNY }); B.cienPod(x + (r[2] >> 1) + 3, y, (r[2] >> 1) + 4, 3); B.rekw(n, x, y); };
  if (szeroko) {
    // okno nad drzwiami: to samo miasto o zmierzchu, co w holu
    const S = budPlansza(58, 42);
    S.vgrad(0, 42, ["c1", "c2", "c3", "c4", "c6", "c7"]); budMiasto(S, 42, -3, ["c0", "c1", "c2"], ["c4", "c6"], 0.18, 5, [14, 28], [9, 18]); budMiasto(S, 42, -5, ["m0", "s0", "2C1A28"], ["c8", "y3", "c6"], 0.26, 9, [6, 18], [11, 20]);
    budOkno(B, drzwi + 10, f - 214, S, ["w4", "w3", "w2", "w0", "w0"], BUD_CIEN_JASNY);
    // biurko z monitorem, krzesło, niska półka ze zdjęciami i rośliny
    stoi("regal-maly", cx0 + 150); stoi("biurko", cx0 + 42);
    B.rekw("lampka", cx0 + 46, f - 30); B.swiec(cx0 + 36, f - 60, 46, 30, "y1", (i, j) => 0.3 - Math.hypot((i - cx0 - 59) / 22, (j - f + 32) / 22) * 0.3);
    budMonitor(B, cx0 + 76, f - 30); B.rekw("globus", cx0 + 152, f - 42);
    for (const [a, k] of [[179, "c4"], [192, "n4"]]) { B.rect(cx0 + a, f - 57, 12, 15, "m0"); B.rect(cx0 + a + 1, f - 56, 10, 13, "d4"); B.rect(cx0 + a + 1, f - 56, 10, 1, "d5"); B.rect(cx0 + a + 3, f - 54, 6, 9, "n6"); B.rect(cx0 + a + 4, f - 52, 4, 4, "w1"); B.rect(cx0 + a + 5, f - 51, 2, 2, "m0"); B.rect(cx0 + a + 3, f - 48, 6, 3, k); }
    stoi("krzeslo", cx0 + 118, f + 11);
  } else if (gy - 34 > tab.y + 60 && W - cx0 > 120) stoi("roslina-jasna", W - 34, f + 5);
  B.uklad = { drzwi, tab };
  return B;
}
// tablica suchościeralna: rama z aluminium, narożniki, połysk, półka z markerami i gąbką
function budTablica(B, { x, y, w, h }) {
  B.cien(x - 4, y + h + 6, w + 14, 9, BUD_CIEN_JASNY); B.cien(x + w + 6, y, 6, h + 6, BUD_CIEN_JASNY);
  budPlyta(B, x - 6, y - 6, w + 12, h + 12, ["m5", "m6", "m7", "w1", "w0"]);
  B.rect(x - 2, y - 2, w + 4, h + 4, "m5"); B.rect(x - 1, y - 1, w + 2, h + 2, "m0"); B.rect(x, y, w, h, "w0");
  B.rect(x, y, w, 2, "w2"); B.rect(x, y, 2, h, "w2");
  B.dith(x + 2, y + 2, w - 2, h - 2, "F4F1E6", (i, j) => (((i + j) % 150) < 34 || (i + j) % 150 > 44 && (i + j) % 150 < 52 ? 0.55 : 0));
  for (const [a, b] of [[x - 6, y - 6], [x + w, y - 6], [x - 6, y + h], [x + w, y + h]]) budPlyta(B, a, b, 6, 6, ["m2", "m3", "m4", "m5", "m7"]);
  const s = Math.min(92, w - 20), px = x + w - s - 8, py = y + h + 5;
  budPlyta(B, px, py, s, 6, ["m4", "m5", "m6", "m7", "w0"]);
  [["c3", "c4", "c6"], ["n3", "n4", "n5"], ["l0", "l1", "l2"]].forEach(([lo, c, hi], i) => { const a = px + 5 + i * 17; B.rect(a, py - 3, 14, 4, "m0"); B.rect(a + 1, py - 2, 8, 2, c); B.rect(a + 1, py - 2, 8, 1, hi); B.rect(a + 9, py - 2, 4, 2, lo); });
  B.rect(px + s - 26, py - 5, 18, 6, "m0"); B.rect(px + s - 25, py - 4, 16, 2, "y2"); B.rect(px + s - 25, py - 4, 16, 1, "y3"); B.rect(px + s - 25, py - 2, 16, 2, "m4");
}
// monitor na biurku Jarva: na ekranie jego oczy
function budMonitor(B, x, y) {
  B.rect(x + 12, y - 2, 16, 2, "m0"); B.rect(x + 17, y - 7, 6, 6, "m0"); B.rect(x + 18, y - 7, 2, 5, "m5"); B.rect(x + 20, y - 7, 2, 5, "m3");
  budPlyta(B, x, y - 36, 40, 30, ["m1", "m2", "m3", "m4", "m6"]); B.rect(x + 3, y - 33, 34, 22, "m0"); B.rect(x + 4, y - 32, 32, 20, "m1");
  for (let k = 0; k < 5; k++) B.rect(x + 6 + k, y - 26 - k, 2, 1, "m3");
  B.rect(x + 13, y - 27, 3, 10, "l3"); for (let k = 0; k < 5; k++) { B.rect(x + 21 + k, y - 27 + k, 3, 1, "l3"); B.rect(x + 21 + k, y - 18 - k, 3, 1, "l3"); }
  B.rect(x + 32, y - 9, 3, 1, "l3"); B.swiec(x - 6, y - 40, 52, 44, "l1", (i, j) => 0.34 - Math.hypot((i - x - 20) / 30, (j - y + 22) / 26) * 0.34);
}

// piętro pokojów z pokazu i ulica: tło bez ruchomych rzeczy
const budSlonceGora = (gy) => gy - 64;            // środek słońca po wschodzie
function budUlica(W, H, cx0, szeroko, swit) {
  const B = budPlansza(W, H), gy = H - BUD_PODLOGA, f = gy - BUD_GLAB, hz = Math.min(f, 320), s = swit ? "-swit" : "-noc";
  const niebo = swit ? ["m1", "s0", "c0", "c1", "c2", "c3", "c4", "c5", "c6", "c7"] : ["070B18", "070B18", "0D1330", "15193C", "1B1C46", "3D1734", "5A1430"];
  B.rect(0, 0, W, H, budK(niebo[0])); B.vgrad(f - hz, hz, niebo);
  const q = budLos(41);
  for (let i = 0; i < W * H / 900; i++) {
    const x = Math.floor(q() * W), y = Math.floor(q() * (f - 110)), duza = i % 19 === 0;
    if (swit && y > f - 250) continue;
    if (szeroko && x < W * 0.48) { if (i % 3 === 0) B.dot(x, y, "m4"); continue; }      // pod napisami prawie bez gwiazd
    if (duza) { B.rect(x - 1, y, 3, 1, "n4"); B.rect(x, y - 1, 1, 3, "n4"); }
    B.dot(x, y, duza ? "w0" : ["m5", "n5", "m7", "m5"][i % 4]);
  }
  if (!swit) {                                 // księżyc z kraterami
    const x = szeroko ? cx0 - 20 : 30, y = Math.max(54, f - 262);
    B.blask(x, y, 34, 0.5, "n2"); B.disc(x, y, 12, "w3"); B.disc(x - 1, y - 1, 10.6, "w1"); B.disc(x - 3, y - 3, 6, "w0"); for (const [a, b, r] of [[-4, 3, 2.2], [4, -3, 1.6], [3, 6, 1.4], [-6, -4, 1.2]]) B.disc(x + a, y + b, r, "w3");
  } else B.slonce = (S, y) => {
    const r = 100, x0 = cx0 - (szeroko ? 67 : 50), pas = ["c6", "c6", "c7", "c8", "y3", "y3"].map(budK);
    for (let j = Math.max(0, y - r); j < Math.min(f, y + r); j++) for (let i = Math.max(0, x0 - r); i < Math.min(W, x0 + r + 1); i++) {
      if (Math.hypot(i - x0, j - y) > r) continue;
      const t = (j - y + r) / (2 * r) * 4.4, k = t | 0;
      S.d[j * W + i] = pas[Math.min(5, k + (t - k > (BUD_BAYER[(j & 3) * 4 + (i & 3)] - 0.5) * 0.6 + 0.5 ? 1 : 0))];
    }
  };
  for (const [x, y] of szeroko ? [[cx0 - 128, f - 214], [cx0 - 78, f - 288]] : [[8, f - 210], [W - 80, f - 330]]) if (y > 62) B.rekw("chmura" + s, x, y);      // nie pod górnym paskiem
  // miasto osobno, bo słońce wschodzi za nim: dwa plany sylwet, kamienice, chodnik, latarnie i drzewo
  const M = budPlansza(W, H), od = szeroko ? cx0 - 150 : -10;
  budMiasto(M, f, -6, swit ? ["581020", "c2", "c3"] : ["0D1024", "151A38", "20264C"], swit ? ["c5", "c6"] : ["n3", "y2", "n3"], 0.13, 3, [36, 78], [16, 34]);
  budMiasto(M, f, -4, swit ? ["s0", "2E1424", "581020"] : ["m0", "0C1020", "171C34"], swit ? ["c6", "c8", "c7"] : ["n2", "y2", "n3"], 0.12, 11, [18, 50], [18, 38]);
  let x = od;
  for (const n of szeroko ? [2, 1, 0, 1, 2, 0] : [1, 0, 2, 1]) { const r = BUD_REKWIZYTY.pola[`dom-${n}${s}`]; if (!r) break; M.rekw(`dom-${n}${s}`, x, f + 1); x += r[2] - 3; }
  budChodnik(M, swit); if (swit) M.dith(0, f, W, 5, "c6", (i, j) => 0.5 - (j - f) / 12);
  for (const [n, a] of szeroko ? [["drzewo", cx0 - 162], ["latarnia", cx0 - 22], ["drzewo", cx0 + 166]] : [["drzewo", -24], ["latarnia", cx0 - 16]]) { M.cienPod(a + 34, f + 6, 16, 2); M.rekw(n + s, a, f + 6); }
  if (szeroko) M.rekw("hydrant", cx0 - 116, f + 7);
  B.miasto = M;
  // gotowy kadr do kopiowania co klatkę: noc z latarnią, a o świcie słońce już w swoim miejscu
  const C = B.calosc = budPlansza(W, H, B.d.slice());
  if (swit) B.slonce(C, budSlonceGora(gy));
  C.wklej(M, 0, 0);
  if (!swit) for (const b of [4, 23]) C.blask((szeroko ? cx0 - 22 : cx0 - 16) + b, f - 89, 24, 0.8, "y1");
  return B;
}
// chodnik z płyt w skrócie, krawężnik i mokry połysk; pod nim czoło jezdni
function budChodnik(M, swit) {
  const gy = M.h - BUD_PODLOGA, W = M.w, Z = swit ? ["4A2A40", "7E5060", "9C6870", "DCA08C"] : ["10142A", "1A2040", "232B50", "35406C"], q = budLos(8);
  let y = gy - BUD_GLAB;
  for (const [n, h] of [[0, 3], [1, 4], [2, 5], [3, 6]]) {
    M.rect(0, y, W, h, Z[n % 2 ? 1 : 2]); M.rect(0, y, W, 1, Z[n % 2 ? 2 : 3]); M.rect(0, y + h - 1, W, 1, Z[0]);
    for (let x = (n * 11) % 23; x < W; x += 22 + n * 5) { M.rect(x, y, 1, h, Z[0]); M.rect(x + 1, y, 1, h - 1, Z[3]); }
    for (let i = 0; i < W / 26; i++) M.rect(Math.floor(q() * W), y + 1 + Math.floor(q() * (h - 2)), 3 + Math.floor(q() * 9), 1, q() < 0.3 ? (swit ? "c8" : "y1") : Z[3]);
    y += h;
  }
  M.rect(0, y, W, 1, Z[3]); M.rect(0, y + 1, W, 4, Z[2]); M.rect(0, y + 5, W, 1, "m0"); M.rect(0, y + 6, W, M.h - y - 6, Z[0]);
  for (let x = 14; x < W; x += 34) M.rect(x, y + 1, 1, 4, Z[0]);
}

// ---------------------------------------------------------------- plan na tablicy: te same miejsca biorą kreski (piksele) i tekst (HTML)
// szerokość napisu krojem markera w pikselach rysunku; zanim krój się wczyta (i w testach) ostrożny szacunek
let budMiarka = null;
const budSzer = (t, firet) => (budMiarka ? budMiarka.measureText(t).width / 100 * firet : [...String(t)].reduce((a, z) => a + (/[iljIŁł.,:;'!|\s]/.test(z) ? 0.36 : /[mwMW@—…]/.test(z) ? 0.8 : 0.6), 0) * firet);
// łamanie na najwyżej `ile` wierszy: słowo dłuższe niż wiersz łamie się po literach od miejsca, w którym stoi, a ostatni
// wiersz pokazuje tyle liter, ile się mieści, z wielokropkiem
function budLamanie(tekst, w, ile, firet) {
  const linie = [];                            // [wiersz, czy urwany w środku słowa]
  let l = "";
  for (const s of String(tekst).trim().split(/\s+/)) {
    const razem = l ? `${l} ${s}` : s;
    if (budSzer(razem, firet) <= w) { l = razem; continue; }
    if (budSzer(s, firet) <= w) { linie.push([l, false]); l = s; continue; }
    let r = l ? `${l} ` : "";
    for (const c of s) { if (r && budSzer(r + c, firet) > w) { linie.push([r.trimEnd(), !r.endsWith(" ")]); r = ""; } r += c; }
    l = r;
  }
  if (l) linie.push([l, false]);
  if (linie.length <= ile) return linie.map(([q]) => q);
  let ost = "";
  for (let k = ile - 1; k < linie.length && ost.length < 200; k++) ost += linie[k][0] + (linie[k][1] ? "" : " ");
  while (ost && budSzer(`${ost.trimEnd()}…`, firet) > w) ost = ost.slice(0, -1);
  return [...linie.slice(0, ile - 1).map(([q]) => q), `${ost.trimEnd()}…`];
}
// lista: [{ klucz, rodzaj, opis, tekst, stala }]; w, h = powierzchnia tablicy w pikselach rysunku; px = piksel rysunku w CSS
// (zapis ma co najmniej 15 pikseli CSS), dotyk = krzyżyk widać zawsze. Zwraca imię i gałęzie: ramka { x, y, w, h }, wiersze
// tekstu, `dx` (gdzie w ramce zaczyna się tekst), ikona [x, y] i kreska od imienia. `reszta` = ile się nie zmieściło.
const BUD_MARG = 7;
function budPlan(imie, lista, w, h, waski, { px = 2, dotyk = false } = {}) {
  const firet = Math.max(10.5, 15 / px), wiersz = Math.ceil(firet * 1.15), wys = Math.max(17, wiersz + 3), duzy = Math.max(14, 17 / px), kolory = { zajecie: "c4", firma: "n4", cel: "l1" }, krzyzyk = Math.ceil(18 / px);
  const stale = lista.filter((e) => e.stala), dodatki = lista.filter((e) => !e.stala), M = BUD_MARG, iw0 = waski ? w * 0.62 : w * 0.5;
  const napis = budLamanie(imie || "Ty", iw0, 1, duzy)[0], iw = Math.ceil(budSzer(napis, duzy)), ih = Math.ceil(duzy * 1.1);
  // wpis z podpisem i ikoną nad tekstem albo krótki dopisek z ikoną z lewej
  const duzyWpis = (e, x, y, sz, ile) => { const linie = budLamanie(e.tekst, sz, ile, firet); return { ...e, x, y, w: Math.ceil(Math.min(sz, Math.max(...linie.map((q) => budSzer(q, firet)), 19 + budSzer(e.opis || "", firet)))), h: wys + linie.length * wiersz, linie, dx: 0, wys, ikona: [x, y + ((wys - 17) >> 1)], kolor: kolory[e.rodzaj] || "c4" }; };
  const maly = (e, x, y, sz) => { const miejsce = sz - 19 - (dotyk ? krzyzyk : 0), linie = budLamanie(e.tekst, miejsce, 1, firet); return { ...e, x, y, w: Math.ceil(Math.min(sz, 19 + budSzer(linie[0], firet) + (dotyk ? krzyzyk : 0))), h: Math.max(15, wiersz), linie, dx: 19, wys: 0, ikona: [x, y + ((Math.max(15, wiersz) - 15) >> 1)], kolor: "c4", maly: true }; };
  if (waski) {                                 // telefon: imię u góry i ostatnia gałąź pod nim
    const e = lista[lista.length - 1], im = { napis, x: M + 9, y: 6, w: iw, h: ih, rx: (iw >> 1) + 9, ry: (ih >> 1) + 3, firet: duzy };
    const y = 6 + ih + 7, od = [im.x + iw + 11, 6 + (ih >> 1)];
    if (!e || h - y < wiersz) return { firet, wiersz, imie: im, wezly: [], reszta: lista.length };
    const ile = Math.min(3, Math.floor((h - y - wys - 2) / wiersz)), n = !e.stala || ile < 1 ? maly(e, M, y, w - 2 * M) : duzyWpis(e, M, y, w - 2 * M, ile);
    return { firet, wiersz, imie: im, wezly: [{ ...n, kreska: od[0] + 14 < w ? [...od, od[0] + 13, y - 2] : null }], reszta: lista.length - 1 };
  }
  const pol = (w >> 1) - M - 3, ry = (ih >> 1) + 6, cx = w >> 1, gorne = Math.max(2, Math.min(3, Math.floor((h * 0.45 - ry - 8 - M - wys) / wiersz)));
  const cy = Math.max(Math.round(h * 0.45), M + wys + Math.min(2, gorne) * wiersz + ry + 6), im = { napis, x: cx - (iw >> 1), y: cy - (ih >> 1), w: iw, h: ih, rx: (iw >> 1) + 13, ry, firet: duzy }, wezly = [];
  const dol = cy + ry + 8, podzial = Math.round(w * 0.46), jest = (r) => stale.find((e) => e.rodzaj === r), stopka = h - wiersz - 4;      // na dole miejsce na „Od czego zaczniemy”
  if (jest("zajecie")) { const n = duzyWpis(jest("zajecie"), M, M, pol, gorne); wezly.push({ ...n, kreska: [cx - im.rx * 0.6, cy - ry + 1, M + pol * 0.5, n.y + n.h + 2] }); }
  if (jest("firma")) { const n = duzyWpis(jest("firma"), w - M - pol, M, pol, gorne); wezly.push({ ...n, kreska: [cx + im.rx * 0.6, cy - ry + 1, w - M - pol * 0.55, n.y + n.h + 2] }); }
  if (jest("cel")) {
    // przy lewym dolnym rogu stoi Jarvo, więc niski wpis odsuwa się od jego głowy
    const ile = Math.max(1, Math.min(3, Math.floor((stopka - dol - wys) / wiersz))), nisko = dol + wys + Math.min(2, ile) * wiersz > h - 34, x = nisko ? 34 : M;
    const n = duzyWpis(jest("cel"), x, dol, podzial - x, ile);
    wezly.push({ ...n, kreska: [cx - im.rx * 0.6, cy + ry - 1, x + 22, dol - 3] });
  }
  // dopiski z opowieści: kolumna po prawej u dołu, a bez „celu” także po lewej
  const rz = Math.max(17, wiersz + 3), m = Math.max(1, Math.floor((stopka - dol) / rz)), kol = jest("cel") || dol + rz > h - 34 ? 1 : 2, ile = m * kol, jeden = ile === 1 && dodatki.length > 1, widac = jeden ? dodatki.slice(-1) : dodatki.length > ile ? dodatki.slice(1 - ile) : dodatki, px0 = podzial + 6;
  widac.forEach((e, i) => { const k = Math.floor(i / m), x = k === 0 ? px0 : M, y = dol + (i % m) * rz; wezly.push({ ...maly(e, x, y, (k === 0 ? w - M - px0 : podzial - M) - (jeden ? 32 : 0)), kreska: i % m === 0 ? [cx + (k ? -1 : 1) * im.rx * 0.55, cy + ry - 1, x + 7, y - 3] : null }); });
  const n = widac.length, resztaXY = jeden ? [w - M - 24, dol + 1] : [n < m ? px0 : M, dol + (n % m) * rz];
  return { firet, wiersz, imie: im, wezly, reszta: dodatki.length - n, resztaXY };
}
// rysunki markerem w polu 15 × 15: łamane [x, y, x, y…], rysowane kreska po kresce
const BUD_IKONY = {
  sklep: [[1, 6, 3, 1, 11, 1, 13, 6, 1, 6], [2, 6, 2, 13, 12, 13, 12, 6], [5, 13, 5, 9, 8, 9, 8, 13]],
  aparat: [[1, 4, 4, 4, 5, 2, 9, 2, 10, 4, 13, 4, 13, 12, 1, 12, 1, 4], [5, 7, 7, 6, 9, 7, 9, 9, 7, 10, 5, 9, 5, 7]],
  komputer: [[1, 2, 13, 2, 13, 10, 1, 10, 1, 2], [7, 10, 7, 13], [4, 13, 10, 13], [4, 5, 6, 6, 4, 7]],
  ksiazka: [[7, 3, 5, 2, 1, 2, 1, 11, 5, 11, 7, 12, 9, 11, 13, 11, 13, 2, 9, 2, 7, 3, 7, 12]],
  jedzenie: [[7, 13, 1, 3, 4, 1, 10, 1, 13, 3, 7, 13], [2, 4, 12, 4], [6, 6, 6, 7], [9, 6, 9, 7]],
  sport: [[7, 1, 11, 3, 13, 7, 11, 11, 7, 13, 3, 11, 1, 7, 3, 3, 7, 1], [7, 4, 10, 6, 9, 10, 5, 10, 4, 6, 7, 4]],
  muzyka: [[5, 11, 5, 2, 12, 1, 12, 9], [5, 11, 3, 12, 2, 11, 3, 10, 5, 10], [12, 9, 10, 10, 9, 9, 10, 8, 12, 8]],
  dom: [[1, 7, 7, 1, 13, 7], [3, 6, 3, 13, 11, 13, 11, 6], [6, 13, 6, 9, 8, 9, 8, 13]],
  auto: [[1, 10, 1, 7, 3, 6, 5, 3, 10, 3, 12, 6, 13, 7, 13, 10, 1, 10], [3, 11, 4, 12, 5, 11], [9, 11, 10, 12, 11, 11], [4, 6, 11, 6]],
  zdrowie: [[7, 12, 2, 7, 1, 4, 3, 2, 5, 2, 7, 4, 9, 2, 11, 2, 13, 4, 12, 7, 7, 12]],
  pieniadze: [[7, 1, 11, 3, 13, 7, 11, 11, 7, 13, 3, 11, 1, 7, 3, 3, 7, 1], [9, 5, 6, 4, 5, 6, 9, 8, 8, 10, 5, 9], [7, 3, 7, 11]],
  ludzie: [[5, 1, 7, 3, 5, 5, 3, 3, 5, 1], [1, 12, 2, 7, 5, 6, 8, 7, 9, 12], [10, 3, 12, 4, 10, 6], [10, 7, 12, 8, 13, 12]],
  nauka: [[1, 5, 7, 2, 13, 5, 7, 8, 1, 5], [4, 7, 4, 11, 7, 12, 10, 11, 10, 7], [13, 5, 13, 10]],
  czas: [[7, 1, 11, 3, 13, 7, 11, 11, 7, 13, 3, 11, 1, 7, 3, 3, 7, 1], [7, 3, 7, 7, 10, 9]],
  link: [[6, 4, 9, 1, 12, 2, 12, 5, 9, 8], [8, 10, 5, 13, 2, 12, 2, 9, 5, 6], [5, 9, 9, 5]],
  miejsce: [[7, 13, 3, 7, 3, 3, 7, 1, 11, 3, 11, 7, 7, 13], [6, 4, 8, 4, 8, 6, 6, 6, 6, 4]],
  narzedzie: [[2, 12, 8, 6], [8, 6, 8, 3, 10, 1], [8, 6, 11, 6, 13, 4], [3, 13, 9, 7]],
  kropka: [[6, 6, 8, 6, 8, 8, 6, 8, 6, 6], [7, 7, 7, 7]],
};
// łamana markerem: tylko pierwsza część długości `ile` (0..1)
function budKreskaMarkera(B, x, y, lamane, ile, c, g = 2) {
  const odc = lamane.flatMap((l) => l.slice(2).map((_, i) => i).filter((i) => i % 2 === 0).map((i) => [l[i], l[i + 1], l[i + 2], l[i + 3]])), dl = odc.map(([a, b, d, e]) => Math.hypot(d - a, e - b) + 1);
  let zost = dl.reduce((a, b) => a + b, 0) * ile;
  odc.forEach(([a, b, d, e], i) => { if (zost <= 0) return; const q = Math.min(1, zost / dl[i]); B.line(Math.round(x + a), Math.round(y + b), Math.round(x + a + (d - a) * q), Math.round(y + b + (e - b) * q), c, g); zost -= dl[i]; });
}
const budLukPunkty = ([x0, y0, x1, y1], wyg) => { const l = [], mx = (x0 + x1) / 2 + (y1 - y0) * wyg, my = (y0 + y1) / 2 - (x1 - x0) * wyg; for (let k = 0; k <= 12; k++) { const t = k / 12; l.push(x0 * (1 - t) ** 2 + 2 * mx * t * (1 - t) + x1 * t * t, y0 * (1 - t) ** 2 + 2 * my * t * (1 - t) + y1 * t * t); } return l; };
const budOwalPunkty = (cx, cy, rx, ry, od = -2.3, obrot = 6.7, kant = 1) => { const l = [], q = (v) => Math.sign(v) * Math.abs(v) ** kant; for (let k = 0; k <= 48; k++) { const a = od + k / 48 * obrot, r = 1 + (k / 48) * (kant < 1 ? 0.015 : 0.05); l.push(cx + q(Math.cos(a)) * rx * r, cy + q(Math.sin(a)) * ry * r); } return l; };

// ---------------------------------------------------------------- wieża zespołu: pole pokoju 48 × 40, w środku wnętrze 44 × 34
const BUD_POKOJ = { w: 48, h: 40 }, BUD_WNETRZE = { w: 44, h: 34 };
const BUD_NOC = [44, 48, 82];
const BUD_WNETRZA = new Map();

// samo wnętrze bez agenta, z pamięci: sześć ścian, lampa, coś na ścianie, biurko albo wspólny pokój
function budWnetrze(nr, agent) {
  const kl = `${nr}|${agent}`, bylo = BUD_WNETRZA.get(kl);
  if (bylo) return bylo;
  const { w, h } = BUD_WNETRZE, B = budPlansza(w, h), pod = h - 5, sc = (nr * 7 + (nr * nr >> 2)) % 6, los = budLos(nr * 97 + 5);
  const [lo, c, hi] = [["n1", "n2", "n3"], ["c1", "c2", "c3"], ["w3", "w2", "w1"], ["l0", "4C6B26", "l1"], ["332753", "v1", "5E4A92"], ["143E3C", "t1", "2C7A74"]][sc];
  B.rect(0, 0, w, pod, c);
  if (sc === 0) for (let y = 0; y < pod; y += 5) for (let x = -(y % 10); x < w; x += 10) { B.rect(x, y, 9, 4, los() < 0.4 ? hi : c); B.rect(x, y + 4, 10, 1, lo); B.rect(x + 9, y, 1, 4, lo); }
  else if (sc === 1 || sc === 4) for (let x = 0; x < w; x += sc === 1 ? 9 : 6) { B.rect(x, 0, 1, pod, lo); B.rect(x + 1, 0, sc === 1 ? 1 : 2, pod, hi); }
  else budTynk(B, 0, 0, w, pod, c, hi, lo, nr + 3, 26);
  if (sc !== 0) { B.rect(0, pod - 11, w, 1, hi); B.rect(0, pod - 10, w, 1, lo); }
  B.dith(0, 0, w, 7, lo, (i, j) => 0.8 - j / 7); B.rect(0, pod - 2, w, 1, hi); B.rect(0, pod - 1, w, 1, "m0");
  B.rect(0, pod, w, 5, "d2"); B.rect(0, pod, w, 1, "d4"); B.rect(0, pod + 2, w, 1, "d1"); B.rect(0, pod + 4, w, 1, "d1"); for (let x = nr * 5 % 13; x < w; x += 15) B.rect(x, pod, 1, 5, "d1");
  if (agent < 0) {                             // pokoje wspólne: serwerownia, kuchnia, archiwum
    const typ = (nr * 7 + (nr >> 2) * 2) % 3;
    if (typ === 0) for (const x of [2, 16, 30]) { budPlyta(B, x, 3, 12, pod - 2, ["m0", "m1", "m2", "m4", "m6"]); for (let y = 6; y < pod - 4; y += 4) { B.rect(x + 2, y, 8, 3, "m0"); B.rect(x + 3, y + 1, 3, 1, "m5"); } }
    else if (typ === 1) {
      budPlyta(B, 32, 6, 11, pod - 5, ["w4", "w3", "w2", "w1", "w0"]); B.rect(33, 13, 9, 1, "w4"); B.rect(34, 9, 1, 3, "m5"); B.rect(34, 15, 1, 5, "m5");
      budPlyta(B, 1, pod - 11, 31, 12, ["d1", "d2", "d3", "d4", "d5"]); B.rect(1, pod - 12, 31, 3, "m0"); B.rect(2, pod - 11, 29, 1, "w1"); for (const x of [10, 21]) B.rect(x, pod - 8, 1, 8, "d1");
      budPlyta(B, 5, pod - 23, 11, 12, ["m1", "m2", "m4", "m5", "m7"]); B.rect(8, pod - 17, 5, 4, "m0"); B.rect(9, pod - 15, 3, 2, "c4"); B.rect(7, pod - 21, 2, 1, "l3");
      B.rect(20, pod - 16, 5, 4, "m0"); B.rect(21, pod - 16, 3, 3, "c4"); B.rect(1, 5, 26, 2, "d4"); B.rect(1, 7, 26, 1, "m0"); [["c4", 4], ["w1", 9], ["l2", 14], ["n4", 19]].forEach(([k, x]) => { B.rect(x, 1, 4, 4, "m0"); B.rect(x + 1, 1, 2, 4, k); });
    } else for (const y of [2, 11, 20]) {
      B.rect(1, y, 42, 9, "m0"); B.rect(2, y, 40, 7, "d0"); B.rect(1, y + 7, 42, 2, "d3"); B.rect(1, y + 7, 42, 1, "d5");
      for (let x = 3; x < 40;) { const s = 2 + Math.floor(los() * 3), hh = 4 + Math.floor(los() * 3); if (los() < 0.85) { B.rect(x, y + 7 - hh, s, hh, ["c4", "n4", "l2", "w1", "y2", "m6", "c7", "v2"][Math.floor(los() * 8)]); B.rect(x, y + 7 - hh, 1, hh, "w0"); } x += s + 1; }
    }
  } else {
    // półka z książkami albo okno, plakat z ikoną zawodu
    if (nr % 3 === 0) { B.rect(25, 9, 17, 2, "m0"); B.rect(25, 9, 17, 1, "d5"); [["c4", 5], ["w1", 4], ["n4", 6], ["l2", 4], ["y2", 5]].forEach(([k, hh], i) => { B.rect(26 + i * 3, 9 - hh, 3, hh, "m0"); B.rect(26 + i * 3, 10 - hh, 2, hh - 1, k); }); }
    else if (nr % 3 === 1) { B.rect(28, 2, 12, 10, "m0"); B.rect(29, 3, 10, 8, "w1"); B.rect(30, 4, 8, 6, "n1"); B.rect(30, 8, 8, 2, "c2"); B.rect(31, 7, 2, 3, "m0"); B.rect(35, 6, 2, 4, "m0"); B.dot(36, 7, "y3"); B.rect(34, 3, 1, 8, "w1"); }
    else { B.rect(28, 2, 11, 11, "m0"); B.rect(29, 3, 9, 9, "l3"); B.rect(29, 11, 9, 1, "l2"); }
    if (nr % 3 !== 1) BUD_OBRAZKI[agent % BUD_OBRAZKI.length].split("/").forEach((r, j) => [...r].forEach((k, i) => k === "#" && (nr % 3 === 2) && B.dot(31 + i, 5 + j, "m0")));
    if (nr % 4 === 2) { B.rect(1, pod - 7, 6, 7, "m0"); B.rect(2, pod - 6, 4, 6, "w2"); B.rect(2, pod - 6, 1, 6, "w0"); budLisc(B, 4, pod - 7, -2.2, 8, 2, BUD_ZIELEN); budLisc(B, 4, pod - 7, -1.2, 9, 2, BUD_ZIELEN); }
  }
  // lampa i jej światło
  B.swiec(4, 0, 36, 26, "y1", (i, j) => 0.75 - Math.hypot((i - 21) / 24, j / 26));
  B.rect(21, 0, 1, 1, "m0"); B.rect(18, 0, 7, 3, "m0"); B.rect(19, 1, 5, 1, "c4"); B.rect(18, 2, 7, 1, "y3");
  B.klatki = new Map();
  BUD_WNETRZA.set(kl, B);
  return B;
}
function budPokoj(B, x, y, nr, agent, jasno, t, ruch) {
  const S = budWnetrze(nr, agent), wspolny = agent < 0, serwery = wspolny && (nr * 7 + (nr >> 2) * 2) % 3 === 0;
  // klatka pokoju: kiwnięcie, mrugnięcie i wiersz na ekranie (albo diody); jest ich niewiele, więc każda liczy się raz
  const sk = ruch && jasno && !wspolny && Math.sin(t / 260 + nr * 2) > 0.2, spi = !jasno || (ruch && (t / 130 + nr * 11 | 0) % 29 === 0), wiersz = ruch && jasno ? (t / 180 | 0) % 7 : 0, diody = ruch && serwery && jasno ? (t / 200 | 0) % 5 : 0;
  const kl = wspolny ? `${jasno}${diody}` : `${jasno}${sk}${spi}${wiersz}`;
  let K = S.klatki.get(kl);
  if (!K) S.klatki.set(kl, K = budPokojKlatka(S, nr, agent, jasno, sk, spi, wiersz, serwery ? diody : -1, ruch));
  B.kafel(K, x, y);
}
function budPokojKlatka(S, nr, agent, jasno, sk, spi, wiersz, diody, ruch) {
  const { w, h } = BUD_WNETRZE, B = budPlansza(w, h), pod = h - 5, moc = jasno ? null : BUD_NOC;
  B.wklej(S, 0, 0, { moc });
  if (agent < 0) {
    if (jasno && diody >= 0) for (const q of [2, 16, 30]) for (let j = 0; j < 5; j++) if ((diody + j * 3 + q) % 5 < 4) B.dot(q + 8, 7 + j * 4, (j + q) % 4 ? "l3" : "c5");
    return B;
  }
  const blat = pod - 8, k = (c) => (moc ? budRazy(budK(c), moc) : budK(c));
  budAgent(B, 7, blat, agent, { jasno, dy: jasno ? (sk ? 1 : 0) : 3, oczy: !spi });
  // biurko z monitorem i rzecz od zawodu
  B.rect(1, blat, 41, 5, k("m0")); B.rect(2, blat + 1, 39, 1, k("d5")); B.rect(2, blat + 2, 39, 2, k("d3"));
  for (const q of [3, 36]) { B.rect(q, blat + 5, 4, 6, k("m0")); B.rect(q + 1, blat + 4, 2, 6, k("d2")); }
  B.rect(26, blat - 11, 14, 10, k("m0")); B.rect(27, blat - 10, 12, 8, k(jasno ? "n1" : "m1")); B.rect(31, blat - 1, 4, 1, k("m5"));
  if (jasno) for (let j = 0; j < 3; j++) B.rect(28, blat - 9 + j * 2, ruch ? 3 + (wiersz + j * 3 + nr) % 7 : 7, 1, ["l3", "n5", "c6"][j]); else B.dot(38, blat - 3, "c4");
  if (jasno) { B.rect(9, blat - 1 + (sk ? 0 : 1), 3, 2, "w0"); B.rect(19, blat - 1 + (sk ? 1 : 0), 3, 2, "w0"); }
  budPrzybor(B, 21, blat - 5, agent, k);
  return B;
}

// mury wieży bez wnętrz: cegła, ramy okien, stropy, szyb i gzyms; plansza zaczyna się 6 px w lewo i 14 px nad pokojami
function budMury({ x, w, h, szyb, pokoje }, swit) {
  const B = budPlansza(w + 12, h + 16), [fuga, c0, c1, c2] = swit ? ["6E1E28", "A83A44", "BC4A52", "D8707A"] : ["2C0C1A", "571528", "6E1C32", "8E2E44"], q = budLos(23), dol = h + 14;
  B.rect(5, 12, w + 2, h + 4, "m0"); B.rect(6, 13, w, h + 3, fuga);
  for (let y = 13, r = 0; y < h + 16; y += 6, r++) for (let i = -(r % 2) * 7; i < w; i += 14) { const v = q(), a = Math.max(0, i), b = Math.min(w, i + 13); B.rect(6 + a, y, b - a, 5, v < 0.14 ? c2 : v < 0.5 ? c1 : c0); if (v < 0.5) B.rect(6 + a, y, b - a, 1, c2); }
  B.cien(w - 1, 13, 7, h + 3); B.rect(6, 13, 1, h, c2);
  for (let y = dol - BUD_POKOJ.h; y >= 14; y -= BUD_POKOJ.h) { B.rect(5, y - 2, w + 2, 4, "m0"); B.rect(6, y - 1, w, 2, swit ? "D8A890" : "m5"); B.rect(6, y - 1, w, 1, swit ? "c8" : "m7"); }
  for (const [px, py] of pokoje) {              // rama okna na całą szerokość pokoju
    const X = px - x + 6, Y = dol - py + 3;
    B.rect(X - 3, Y - 3, 50, 40, "m0"); B.rect(X - 2, Y - 2, 48, 38, swit ? "w3" : "m5"); B.rect(X - 2, Y - 2, 48, 1, swit ? "w0" : "m7"); B.rect(X - 2, Y - 2, 1, 38, swit ? "w0" : "m7"); B.rect(X - 1, Y - 1, 46, 36, "m0");
  }
  const s = szyb - x + 6; B.rect(s, 14, 16, h, "m0"); B.rect(s + 1, 14, 14, h, "m1"); for (const a of [3, 12]) { B.rect(s + a, 14, 1, h, "m4"); } for (let y = 18; y < h + 14; y += 8) B.rect(s + 1, y, 14, 1, "m2");
  // gzyms i dach
  B.rect(0, 2, w + 12, 11, "m0"); B.rect(1, 3, w + 10, 9, swit ? "C98A74" : "m5"); B.rect(1, 3, w + 10, 2, swit ? "c8" : "m7"); B.rect(1, 10, w + 10, 2, swit ? "8A5A5C" : "m3");
  for (let i = 5; i < w + 6; i += 8) { B.rect(i, 7, 4, 3, swit ? "8A5A5C" : "m3"); B.rect(i, 7, 4, 1, "m0"); }
  return B;
}

// ---------------------------------------------------------------- scena
const BUD_PIETRA = { witaj: 0, imie: 0, zajecie: 1, firma: 1, cel: 1, historia: 1, pokaz: 2, mozg: 3 };

// zapalanie światła, ms od kliknięcia: poza od której chwili, przeskok dźwigni, mignięcia i zapłon lamp, szyld, dłoń z powrotem
// w kieszeni. `jasno` = pada pierwsza kwestia, `koniec` = wchodzi pytanie o imię
const BUD_ZAPAL = {
  pozy: [[0, "kieszenie"], [110, "wyjmuje"], [190, "lokiec"], [270, "unosi"], [350, "wskazuje"], [460, "wciska"], [1180, "wskazuje"], [1270, "unosi"], [1360, "lokiec"], [1450, "wyjmuje"], [1540, "kieszenie"]],
  pstryk: 460, migi: [[528, 624, 0.7], [672, 768, 0.85]], jasno: 864, druga: [[1056, 1104, 0.7]], druga_od: 1152, szyld: 1392, usmiech: 1500, koniec: 1880, kurz: 6500,
};

function budScena(plotno, dom, naUklad, naPrzejscie = () => {}, naSwiatlo = () => {}) {
  const ctx = plotno.getContext("2d"), bezRuchu = window.matchMedia("(prefers-reduced-motion: reduce)");
  const S = { krok: "witaj", imie: "", lampki: 0, prad: 0, final: false, mowi: false, agenci: 9, patrz: null, pokaz: null, nazwa: "", tablica: null, zapala: false };
  let P = 2, W = 0, H = 0, cx0 = 0, gy = 0, szeroko = false, buf = null, obraz = null, pietra = null, wieza = null, swiatlo = null;
  let poz = 0, z = 0, ku = 0, jazda = -1e9, finalOd = 0, zapalOd = null, zyje = true, raf = 0, ostatni = 0, zajety = 0, mrugnij = 1500, hop = -1e9, macha = -1e9, przypina = -1e9;
  let lampy = [], zrodla = [], szyldY = 0, szyldWisi = false, powiedziano = 2, rysowane = 0, blaskSzyldu = {};      // hol: lampy, ich bieżące światło [moc, zasięg] i szyld (na telefonie wisi przed drzwiami)
  let okoX = 0, okoY = 0, jasnosc = 0, szyld = 0, lampkiTeraz = 0, pradTeraz = 0, klucz = "";
  let sale = null, biuro = null, plansze = [];                // pokoje pokazu: miejsce na ekranie i ostatnio narysowane plansze
  const rob = { x: 0, y: 0, ox: 0, oy: 0, dx: 0, dy: 0, od: -1e9, ms: 1 };      // Jarvo: gdzie stoi (y < 0 = na windzie przy górnych pokojach)
  // przejście holu w biuro: wejscie = kiedy ruszyło (albo null); zanik = poprzedni kadr, który rozpływa się w kratkę
  let wejscie = null, zanik = null, drugi = null;
  const A = BUD_POSTAC;
  const narysowane = new Map(), starte = [];    // co wisi na tablicy i smugi po gąbce
  const spisane = new Map();                    // klucz zapisu na tablicy → { od, tekst }
  const iskry = [];
  const ptr = { x: 0, y: 0, t: -1e9 };
  const ruch = () => !bezRuchu.matches;
  const gladko = (t) => (t < 0 ? 0 : t > 1 ? 1 : t * t * (3 - 2 * t));
  const iskra = (x, y, n, kol, moc = 60) => { if (ruch()) for (let i = 0; i < n && iskry.length < 260; i++) { const a = Math.random() * 6.283, v = 18 + Math.random() * moc; iskry.push({ x, y, vx: Math.cos(a) * v, vy: Math.sin(a) * v - 38, t: 0.5 + Math.random() * 0.8, c: budK(kol[i % kol.length]) }); } };

  // tło piętra liczy się przy pierwszym użyciu, a następne po cichu w wolnej klatce; [hol, biuro, pokoje, ulica nocą, ulica o świcie]
  const RYSUJ_PIETRO = [() => budHol(W, H, cx0, szeroko), () => budPracownia(W, H, cx0, szeroko), () => budPokazPietro(W, H, sale), () => budUlica(W, H, cx0, szeroko, false), () => budUlica(W, H, cx0, szeroko, true)];
  const pietro = (n) => pietra[n] || (pietra[n] = RYSUJ_PIETRO[n]());
  const mury = (n) => wieza.mury[n] || (wieza.mury[n] = budMury(wieza, n === 1));
  function zmierz() {
    const r = dom.getBoundingClientRect(), dpr = window.devicePixelRatio || 1, vw = r.width, vh = r.height;
    if (vw < 2 || vh < 2) { W = 0; klucz = ""; return; }
    const ekran = dom.closest(".j-poz-ekran"), cale = ekran ? ekran.clientHeight : vh;
    const jedenPokoj = vw < 560 && S.krok === "pokaz", k0 = [vw, vh, dpr, cale, jedenPokoj].join();
    if (k0 === klucz) return;
    klucz = k0;
    szeroko = vw >= 1024;
    // telefon w pokazie: Jarvo i jeden pokój na całą szerokość; reszta kroków ma stałą szerokość rysunku
    const k = jedenPokoj ? Math.max(1, Math.floor(Math.min(vw / 205, vh / 152) * dpr)) : Math.max(1, Math.min(Math.round((szeroko ? vw / 617 : vw < 560 ? vw / 250 : vw / 320) * dpr), szeroko ? Math.round(vh / 340 * dpr) : Math.floor(vh / 143 * dpr)));
    P = k / dpr;
    W = Math.ceil(vw / P); H = Math.ceil(vh / P); gy = H - BUD_PODLOGA;
    cx0 = Math.round(szeroko ? W * 0.7 : Math.min(W / 2, W / 2));
    plotno.width = W; plotno.height = H; plotno.style.width = `${W * P}px`; plotno.style.height = `${H * P}px`;
    obraz = ctx.createImageData(W, H);
    buf = budPlansza(W, H, new Uint32Array(obraz.data.buffer));
    sale = budSaleUklad(W, H, szeroko);
    plansze = [];
    pietra = [null, null, null, null, null];
    swiatlo = { cel: [], nr: 0, pas: 3, d: new Uint32Array(W * H), nowe: null, pola: null, suma: null };
    lampy = budHolLampy(gy, cx0, szeroko); szyldY = Math.max(gy - 183, 9); szyldWisi = gy - 183 < 14;
    zrodla = lampySwieca(performance.now()); jasnosc = Math.min(1, zrodla[0][0]);
    // wieża: tyle pięter, ile mieści cały ekran (na telefonie finał rośnie z paska na cały ekran)
    biuro = budBiuroUklad(W, H, cx0, szeroko); drugi = null;
    const pelna = Math.ceil((szeroko ? vh : Math.max(vh, cale - 270)) / P);
    const kol = szeroko ? 3 : 2, n = Math.max(3, Math.min(szeroko ? 7 : 8, Math.floor((pelna - BUD_PODLOGA - 92) / BUD_POKOJ.h)));
    const w = kol * BUD_POKOJ.w + 28, x = Math.min(cx0 + (szeroko ? 14 : 2), W - w - (szeroko ? 8 : 3));
    const pokoje = [];
    for (let j = 0; j < n; j++) for (let i = 0; i < kol; i++) pokoje.push([x + 8 + i * BUD_POKOJ.w + (i >= kol - 1 ? 16 : 0), (j + 1) * BUD_POKOJ.h, pokoje.length]);
    // agenci od dołu, co któryś pokój wspólny
    const ile = Math.min(S.agenci, pokoje.length), wolne = pokoje.length - ile, co = wolne > 0 ? pokoje.length / wolne : Infinity;
    let a = 0, nast = co / 2;
    pokoje.forEach((p, i) => { if (i >= nast && pokoje.length - i > ile - a) { p.push(-1); nast += co; } else p.push(a < ile ? a++ : -1); });
    wieza = { x, w, n, szyb: x + 6 + (kol - 1) * BUD_POKOJ.w, h: n * BUD_POKOJ.h, pokoje };
    wieza.mury = [null, null];
    ustawRobota(-1e9);
    // dymek stoi nad głową Jarva: od końca kolumny z pytaniem do pierwszej rzeczy po prawej, ogonek wypada nad jego głową
    const wBiurze = BUD_PIETRA[S.krok] === 1, nadGlowa = wBiurze ? (biuro.tab.x - 36) * P : (cx0 - 59) * P, dymX = S.krok === "imie" || S.krok === "mozg" ? Math.max(vw * 0.47 + 18, nadGlowa - 130) : vw * 0.47 + 18;
    const dymR = S.krok === "imie" ? cx0 + 12 : S.krok === "mozg" ? cx0 + 8 : biuro.tab.x - 10;
    naUklad({ dym: { x: dymX, w: dymR * P - dymX, ogon: nadGlowa - 4 - dymX, d: vh - gy * P + (A.h + (wBiurze ? -8 : 9)) * P }, px: P, tab: biuro.tab, waski: !szeroko, p: P * 9 / 7, os: cx0 * P, grunt: vh - (gy * P), szeroko, sale: sale.x * P, tresc: szeroko ? (sale.robot - 9) * P - 20 : vw, siatka: sale.siatka, kx: sale.kx * P, ky: sale.ky * P });
  }

  // miejsce Jarva: na środku sceny, a w pokazie przy pokoju, o którym mówi (górny rząd = winda na wysokości tego rzędu)
  function ustawRobota(t, ms = 460) {
    const wPokazie = S.krok === "pokaz", rzad = wPokazie && S.pokaz ? sale.miejsce(S.pokaz.nr)[1] : 0;
    const dx = wPokazie ? sale.robot : BUD_PIETRA[S.krok] === 1 ? biuro.jarvo - 36 : cx0 - 95, dy = wPokazie ? rzad - sale.dol : 0;
    if (dx === rob.dx && dy === rob.dy && t > 0) return;
    Object.assign(rob, { ox: rob.x, oy: rob.y, dx, dy, od: t, ms });
    if (t < 0 || !ruch()) { rob.x = rob.ox = dx; rob.y = rob.oy = dy; }
  }

  // światło w holu: każda lampa i szyld to osobne źródło [moc, zasięg]. Zasięg rośnie od lampy, a jasność ma 8 poziomów
  // (kolor × mnożnik) z wąskim pasem kratki na granicy. Rozkład źródeł liczy się raz na rozmiar i znika po zapaleniu. Miasto za
  // oknem świeci samo.
  const POZIOMY = [[34, 38, 66], [62, 68, 100], [96, 102, 134], [132, 138, 164], [172, 176, 190], [212, 212, 214], [254, 248, 240, 6, 6, 6], [276, 264, 242, 17, 16, 13]];
  const ODCIENIE = Uint8ClampedArray.from(POZIOMY.flatMap(([r, g, b, ...dodaj]) => [r, g, b].flatMap((m, k) => Array.from({ length: 256 }, (_, v) => (v * m >> 8) + (dodaj[k] || 0)))));      // poziom → kanał → wartość
  const przyciemnij = (c, p) => budRazy(c, POZIOMY[p]);
  const MIEKKO = 64, ZASIEG = 30000;           // na ilu pikselach światło dochodzi do pełnej mocy; ZASIEG = cała scena
  function rozkladSwiatla() {                  // L = siła światła w pikselu × 1024, D = odległość od źródła
    const zr = [...lampy.map(([x, y, moc], i) => [x, y, moc, i ? 0.25 : szeroko ? 0.55 : 0.8]), [cx0 + 59, szyldY + 11, 0.55, 0.2]];
    return zr.map(([lx, ly, moc, tlo]) => {
      const L = new Int16Array(W * H), D = new Int16Array(W * H);
      for (let y = 0, i = 0; y < H; y++) {
        const dy = y - ly, dy2 = dy * dy * 1.44, szer = 22 + Math.max(0, dy) * 0.55, stozek = dy > -3 ? moc * (1 - Math.max(0, dy) / 520) : 0, baza = tlo * (0.3 + 0.1 * y / H);
        for (let x = 0; x < W; x++, i++) {
          const dx = x - lx, d = Math.sqrt(dx * dx + dy2), q = 1 - Math.abs(dx) / szer, r = 1 - d / 300;
          L[i] = (baza + (q > 0 ? stozek * Math.min(0.56, q * 1.7) : 0) + (r > 0 ? moc * r * 0.36 : 0)) * 1024; D[i] = d;
        }
      }
      return { L, D };
    });
  }
  const SWIATLO_MS = 48;                       // światło zmienia się skokami, co trzy klatki
  const odZapalenia = (t) => (zapalOd === null ? -1 : ruch() ? t - zapalOd : 1e9);
  // stan źródeł w chwili t: ciemno, mignięcia, zapłon z krótkim nadmiarem blasku i zasięg, który biegnie po ścianie
  function lampySwieca(t) {
    const e = Math.floor(odZapalenia(t) / SWIATLO_MS) * SWIATLO_MS, Z = BUD_ZAPAL, krokami = (v) => Math.ceil(v * 4) / 4;
    const lampa = (migi, od) => {
      const m = migi.find(([a, b]) => e >= a && e < b);
      if (m) return [m[2], 150];
      if (e < od) return [0, 0];
      const q = Math.min(1.1, (e - od + SWIATLO_MS) / 480);
      return q > 1 ? [1 + krokami(Math.max(0, 1 - (e - od - 480) / 300)) * 0.24, ZASIEG] : [1.24, 90 + Math.round(q ** 1.3 * (Math.max(cx0, W - cx0) + H))];
    };
    return [lampa(Z.migi, Z.jasno), ...(szeroko ? [lampa(Z.druga, Z.druga_od)] : []), lampa([], Z.szyld)];
  }
  const SWIECI = [1, ZASIEG];
  // ile światła pierwszej lampy (0..1) dochodzi do punktu
  const doszlo = (x, y) => { const [m, z] = zrodla[0], [lx, ly] = lampy[0]; return m ? Math.min(1, m) * Math.max(0, Math.min(1, (z - Math.hypot(x - lx, (y - ly) * 1.2)) / MIEKKO)) : 0; };
  const PROGI = Int32Array.from(BUD_BAYER, (v) => ((v - 0.5) * 0.4 + 0.5) * 1024);
  // piksele tła w rzędach y0..y1 × jasność z sumy źródeł; same liczby całkowite i tabela, bo w czasie zapalania idzie to na okrągło
  function przelicz(cel, src, d, suma, pola, y0, y1) {
    const i0 = y0 * W, i1 = y1 * W;
    suma.fill(0, i0, i1);
    cel.forEach(([m, z], n) => {
      const { L, D } = pola[n], f = Math.round(m * 64);
      if (!f) return;
      if (z >= ZASIEG) for (let i = i0; i < i1; i++) suma[i] += L[i] * f * MIEKKO;
      else for (let i = i0; i < i1; i++) { const q = z - D[i]; if (q > 0) suma[i] += L[i] * f * (q < MIEKKO ? q : MIEKKO); }
    });
    for (let y = y0; y < y1; y++) for (let x = 0, i = y * W, by = (y & 3) * 4; x < W; x++, i++) {
      const l = (suma[i] >> 12) * 7, k = l >> 10, p = (k > 6 ? 7 : l - (k << 10) > PROGI[by + (x & 3)] ? k + 1 : k) * 768, c = src[i];      // 12 bitów = moc × 64 i MIEKKO
      d[i] = 0xff000000 | ODCIENIE[p + 512 + (c >>> 16 & 255)] << 16 | ODCIENIE[p + 256 + (c >>> 8 & 255)] << 8 | ODCIENIE[p + (c & 255)];
    }
  }
  // nowy stan świateł wchodzi od razu albo, gdy Jarvo je zapala, liczy się po jednej trzeciej na klatkę w drugim buforze i wchodzi
  // cały naraz: `zrodla` i `jasnosc` to zawsze to, co widać na ścianie
  function oswietl(cel, ile = 3) {
    const o = swiatlo;
    if (o.pas === 3) {
      if (o.cel.join("|") === cel.join("|")) return;
      o.cel = cel; o.pas = 0;
      if (!o.pola) { o.pola = rozkladSwiatla(); o.suma = new Int32Array(W * H); o.nowe = new Uint32Array(W * H); }
    }
    for (; ile > 0 && o.pas < 3; ile--, o.pas++) przelicz(o.cel, pietro(0).d, o.nowe, o.suma, o.pola, Math.round(H * o.pas / 3), Math.round(H * (o.pas + 1) / 3));
    if (o.pas < 3) return;
    pietro(0).okno(o.nowe);
    [o.d, o.nowe] = [o.nowe, o.d];
    zrodla = o.cel; jasnosc = Math.min(1, zrodla[0][0]); o.nr++;
    if (zrodla.every(([m, z]) => m === 1 && z === ZASIEG)) o.pola = o.suma = o.nowe = null;
  }
  // dźwignia włącznika: 0 = w górze (ciemno), 1 = na dole; palec Jarva kończy się na lewym brzegu gałki
  const dzwignia = (t) => { const e = odZapalenia(t) - BUD_ZAPAL.pstryk; return e < 0 ? 0 : e < 40 ? 0.5 : 1; };
  function rysujDzwignie(q) {
    const x = cx0 - 11, y = gy - 67 + Math.round(q * 7), l = doszlo(cx0 - 9, gy - 62), k = (c) => (l > 0.7 ? budK(c) : przyciemnij(budK(c), l > 0.35 ? 4 : 3));
    buf.rect(x + 2, Math.min(y + 3, gy - 60), 3, Math.abs(gy - 60 - y - 3) + 3, k("m7")); buf.rect(x + 4, Math.min(y + 3, gy - 60), 1, Math.abs(gy - 60 - y - 3) + 3, k("m4"));
    buf.rect(x, y, 7, 7, k("m0")); buf.rect(x + 1, y + 1, 5, 5, k("c4")); buf.rect(x + 1, y + 1, 5, 1, k("c6")); buf.dot(x + 1, y + 1, k("w0")); buf.dot(x + 2, y + 1, k("c7")); buf.rect(x + 1, y + 5, 5, 1, k("c2")); buf.rect(x + 5, y + 2, 1, 3, k("c3"));
  }
  // lampka pod dźwignią: po ciemku pulsuje w czterech stopniach, po przeskoku świeci stale
  function rysujLampke(t) {
    const e = odZapalenia(t), n = e >= BUD_ZAPAL.pstryk ? 3 : ruch() ? Math.round((0.5 - 0.5 * Math.cos(t / 420)) * 3) : 2, x = cx0 - 11, y = gy - 48;
    buf.rect(x - 1, y - 1, 8, 4, "m0"); buf.rect(x, y, 6, 2, ["l1", "l2", "l3", "l4"][n]);
    if (jasnosc < 0.5 && n) buf.blask(x + 3, y + 1, 15, 0.3 + n * 0.18, "l2");
  }
  // iskierka na styku, blask żarówek przy zapłonie i kurz, który pływa w stożkach
  function rysujZaplon(t) {
    const e = odZapalenia(t), Z = BUD_ZAPAL;
    if (e < 0 || e > Z.kurz || !ruch()) return;
    lampy.forEach(([lx, ly], i) => { const [m] = zrodla[i], po = Math.floor((e - (i ? Z.druga_od : Z.jasno) - 500) / 140); if (m > 0 && po < 6) buf.blask(lx, ly - 4, 34, po > 0 ? 0.9 - po * 0.14 : m > 1 ? 0.9 : 0.7 * m, "y3"); });
    const ile = Math.round(26 * Math.min(1, (e - Z.jasno) / 300, (Z.kurz - e) / 2500));
    lampy.forEach(([lx, ly], n) => {
      if (n && e < Z.druga_od + 200) return;
      for (let i = 0; i < ile; i++) {
        const a = (i * 0.618 + n * 0.31) % 1, h = gy - ly - 14, dy = 6 + (i * 0.377 * h + t * (0.006 + a * 0.008)) % h, x = Math.round(lx + (a * 2 - 1) * (15 + dy * 0.5) + Math.sin(t / 900 + i * 2.1) * 4), y = Math.round(ly + dy), s = 2 + (i + (t / 400 | 0)) % 4;
        if (x >= 0 && x < W && y >= 0 && y < H) buf.d[y * W + x] = budDodaj(buf.d[y * W + x], BUD_K.y3, s);
      }
    });
  }
  function rysujIskre(t) {
    const e = odZapalenia(t) - BUD_ZAPAL.pstryk, x = cx0 - 3, y = gy - 58;
    if (e < 0 || e > 130 || !ruch()) return;
    const r = e < 45 ? 3 : e < 90 ? 5 : 7;
    if (e < 90) buf.blask(x - 4, y, 20, 0.9, "y2");
    for (const [a, b] of [[1, 0], [0.7, 0.7], [0.7, -0.7], [0, 1], [0, -1], [-0.7, -0.7]]) { const p = Math.round(x + a * r), q = Math.round(y + b * r); buf.rect(p, q, 2, 2, e < 90 ? "w0" : "y3"); if (e < 90) buf.dot(Math.round(x + a * (r - 2)), Math.round(y + b * (r - 2)), "y3"); }
  }

  // Jarvo: warstwy z atlasu (sylwetka w pozie, głowa, oczy) prosto do bufora sceny. Rusza się w 10 klatkach na sekundę:
  // oddycha, kiwa anteną, przy zmianie pozy lekko przysiada. Oczy i antena świecą same, także w ciemnym holu.
  const TALIA = Math.round(A.h * 0.64);
  let taktRobota = -1, taktUst = -1e9, poza = "luz", pozaOd = -1e9, antena = 0, podskok = 0, oddech = 0, pochyl = 0, ustaRys = [0, 0, 0, 0, 0], glosno = 0;
  function pozaTeraz(t) {
    const f = S.final ? t - finalOd : -1, kiw = ruch() && (t / 260 | 0) % 2;
    if (f >= 0) return f < 700 ? "trzyma" : f > 2100 && (f < 5600 || !ruch()) ? "radosc" : f < 2100 ? "luz" : "biodro";
    const e = odZapalenia(t);
    if (ruch() && e >= 0 && e < BUD_ZAPAL.usmiech + 60) return BUD_ZAPAL.pozy.findLast(([od]) => e >= od)[1];
    if (t >= przypina && t - przypina < PISZE_MS && Math.round(poz) === 1) return (t / 150 | 0) % 2 ? "macha" : "macha2";
    if (t - macha < 1500) return kiw ? "macha" : "macha2";
    if (S.krok === "pokaz" && S.pokaz) { const q = postep(S.pokaz.nr, t); return q > 0.02 && q < 0.93 ? "wskazuje" : "luz"; }
    return S.krok === "mozg" && poz > 2.6 ? "trzyma" : ku === 0 ? "kieszenie" : "luz";
  }
  const srodekJarva = () => Math.round(rob.x) + 36;
  // chód z pikseli sylwetki: każda noga (na lewo i na prawo od KROK) pochyla się od biodra, a stopa w przodzie się unosi
  const KROK = 45, CHOD_MS = 105;
  function nogi(warstwa, faza, o) {
    for (const [a, b, f] of [[0, KROK, faza], [KROK, A.w, faza + 2]]) {
      const wych = [0, 5, 0, -5][f % 4], unies = f % 4 === 0 ? 4 : f % 4 === 1 ? 1 : 0;
      for (let y = TALIA; y < A.h; y++) { const u = (y - TALIA) / (A.h - TALIA); if (unies && y > TALIA + 12 && y < TALIA + 12 + unies) continue; warstwa(poza, y, 1, Math.round(wych * u), y > TALIA + 12 ? -unies : 0, { ...o, kolumny: [a, b] }); }
    }
  }
  // `ch` (przejście przez drzwi): { x: środek, y: ile nad linią podłogi, poza, faza: klatka chodu albo -1, tnij }
  function robot(t0, ch = null) {
    if (!BUD_ATLAS.postac) return;
    const e = ch ? -1 : odZapalenia(t0), zapala = ruch() && e >= 0 && e < BUD_ZAPAL.koniec;      // zapalanie światła idzie w pełnym tempie
    const t = ruch() && !zapala ? Math.floor(t0 / 100) * 100 : t0, f = S.final ? t - finalOd : -1;
    if (t !== taktRobota) {
      const przed = podskok, teraz = ch ? ch.poza : pozaTeraz(t);
      taktRobota = t;
      if (teraz !== poza) { if (!zapala && teraz.slice(0, 5) !== poza.slice(0, 5)) pozaOd = t; poza = teraz; }
      if (ch) pozaOd = -1e9;
      const skacze = f > 2100 && f < 5600 && ruch() ? Math.abs(Math.sin((f - 2100) / 260)) * 5 : 0;
      podskok = Math.round(t - hop < 460 ? Math.sin((t - hop) / 460 * Math.PI) * 13 : skacze);
      oddech = !ruch() ? 0 : t - pozaOd < 100 ? 2 : zapala ? (e > BUD_ZAPAL.pstryk - 40 && e < BUD_ZAPAL.jasno ? 1 : 0) : Math.sin(t / 620) > 0.35 ? 1 : 0;
      pochyl = !zapala || poza !== "wciska" && poza !== "wskazuje" ? 0 : poza === "wciska" && e < BUD_ZAPAL.jasno ? 2 : 1;
      antena = !ruch() ? 0 : podskok !== przed ? Math.sign(przed - podskok) : (t / 100 | 0) % 37 < 2 ? 1 : (t / 100 | 0) % 37 < 4 ? -1 : 0;
    }
    // usta co 40 ms, żeby szły równo z dźwiękiem, a nie z klatką postaci
    if (t0 - taktUst >= 40) {
      taktUst = t0;
      if (S.mowi && S.widmo) { const w = S.widmo(3).map((v) => Math.max(1, Math.round(v * 7))); ustaRys = [w[2], w[1], w[0], w[1], w[2]]; glosno = Math.max(...ustaRys); } else glosno = 0;
    }
    if (ch) { podskok = ch.faza >= 0 && ch.faza % 2 === 0 ? 1 : 0; poza = ch.poza; }
    const stoi = gy + Math.round(ch ? ch.y : rob.y), X = (ch ? Math.round(ch.x) : srodekJarva()) - A.srodek, Y = stoi - podskok - A.h, gx = Math.round(okoX / 3) + pochyl, tnij = ch ? ch.tnij : null;
    const warstwa = (co, y, h, dx, dy, o) => { const n = A.klatki.indexOf(co); buf.klocek(BUD_ATLAS.postac, (n % A.kolumny) * A.w, (n / A.kolumny | 0) * A.h + y, A.w, h, X + dx, Y + y + dy, { tnij, ...o }); };
    const wKolumnach = (co, y, h, dx, dy, { kolumny: [a, b], ...o }) => { const n = A.klatki.indexOf(co); buf.klocek(BUD_ATLAS.postac, (n % A.kolumny) * A.w + a, (n / A.kolumny | 0) * A.h + y, b - a, h, X + a + dx, Y + y + dy, { tnij, ...o }); };
    // cień na podłodze i, gdy za plecami jest ściana, na ścianie
    if (!tnij) buf.cienPod(X + A.srodek + 4, stoi + 1, 27 - (podskok >> 1), 4, poz > 0.5 && poz < 1.5 ? BUD_CIEN_JASNY : BUD_CIEN);
    // po ciemku: ciemna sylwetka, na niej zielone światło ekranu i anteny; światło lampy schodzi po niej z góry w kratkę
    const hol = !ch && poz < 0.5 && (jasnosc < 1 || zapala), swiatloLampy = hol ? rzedy(0, (y) => Math.min(1, doszlo(X + A.srodek, y) / jasnosc * 2.4 - 0.7 || 0)) : null, ciemno = hol && swiatloLampy[Math.max(0, stoi - 3)] < 1;
    const pochylony = (o) => { if (!pochyl) { warstwa(poza, 0, TALIA, 0, oddech, o); return; } warstwa(poza, 0, 70, pochyl, oddech, o); warstwa(poza, 70, TALIA - 70, pochyl >> 1, oddech, o); };
    const cialo = (o) => { if (ch && ch.faza >= 0) nogi(wKolumnach, ch.faza, o); else warstwa(poza, TALIA, A.h - TALIA, 0, 0, o); pochylony(o); warstwa("glowa", A.antena, A.szyja - A.antena, gx, oddech, o); };
    if (!ciemno && poz < 2.5 && !tnij) for (const [co, y, h] of [[poza, A.szyja, stoi - BUD_GLAB - Y - A.szyja - 4], ["glowa", 0, A.szyja]]) warstwa(co, y, h, 10, 4, { cien: poz > 0.5 && poz < 1.5 ? BUD_CIEN_JASNY : BUD_CIEN });
    if (ciemno) {
      // od najmocniejszego: rząd zakryty w całości nie rysuje się drugi raz pod spodem
      const pasy = [[jasnosc < 1 ? MIGNIECIE : null, swiatloLampy], ...OD_EKRANU.map(([dol, moc], i) => [moc, rzedy(i + 1, (y) => (Y + dol - y) / 7)]), [PO_CIEMKU, rzedy(4, () => 1)]];
      for (let y = 0; y < H; y++) for (let i = 0, pelny = false; i < pasy.length; i++) { const g = pasy[i][1]; if (pelny) g[y] = 0; else pelny = g[y] >= 1; }
      for (const [moc, gest] of pasy.reverse()) cialo({ moc, gest });
    } else cialo({});
    warstwa("glowa", 0, A.antena, gx + antena, oddech, { kol: glosno > 3 ? JASNA : null });
    // oczy: kierunek spojrzenia, mrugnięcie, radość; przy mówieniu rosną z głośnością, a pod nimi idzie fala dźwięku
    const ox = gx + Math.round(okoX * 0.8), oy = oddech + Math.round(okoY * 0.8) - (glosno ? 4 : 0), [lx, ly, lx2, ly2] = A.oko_l, [px, , px2] = A.oko_p, sr = (ly + ly2) >> 1;
    const okno = (x, y, w, h) => { const a = X + x, b = tnij ? Math.min(a + w, tnij[1]) : a + w; if (!tnij || a >= tnij[0]) buf.rect(a, Y + y, b - a, h, "l3"); };
    const cieszy = f > 700 || (zapalOd !== null && t0 - zapalOd > BUD_ZAPAL.usmiech && t0 - zapalOd < BUD_ZAPAL.usmiech + 1500 && poz < 0.5 && ruch()) || t - hop < 800 || (t >= przypina + PISZE_MS && t - przypina < PISZE_MS + 500) || (S.krok === "pokaz" && S.pokaz && ruch() && postep(S.pokaz.nr, t) > 0.93 && postep(S.pokaz.nr, t) < 1);
    if (cieszy) for (const x of [lx - 2, px]) for (let k = 0; k < 5; k++) { okno(x + k + ox, sr + 2 - k + oy, 2, 3); okno(x + 8 - k + ox, sr + 2 - k + oy, 2, 3); }
    else if (ruch() && t > mrugnij && t < mrugnij + 130) { okno(lx - 1 + ox, sr - 1 + oy, lx2 - lx + 2, 2); okno(px + ox, sr - 1 + oy, px2 - px, 2); }
    else for (let g = 0; g <= (glosno > 4 ? 1 : 0); g++) warstwa("oczy", ly, ly2 - ly, ox, oy - g);
    if (glosno) ustaRys.forEach((h, i) => okno(lx + i * 5 + ox, ly2 + 2 - (h >> 1) + oddech, 3, h));
  }
  // marker w dłoni, gdy Jarvo pisze po tablicy
  function marker(t) {
    if (Math.round(poz) !== 1 || t < przypina || t - przypina >= PISZE_MS || (poza !== "macha" && poza !== "macha2")) return;
    const x = srodekJarva() - A.srodek + (poza === "macha" ? 82 : 85), y = gy - A.h + (poza === "macha" ? 46 : 49);
    buf.line(x - 6, y + 9, x + 3, y, "m0", 5); buf.line(x - 6, y + 9, x + 1, y + 2, "c4", 3); buf.line(x - 7, y + 8, x, y + 1, "c6", 1); buf.line(x + 2, y + 1, x + 4, y - 1, "m2", 2);
    buf.rect(x - 5, y + 4, 5, 4, "w0"); buf.rect(x - 5, y + 8, 5, 1, "w3");
  }
  const PISZE_MS = 1100;
  const PO_CIEMKU = [78, 86, 116], MIGNIECIE = [206, 208, 222], RZEDY = [];
  // światło ekranu i anteny po ciemku: do którego rzędu klatki sięga i jaki daje kolor, od najmocniejszego
  const OD_EKRANU = [[24, [172, 210, 160, 0, 8, 2]], [62, [136, 164, 142, 0, 6, 2]], [80, [104, 122, 122, 0, 4, 0]]];
  // wartość dla każdego rzędu planszy, w tablicy używanej w każdej klatce od nowa
  const rzedy = (nr, f) => { const r = RZEDY[nr] && RZEDY[nr].length === H ? RZEDY[nr] : (RZEDY[nr] = new Float32Array(H)); for (let y = 0; y < H; y++) r[y] = f(y); return r; };
  const JASNA = new Map([[BUD_K.l3, BUD_K.l4]]);
  // poświata za Jarvem w ciemnym holu: ekran i antena oświetlają ścianę i podłogę
  function poswiata() {
    const x = srodekJarva(), y = gy + Math.round(rob.y - podskok) - A.h, pm = poz < 0.5 && jasnosc <= 0.7;
    if (poz < 0.5 && jasnosc <= 0.35) buf.blask(x + 2, y + 36, 78, 0.5, "0F2410");
    if (glosno > 3 || pm) buf.blask(x + 16, y + 6, pm ? 19 : 14, 0.5, "l2");
  }

  // szyld nad drzwiami (na telefonie wisi na łańcuchach przed nimi): puste miejsce na imię, lampki zapalają się jako ostatnie
  function rysujSzyld(oy) {
    const sx = cx0 + 59, max = szeroko ? 150 : 2 * Math.min(W - sx - 3, 76), pierwsze = S.imie.split(/\s+/)[0];
    // całe imię; gdy się nie mieści, węższe litery, potem samo pierwsze słowo
    const proby = S.imie ? [budNapis(S.imie), budNapis(S.imie, true), budNapis(pierwsze), budNapis(pierwsze, true)] : [];
    const n = proby.find((p) => p && p.w <= max - 16) || proby[3], w = Math.max(86, n ? Math.min(max, n.w + 24) : 86), h = 26, x = sx - (w >> 1), y = oy + szyldY, on = szyld > 0.5, k = zrodla[zrodla.length - 1][0] > 0;
    const zLampy = doszlo(sx, szyldY), q = (c) => (k ? budK(c) : przyciemnij(budK(c), zLampy > 0.7 ? 4 : zLampy > 0.3 ? 2 : 0));
    if (szyldWisi) for (const lx of [x + 12, x + w - 13]) for (let j = -1; j < y; j += 4) { buf.rect(lx - 1, j, 3, 4, q("m0")); buf.rect(lx, j + 1, 1, 2, q("m7")); }
    if (k) buf.cien(x + 4, y + 4, w + 2, h);
    if (!szyldWisi) for (const lx of [x + 14, x + w - 15]) {       // dwie lampki na wysięgnikach
      buf.rect(lx - 1, y - 11, 3, 11, q("m0")); buf.rect(lx, y - 11, 1, 11, q("m5"));
      buf.rect(lx - 5, y - 13, 11, 5, q("m0")); buf.rect(lx - 4, y - 12, 9, 2, q("c4")); buf.rect(lx - 4, y - 12, 4, 1, q("c6")); buf.rect(lx - 4, y - 10, 9, 1, q("c2"));
      buf.rect(lx - 3, y - 8, 7, 2, k ? "y3" : q("m6")); buf.rect(lx - 2, y - 8, 4, 1, k ? "w0" : q("m7"));
    }
    if (k) {
      // stopnie poświaty liczą się raz na szerokość szyldu
      const px = x - 26, py = y - 10, pw = w + 52, ph = h + 44, kl = `${w}|${px}|${py}`;
      if (blaskSzyldu.kl !== kl) blaskSzyldu = { kl, s: Uint8Array.from({ length: pw * ph }, (_, n) => { const i = px + n % pw, j = py + (n / pw | 0); return budStopien(0.8 - Math.hypot(Math.max(0, x - i, i - x - w), Math.max(0, y - j, j - y - h)) / 34, i, j); }) };
      for (let j = Math.max(0, -py); j < ph && py + j < H; j++) for (let i = Math.max(0, -px); i < pw && px + i < W; i++) { const n = blaskSzyldu.s[j * pw + i], o = (py + j) * W + px + i; if (n) buf.d[o] = budDodaj(buf.d[o], BUD_K.y1, n); }
    }
    // rama z nitami i tabliczka
    budPlyta(buf, x, y, w, h, ["m1", "m3", "m4", "m5", "m7"].map(q), q("m0"));
    buf.rect(x + 4, y + 4, w - 8, h - 8, q("m0")); buf.rect(x + 5, y + 5, w - 10, h - 10, q(on ? "w1" : "m2"));
    buf.rect(x + 5, y + 5, w - 10, 1, q(on ? "w3" : "m1")); buf.rect(x + 5, y + 6, w - 10, 1, q(on ? "w2" : "m1")); buf.rect(x + 5, y + h - 6, w - 10, 1, q(on ? "w0" : "m3"));
    for (const [a, b] of [[x + 2, y + 2], [x + w - 3, y + 2], [x + 2, y + h - 3], [x + w - 3, y + h - 3]]) buf.dot(a, b, q("m1"));
    if (n && on) {
      const dl = Math.min(n.w, w - 14), nx = x + ((w - dl) >> 1);
      for (const [kol, dx, dy] of [["w3", 1, 1], ["c3", 0, 0]]) for (const [a, b, d2] of n.rz) if (a < dl) buf.rect(nx + a + dx, y + 5 + b + dy, Math.min(d2, dl - a), 1, kol);
      for (const [a, b, d2] of n.rz) if (a < dl && b === 3) buf.rect(nx + a, y + 5 + b, Math.min(d2, dl - a), 1, "c4");
    } else for (let i = 0; i < 5; i++) { const pal = ruch() && (ostatni / 500 | 0) % 2 && i === 0 && k; buf.rect(x + (w >> 1) - 31 + i * 13, y + 17, 9, 2, q(pal ? "l3" : "m5")); }
  }
  // od środka na drzwiach wisi drewniana tabliczka z imieniem, a na tablicy plan: imię w obwódce, gałęzie i rysunki markerem
  function rysujBiuro(oy, t) {
    const { drzwi, tab } = biuro, dx = drzwi + 39, dy = oy + gy - BUD_GLAB - 121, pierwsze = S.imie.split(/\s+/)[0], n = [budNapis(pierwsze), budNapis(pierwsze, true)].find((q) => q && q.w > 0 && q.w <= 66);
    if (n) { const w = n.w + 12; buf.line(dx - 8, dy + 4, dx, dy - 3, "m0"); buf.line(dx + 8, dy + 4, dx, dy - 3, "m0"); buf.cien(dx - (w >> 1) + 2, dy + 6, w, 18); budPlyta(buf, dx - (w >> 1), dy + 4, w, 18, ["d1", "d2", "d4", "d5", "w0"]); buf.napis(n, dx - (n.w >> 1), dy + 5, "d0"); }
    if (!S.tablica) return;
    const { imie, lista, obrys } = S.tablica, plan = budPlan(imie, lista, tab.w, tab.h, !szeroko, { px: P, dotyk: budDotyk() }), y0 = tab.y + oy, r = ruch();
    const wiek = (k, tekst = "") => { let e = spisane.get(k); if (!e || e.tekst !== tekst) { e = { od: Math.max(t, wejscie === null ? 0 : wejscie + WEJSCIE_MS - 250), tekst }; spisane.set(k, e); } return r ? t - e.od : 1e9; };
    const im = plan.imie, wi = wiek("imie");
    budKreskaMarkera(buf, tab.x, y0, [budOwalPunkty(im.x + im.w / 2, im.y + im.h / 2, im.rx, im.ry)], gladko(wi / 520), "m2");
    for (const e of plan.wezly) {
      const w = wiek(e.klucz, e.maly ? "" : e.tekst);
      if (e.kreska) { const l = budLukPunkty(e.kreska, szeroko ? 0.12 : 0.2), q = gladko(w / 380); budKreskaMarkera(buf, tab.x, y0, [l], q, e.kolor); }
      if (e.ikona) budKreskaMarkera(buf, tab.x + e.ikona[0], y0 + e.ikona[1], BUD_IKONY[e.temat] || BUD_IKONY.kropka, gladko((w - 300) / 480), e.maly ? "m3" : e.kolor, 1);
    }
    // zdjęte zapisy: smuga po gąbce, która znika
    const teraz = new Set(plan.wezly.map((e) => e.klucz));
    for (const [k, e] of narysowane) if (!teraz.has(k) && lista.every((l) => l.klucz !== k)) { if (r) starte.push({ ...e, od: t }); narysowane.delete(k); spisane.delete(k); }
    for (const e of plan.wezly) narysowane.set(e.klucz, e);
    for (let i = starte.length - 1; i >= 0; i--) {
      const e = starte[i], q = (t - e.od) / 520, hh = e.h;
      if (q >= 1) { starte.splice(i, 1); continue; }
      buf.dith(tab.x + e.x - 4, y0 + e.y, Math.round((e.w + 8) * Math.min(1, q * 2.4)), hh, "w3", (a, b) => (1 - q) * (0.75 - Math.abs(((a * 0.35 + b) % 9) - 4.5) / 7));
      if (q < 0.45) { const gx = tab.x + e.x - 4 + Math.round((e.w + 8) * q * 2.2), gy2 = y0 + e.y + (hh >> 1) - 5 + Math.round(Math.sin(q * 28) * 5); budPlyta(buf, gx, gy2, 18, 10, ["m3", "m4", "y2", "y3", "w0"]); }
    }
    if (obrys) { const w = wiek("obrys"); budKreskaMarkera(buf, tab.x, y0, [budOwalPunkty(tab.w / 2, (tab.h - 15) / 2, tab.w / 2 - 2, (tab.h - 15) / 2 - 1, -1.9, 6.6, 0.2)], gladko(w / 700), "c4", 3); }
  }
  const WEJSCIE_MS = 2050;
  // skrzydło drzwi w czterech położeniach (otw 0..1), zawiasy z lewej, otwiera się od widza: bliżej zawiasów wyższe
  function skrzydlo(B, zr, x, y, otw) {
    const k = Math.min(4, Math.round(otw * 4)), w = [78, 58, 36, 18, 9][k], skos = [0, 4, 8, 10, 11][k], moc = [[256, 256, 256], [226, 222, 226], [196, 190, 202], [164, 158, 178], [146, 142, 166]][k];
    for (let i = 0; i < w; i++) {
      const sx = Math.min(77, Math.floor((i + 0.5) / w * 78)), a = Math.round(skos * i / w), h = 133 - a - Math.round(a * 0.6);
      for (let j = 0; j < h; j++) B.dot(x + i, y + a + j, budRazy(zr[Math.min(132, Math.floor((j + 0.5) / h * 133)) * 78 + sx], moc));
    }
    if (k) { const a = skos; B.rect(x + w, y + a, 2, 133 - a - Math.round(a * 0.6), "m0"); }
  }
  const wytnijDrzwi = (zr, x, y) => { const o = new Uint32Array(78 * 133); for (let j = 0; j < 133; j++) for (let i = 0; i < 78; i++) if (x + i >= 0 && x + i < W) o[j * 78 + i] = zr[(y + j) * W + x + i]; return o; };

  // hol z szyldem i biuro z zapisaną tablicą: liczone tylko wtedy, gdy coś się na nich zmienia
  const gotowe = [null, null];
  function zPamieci(nr, kl, tlo, rysuj2) {
    const g = gotowe[nr];
    if (kl && g && g.kl === kl && g.z === tlo) return g.d;
    const d = g && g.d.length === W * H ? g.d : new Uint32Array(W * H), glowny = buf;
    buf = budPlansza(W, H, d); d.set(tlo); rysuj2(); buf = glowny;
    gotowe[nr] = { kl, z: tlo, d };
    return d;
  }
  const holGotowy = () => zPamieci(0, [swiatlo.nr, S.imie, szyld > 0.5, dzwignia(ostatni), ruch() && (ostatni / 500 | 0) % 2, W].join(), swiatlo.d, () => { rysujDzwignie(dzwignia(ostatni)); rysujSzyld(0); });
  function biuroGotowe(t) {
    const swieze = starte.length > 0 || [...spisane.values()].some((e) => t - e.od < 1500) || !S.tablica || S.tablica.lista.length + (S.tablica.obrys ? 1 : 0) + 1 !== spisane.size;
    return zPamieci(1, swieze && ruch() ? "" : [S.imie, lampkiTeraz.toFixed(3), S.tablica ? JSON.stringify(S.tablica) : "", W].join(), pietro(1).d, () => { rysujBiuro(0, t); rysujLampki(0); });
  }

  // hol → biuro: Jarvo podchodzi, naciska klamkę, drzwi otwierają się w głąb, wchodzi w światło, a prostokąt biura rośnie od progu na cały ekran
  function rysujWejscie(t) {
    const e = t - wejscie, f = gy - BUD_GLAB, dx = cx0 + 20, dy = f - 133, lin = (a, b) => Math.max(0, Math.min(1, (e - a) / (b - a))), start = cx0 - 59, kl = cx0 + 22;
    const otw = lin(620, 900), wzrost = gladko(lin(1120, 1700)), faza = (od) => Math.max(0, (e - od) / CHOD_MS | 0) % 4, caly = wzrost >= 1;
    // biuro w drugim buforze: widać je najpierw w świetle drzwi
    if (!drugi) drugi = budPlansza(W, H);
    const hol = buf;
    if (e > 600) {
      buf = drugi; buf.d.set(biuroGotowe(t)); poz = 1;
      if (e > 1380) {
        const { drzwi } = biuro, q = lin(1420, 1980), ot2 = 1 - lin(1880, 2050), w0 = wytnijDrzwi(pietro(1).d, drzwi, dy);
        if (ot2 > 0) { buf.rect(drzwi, dy, 78, 133, "m1"); buf.dith(drzwi, dy, 78, 133, "m3", (i, j) => 0.7 - (j - dy) / 200); buf.rect(drzwi, f - 6, 78, 6, "d1"); skrzydlo(buf, w0, drzwi, dy, ot2); }
        const x = drzwi + 39 + (biuro.jarvo - drzwi - 39) * q;
        robot(t, { x, y: -8 * (1 - lin(1420, 1620)), poza: "luz", faza: q < 1 ? faza(1420) : -1, tnij: null });
      }
      buf = hol; poz = 0;
    }
    if (caly) { buf.d.set(drugi.d); return; }
    buf.d.set(holGotowy());
    if (otw > 0) {
      for (let j = dy; j < f; j++) if (j >= 0) buf.d.set(drugi.d.subarray(j * W + dx, j * W + Math.min(W, dx + 78)), j * W + dx);
      buf.swiec(dx, Math.max(0, dy), 78, 133, "y1", (i, j) => 0.5 * otw - Math.hypot((i - dx - 39) / 90, (j - f) / 260) * 0.3);
      if (otw >= 1) { buf.rect(dx, f - 1, 78, 1, "w1"); }
      skrzydlo(buf, wytnijDrzwi(swiatlo.d, dx, Math.max(0, dy)), dx, dy, otw);
      // światło z progu na podłodze i ścianie: trapez, im bliżej, tym szerszy
      buf.swiec(dx - 40, f, 158, BUD_GLAB + 12, "d4", (i, j) => (Math.abs(i - dx - 39) < 40 + (j - f) * 1.8 ? 0.75 * otw : 0)); buf.swiec(dx - 60, dy - 40, 198, 180, "y1", (i, j) => { const a = Math.max(0, dx - i, i - dx - 78), b = Math.max(0, dy - j); return a || b ? otw * (0.5 - Math.hypot(a, b) / 90) : 0; });
    } else if (e > 470) {                       // klamka w dół
      buf.rect(dx + 53, dy + 55, 13, 9, "c3"); buf.rect(dx + 53, dy + 58, 13, 1, "c2"); buf.line(dx + 57, dy + 66, dx + 69, dy + 60, "m0", 5); buf.line(dx + 57, dy + 66, dx + 69, dy + 60, "m6", 3); buf.line(dx + 57, dy + 65, dx + 69, dy + 59, "w0", 1);
    }
    if (szyldWisi) rysujSzyld(0);
    if (e < 470) robot(t, { x: start + (kl - start) * lin(0, 450), y: 0, poza: "kieszenie", faza: e < 450 ? faza(0) : -1, tnij: null });
    else if (e < 860) robot(t, { x: kl, y: 0, poza: "wskazuje", faza: -1, tnij: null });
    else {
      const a = lin(860, 1080), b = lin(1080, 1480), x = kl + (dx + 39 - kl) * a + 86 * b;
      if (b < 1) robot(t, { x, y: -9 * a, poza: "luz", faza: faza(860), tnij: a < 1 ? null : [dx, dx + 78] });
    }
    if (wzrost > 0) {                           // kamera wchodzi za nim
      const x0 = Math.round(dx * (1 - wzrost)), x1 = Math.round(dx + 78 + (W - dx - 78) * wzrost), y0 = Math.round(dy * (1 - wzrost)), y1 = Math.round(f + (H - f) * wzrost), pas = 10;
      for (let j = y0; j < y1; j++) {
        if (j < 0) continue;
        for (let i = x0; i < x1; i++) {
          const kr = Math.min(i - x0, x1 - 1 - i, j - y0, y1 - 1 - j);
          if (kr >= pas) { const m = x1 - pas - i; if (m > 0) { buf.d.set(drugi.d.subarray(j * W + i, j * W + i + m), j * W + i); i += m - 1; } continue; }
          if ((kr + 1) / pas > BUD_BAYER[(j & 3) * 4 + (i & 3)]) buf.d[j * W + i] = kr < 3 ? BUD_K.w0 : drugi.d[j * W + i];
        }
      }
    }
  }
  function pomin() { if (wejscie === null) return; wejscie = null; poz = z = ku = 1; for (const e of spisane.values()) e.od = Math.min(e.od, performance.now()); naPrzejscie(false); budz(); }

  function rysujLampki(oy) {
    const x0 = szeroko ? cx0 - 134 : -10, x1 = W + 8, n = szeroko ? 14 : 12, zap = lampkiTeraz * n, lina = (x) => { const t = ((x - x0) / (x1 - x0) * 2) % 1; return oy + (szeroko ? 34 : -9) + Math.round(34 * t * (1 - t) * (szeroko ? 2 : 0.9)); };
    for (let x = x0, py = lina(x0); x < x1; x++) { const y = lina(x), a = Math.min(y, py), d = Math.max(2, Math.abs(y - py) + 1); buf.rect(x, a, 1, d, "m2"); buf.rect(x, a + 5, 1, d, "w3"); py = y; }      // kabel i jego cień na ścianie
    for (let i = 0; i < n; i++) {
      const x = Math.round(x0 + (i + 0.5) * (x1 - x0) / n), y = lina(x), on = i < zap, [lo, c, hi, bl] = on ? [["c3", "c4", "c6", "c5"], ["l1", "l3", "l4", "l1"], ["y1", "y2", "y3", "y1"]][i % 3] : ["w4", "w2", "w0", null];
      if (on) buf.blask(x, y + 9, 13, 0.5, bl);
      buf.rect(x - 2, y + 1, 5, 4, "m0"); buf.rect(x - 1, y + 2, 3, 2, "m5"); buf.rect(x - 1, y + 2, 1, 2, "m7");
      buf.rect(x - 2, y + 5, 5, 9, "m0"); buf.rect(x - 3, y + 6, 7, 6, "m0"); buf.rect(x - 1, y + 5, 3, 8, c); buf.rect(x - 2, y + 6, 5, 5, c); buf.rect(x + 1, y + 6, 1, 6, lo); buf.rect(x + 2, y + 7, 1, 4, lo); buf.rect(x - 1, y + 12, 3, 1, lo); buf.rect(x - 2, y + 7, 1, 3, hi); buf.rect(x - 1, y + 6, 1, 2, "w0");
    }
  }
  // kostka = mózg: szklany sześcian na dłoni, napełnia się z pobieraniem modelu, po podłączeniu leci do wieży
  function rysujKostke(t, f) {
    if (S.krok !== "mozg" || poz < 2.6 || f > 1100) return;
    const s = 17, cel = [wieza.szyb + 8, gy - 26];
    let x = srodekJarva() - A.srodek + A.dlon[0], y = gy - podskok - A.h + A.dlon[1] - 13 + (ruch() ? Math.round(Math.sin(t / 420) * 2) : 0);
    if (f > 450) { const e = gladko((f - 450) / 600); x += (cel[0] - x) * e; y += (cel[1] - y) * e - Math.sin(e * Math.PI) * 44; }
    x = Math.round(x) - 8; y = Math.round(y) - 8;
    const pelne = f >= 0 ? s : Math.round(s * pradTeraz), faza = ruch() ? t / 160 | 0 : 0;
    buf.blask(x + 8, y + 8, f >= 0 ? 44 : 20, f >= 0 ? 0.9 : 0.4 + pradTeraz * 0.4, "l2");
    buf.rect(x - 1, y - 1, s + 2, s + 2, "m0"); buf.rect(x, y, s, s, "l0"); buf.dith(x + 1, y + 1, s - 2, s - 2, "m1", (i, j) => 0.7 - (j - y) / s);
    if (pelne) { buf.rect(x, y + s - pelne, s, pelne, "l2"); buf.rect(x + 2, y + s - pelne, s - 4, Math.max(0, pelne - 2), "l3"); buf.rect(x, y + s - pelne, s, 1, "l4"); if (pelne < s) for (let i = 1; i < s; i += 4) buf.dot(x + (i + faza) % s, y + s - pelne + 2 + i % 3, "w0"); }
    for (let i = 0; i < s; i++) if (f >= 0 || (i + faza) % 4 < 2) for (const [a, b] of [[i, 0], [s - 1 - i, s - 1], [0, s - 1 - i], [s - 1, i]]) buf.dot(x + a, y + b, "l3");
    for (const [a, b] of [[0, 0], [s - 3, 0], [0, s - 3], [s - 3, s - 3]]) { buf.rect(x + a, y + b, 3, 3, "l3"); buf.dot(x + a, y + b, "l4"); }
    buf.rect(x + 3, y + 3, 4, 1, "w0"); buf.rect(x + 3, y + 3, 1, 4, "w0"); buf.dot(x + 9, y + 3, "w0");
    // w środku wzór połączeń
    const c = pelne > s / 2 ? "m0" : "l2"; for (const [a, b, w, h] of [[7, 6, 3, 1], [7, 10, 3, 1], [7, 6, 1, 5], [9, 6, 1, 5], [5, 8, 2, 1], [10, 8, 2, 1]]) buf.rect(x + a, y + b, w, h, c);
  }
  // finał w czasie (ms od podłączenia): kostka wpada do wieży, okna zapalają się od dołu, potem szyld i trzy fajerwerki
  const START_OKIEN = 1050, NA_OKNO = 110;
  let wystrzelone = 0;
  function rysujFinal(t, f) {
    if (f < 0 || !ruch()) return;
    const okna = START_OKIEN + wieza.pokoje.length * NA_OKNO, wx = wieza.szyb + 8, zdarzenia = [[START_OKIEN, () => iskra(wx, gy - 26, 60, ["l3", "l4", "w0"], 110)],
      [okna + 40, () => { for (const q of [0.1, 0.4, 0.6, 0.9]) iskra(wieza.x + wieza.w * q, gy - wieza.h - 44, 14, ["l3", "c5", "w0", "c7"], 70); }],
      ...[[500, -0.3, 0.72, "l3"], [1150, 0.5, 0.86, "c7"], [1750, -0.62, 0.56, "c5"]].map(([o, x, y, c]) => [okna + o, () => { const px = cx0 + x * (szeroko ? 167 : 77) - 51, py = gy * (1 - y); iskra(px, py, 44, [c, "w0", c], 116); }])];
    while (wystrzelone < zdarzenia.length && f > zdarzenia[wystrzelone][0]) { if (f < zdarzenia[wystrzelone][0] + 300) zdarzenia[wystrzelone][1](); wystrzelone++; }
    // błysk i krótki wstrząs, gdy kostka trafia w bezpieczniki
    if (f > START_OKIEN && f < START_OKIEN + 340) buf.blask(wx, gy - 26, 90, 1.1 - (f - START_OKIEN) / 340, "l4");
  }
  function rysujWieze(oy, t, f, swit) {
    const { x, w, n, h, szyb, pokoje } = wieza, dol = oy + gy - BUD_GLAB + 2, gora = dol - h, zap = f < 0 ? 0 : (f - START_OKIEN) / NA_OKNO, caly = zap >= pokoje.length, r = ruch();
    if (swit < 1) buf.wklej(mury(0), x - 6, gora - 14); if (swit > 0) buf.wklej(mury(1), x - 6, gora - 14, { gest: swit });
    for (const [px, py, nr, agent] of pokoje) if (dol - py < H && dol - py + BUD_POKOJ.h > 0) budPokoj(buf, px, dol - py + 3, nr, agent, nr < zap && !(r && zap - nr < 1.6 && (t / 45 | 0) % 2), t, r);
    // szyb windy z kabiną: prąd idzie po szynach, po zapaleniu wszystkich okien winda rusza
    if (zap > 0) for (let j = 0; j < Math.min(h, zap / pokoje.length * h); j += 5) { buf.rect(szyb + 1, dol - 4 - j, 1, 3, "l2"); buf.rect(szyb + 14, dol - 4 - j, 1, 3, "l2"); }
    const kab = caly && r ? Math.round((0.5 - 0.5 * Math.cos((t - finalOd) / 1900)) * (h - 38)) : 0, ky = dol - 32 - kab;
    buf.rect(szyb + 7, gora + 2, 2, Math.max(0, ky - gora - 2), "m0"); buf.rect(szyb + 7, gora + 2, 1, Math.max(0, ky - gora - 2), "m6");
    budPlyta(buf, szyb + 2, ky, 12, 28, caly ? ["d3", "c7", "c8", "w0", "w0"] : ["m0", "m1", "m2", "m3", "m4"]);
    if (caly) { buf.rect(szyb + 5, ky + 18, 6, 7, "c4"); buf.rect(szyb + 5, ky + 18, 1, 7, "c5"); buf.rect(szyb + 3, ky + 9, 10, 9, "m0"); buf.rect(szyb + 4, ky + 10, 8, 7, "w1"); buf.rect(szyb + 5, ky + 11, 6, 5, "m1"); buf.rect(szyb + 6, ky + 12, 1, 3, "l3"); buf.rect(szyb + 9, ky + 12, 1, 1, "l3"); buf.rect(szyb + 10, ky + 13, 1, 1, "l3"); buf.rect(szyb + 9, ky + 14, 1, 1, "l3"); buf.rect(szyb + 10, ky + 5, 2, 2, "l3"); }
    // rzeczy na dachu i szyld: imię właściciela, pod nim Jarvo
    const dach = gora - 12, dz = swit > 0.5 ? "-swit" : "-noc";
    buf.rekw("zbiornik" + dz, x + w - 30, dach);
    buf.rect(x + 8, dach - 30, 3, 30, "m0"); buf.rect(x + 9, dach - 30, 1, 30, "m7"); buf.rect(x + 5, dach - 38, 9, 9, "m0"); buf.rect(x + 6, dach - 37, 7, 7, zap > 0 ? "l3" : "l1"); buf.rect(x + 6, dach - 37, 7, 1, zap > 0 ? "l4" : "l2"); if (zap > 0 && swit < 0.5 && (!r || (t / 900 | 0) % 2)) buf.blask(x + 9, dach - 34, 18, 0.7, "l2");
    const imie = (S.imie || "JARVO").split(/\s+/)[0], nap = budNapis(imie) || budNapis("JARVO"), s = nap.w * 2 + 24 <= w + 8 ? 2 : 1, sw = Math.min(nap.w * s, W - 16), sx = Math.max(7, Math.min(W - 9 - sw, x + (w >> 1) - (sw >> 1))), sh = 12 * s + 8;
    const od = START_OKIEN + pokoje.length * NA_OKNO, on = f > od, blysk = on && r && f - od < 700 && (t / 60 | 0) % 3 === 0, y = dach - 9 - sh, swieci = on && !blysk;
    for (const q of [0.12, 0.5, 0.88]) { const a = Math.round(sx + sw * q); buf.rect(a, y + sh, 4, 9, "m0"); buf.rect(a + 1, y + sh, 1, 9, "m6"); buf.rect(a + 2, y + sh, 1, 9, "m4"); }
    if (swieci) buf.swiec(sx - 34, y - 22, sw + 68, sh + 50, "c3", (i, j) => 0.9 - Math.hypot(Math.max(0, sx - 6 - i, i - sx - sw - 6), Math.max(0, y - j, j - y - sh)) / 26);
    budPlyta(buf, sx - 7, y, sw + 14, sh, swieci ? ["c0", "c1", "c2", "c3", "c5"] : ["m0", "m1", "m2", "m3", "m5"]);
    for (const [dx, dy, k] of swieci ? [[1, 1, "c0"], [0, 0, "w1"]] : [[1, 1, "m0"], [0, 0, "m5"]]) buf.napis(nap, sx + dx * s, y + 4 + (dy - 2) * s + (s === 1 ? 1 : 0), k, s);
    if (swieci && s === 2) for (const [a, b, d2] of nap.rz) if (b === 3) buf.rect(sx + a * 2, y + 4 + (b - 2) * 2, d2 * 2, 1, "w0");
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
    const napisy = dom.querySelector(".j-tab");
    if (napisy) { const y = `translateY(${Math.round((1 - poz) * H) * P}px)`; if (napisy.style.transform !== y) napisy.style.transform = y; napisy.style.visibility = wejscie === null && Math.abs(poz - 1) >= 1 ? "hidden" : ""; }
    if (wejscie !== null) { if (t - wejscie >= WEJSCIE_MS) { wejscie = null; poz = z = ku = 1; naPrzejscie(false); } else { const q = poz; oswietl(zrodla.map(() => SWIECI)); rysujWejscie(t); poz = q; ctx.putImageData(obraz, 0, 0); return; } }
    const f = S.final ? t - finalOd : -1, swit = f < 0 ? 0 : ruch() ? gladko((f - 1500) / 2600) : 1;
    oswietl(lampySwieca(t), ruch() && odZapalenia(t) >= 0 && odZapalenia(t) < BUD_ZAPAL.kurz ? Math.max(1, Math.round((t - rysowane) / 16)) : 3);
    rysowane = t;
    // piętra pod kamerą, górne na końcu: zasłania wieżę, która na telefonie jest wyższa niż jej piętro
    const p0 = Math.min(3, Math.floor(poz)), przes = Math.round((poz - p0) * H);
    for (const [nr, oy] of [[p0 + 1, H - przes], [p0, -przes]]) {
      if (nr > 3 || oy >= H) continue;
      const src = nr === 0 ? holGotowy() : nr === 1 ? biuroGotowe(t) : pietro(nr).d, od = Math.max(0, -oy), ile = H - Math.max(0, -oy) - Math.max(0, oy);
      buf.d.set(src.subarray(od * W, (od + ile) * W), Math.max(0, oy) * W);
      if (nr === 2) rysujSale(oy, t);
      if (nr === 3) {
        const noc = pietro(3), dzien = pietro(4), wschod = swit > 0 ? (ruch() ? gladko((f - 1800) / 3200) : 1) : 0;
        const kopiuj = (d) => buf.d.set(d.subarray(od * W, (od + ile) * W), Math.max(0, oy) * W);
        if (swit <= 0) kopiuj(noc.calosc.d);
        else if (wschod >= 1) kopiuj(dzien.calosc.d);
        else {
          if (swit >= 1) kopiuj(dzien.d);
          else for (let y = 0, i = 0; y < H; y++) for (let x = 0; x < W; x++, i++) buf.d[i] = (swit > BUD_BAYER[(y & 3) * 4 + (x & 3)] ? dzien : noc).d[i];
          dzien.slonce(buf, Math.round(budSlonceGora(gy) + 164 * (1 - wschod)));
          const y0 = Math.max(0, gy - 150);
          if (swit < 1) buf.klocek(noc.miasto, 0, y0, W, H - y0, 0, oy + y0);
          buf.klocek(dzien.miasto, 0, y0, W, H - y0, 0, oy + y0, { gest: swit });
        }
        rysujWieze(oy, t, f, swit);
      }
    }
    // platformę windy widać w drodze i wtedy, gdy Jarvo stoi przy górnych pokojach
    if (Math.abs(poz - ku) > 0.004 || rob.y < -0.5) {
      const x0 = Math.round(rob.x) - 6, y0 = gy + Math.round(rob.y) + 2;
      buf.rect(x0 + 35, y0 + 9, 14, H, "m0"); buf.rect(x0 + 36, y0 + 9, 12, H, "m5"); buf.rect(x0 + 37, y0 + 9, 2, H, "m7"); buf.rect(x0 + 45, y0 + 9, 3, H, "m3"); for (let y = y0 + 16; y < H; y += 12) buf.rect(x0 + 36, y, 12, 1, "m3");
      buf.rect(x0, y0 - 4, 84, 14, "m0"); buf.rect(x0 + 1, y0 - 3, 82, 5, "m5"); buf.rect(x0 + 1, y0 - 3, 82, 1, "m7"); for (let x = x0 + 4; x < x0 + 80; x += 5) buf.rect(x, y0 - 1, 3, 1, "m6");
      buf.rect(x0 + 1, y0 + 2, 82, 6, "m3"); buf.rect(x0 + 1, y0 + 2, 82, 1, "m6"); for (let x = x0 + 5; x < x0 + 77; x += 9) { buf.rect(x, y0 + 4, 6, 2, "l2"); buf.rect(x, y0 + 4, 6, 1, "l3"); }
    }
    if (poz === 0) { rysujLampke(t); rysujZaplon(t); }
    poswiata();
    robot(t);
    if (poz === 0) rysujIskre(t);
    marker(t);
    rysujKostke(t, f);
    rysujFinal(t, f);
    for (const s of iskry) buf.rect(Math.round(s.x), Math.round(s.y), 2, 2, s.c);
    const wstrzas = ruch() && f > START_OKIEN && f < START_OKIEN + 240 ? ((f / 40 | 0) % 2 ? 1 : -1) : 0;
    if (zanik) { const q = (t - zanik.od) / zanik.ms; if (q >= 1 || zanik.d.length !== buf.d.length) zanik = null; else for (let i = 0; i < zanik.d.length; i++) if (q < BUD_BAYER[((i / W | 0) & 3) * 4 + (i % W & 3)]) buf.d[i] = zanik.d[i]; }
    ctx.putImageData(obraz, 0, wstrzas);
  }

  // stan goni cel: jazda windy, zapalanie lamp, oczy, iskry; zwraca, czy coś się jeszcze rusza
  function krok(t, dt) {
    if (!ruch()) { rob.x = rob.dx; rob.y = rob.dy; poz = ku; szyld = S.imie ? 1 : 0; lampkiTeraz = S.lampki; pradTeraz = S.prad; mowZeSwieci(odZapalenia(t)); return false; }
    const j = (t - jazda) / (380 + 380 * Math.abs(ku - z));
    poz = j >= 1 ? ku : z + (ku - z) * gladko(j);
    const jr = gladko((t - rob.od) / rob.ms);
    rob.x = rob.ox + (rob.dx - rob.ox) * jr; rob.y = rob.oy + (rob.dy - rob.oy) * jr;
    const e = odZapalenia(t), zapala = e >= 0 && e < BUD_ZAPAL.koniec;
    mowZeSwieci(e);
    if (zapala && e >= BUD_ZAPAL.pstryk && e - dt * 1000 < BUD_ZAPAL.pstryk) iskra(cx0 - 4, gy - 58, 9, ["y3", "w0", "c7"], 34);
    szyld = S.imie ? 1 : 0;
    lampkiTeraz += Math.sign(S.lampki - lampkiTeraz) * Math.min(Math.abs(S.lampki - lampkiTeraz), dt * 0.5);
    pradTeraz += (S.prad - pradTeraz) * Math.min(1, dt * 4);
    for (let i = iskry.length - 1; i >= 0; i--) { const s = iskry[i]; s.t -= dt; s.vy += 116 * dt; s.x += s.vx * dt; s.y += s.vy * dt; if (s.t <= 0) iskry.splice(i, 1); }
    const naWlacznik = zapala && e < BUD_ZAPAL.jasno, widac = !zapala && t - ptr.t < 2200, gx = rob.x + 38, ox = naWlacznik ? 125 : zapala ? 0 : widac ? ptr.x - gx : S.patrz ? S.patrz[0] * 100 : 0, oy = naWlacznik ? 70 : zapala ? 0 : widac ? ptr.y - (gy + rob.y - 84) : S.patrz ? S.patrz[1] * 100 : 0, q = 1 - Math.exp(-dt * (zapala ? 22 : 9));
    okoX += (Math.max(-3, Math.min(naWlacznik ? 3.6 : 3, ox / 34)) - okoX) * q; okoY += (Math.max(-3, Math.min(3, oy / 40)) - okoY) * q;
    if (t > mrugnij + 130) mrugnij = t + 2200 + Math.random() * 3800;
    return starte.length > 0 || wejscie !== null || zanik !== null || t - przypina < PISZE_MS + 600 || S.mowi || j < 1 || jr < 1 || (S.krok === "pokaz" && S.pokaz && t < S.pokaz.od + S.pokaz.ms + 200) || (e >= 0 && e < BUD_ZAPAL.kurz) || iskry.length > 0 || widac || t - hop < 700 || (S.final && t - finalOd < 9000) || Math.abs(S.lampki - lampkiTeraz) > 0.001;
  }
  // światło już jest (pada pierwsza kwestia), potem koniec sceny (wchodzi pytanie); każde raz
  function mowZeSwieci(e) {
    if (powiedziano < 1 && e >= BUD_ZAPAL.jasno) { powiedziano = 1; naSwiatlo("jasno"); }
    if (powiedziano < 2 && e >= BUD_ZAPAL.koniec) { powiedziano = 2; naSwiatlo("koniec"); }
  }
  function klatka(t) {
    raf = 0;
    if (!zyje || document.hidden) { ostatni = 0; return; }
    if (ruch()) raf = requestAnimationFrame(klatka);
    if (ruch() && t > zajety && t - ostatni < 78) return;       // w spoczynku ok. 12 klatek
    const dt = Math.min(0.05, ostatni ? (t - ostatni) / 1000 : 0.016);
    ostatni = t;
    const ruszaSie = krok(t, dt);
    if (ruszaSie) zajety = t + 200;
    rysuj(t);
    // po ciemku: mignięcie i poświata szyldu liczą się raz na zapas (następna klatka i tak rysuje całość), żeby po kliknięciu nic nie czekało
    if (W && zapalOd === null && !swiatlo.gotowe) { swiatlo.gotowe = true; for (const m of [0.7, 1.24, 0]) { oswietl(zrodla.map(() => [m, m && 150])); if (m) rysujSzyld(0); } }
    // nikt nic nie robi: przygotuj następne piętro, jedno na klatkę
    if (W && wejscie === null && (!ruszaSie || (S.mowi && poz === ku && t - jazda > 1500))) { const n = pietra.findIndex((q, i) => !q && i <= (ku < 2 ? ku + 1 : 4) && i >= ku); if (n >= 0) pietro(n); else if (ku === 3) mury(1); }
  }
  const budz = () => { zajety = performance.now() + 300; if (zyje && !raf) raf = requestAnimationFrame(klatka); };

  const wskaznik = (e) => { const r = plotno.getBoundingClientRect(); ptr.x = (e.clientX - r.left) / P; ptr.y = (e.clientY - r.top) / P; ptr.t = performance.now(); if (e.pointerType === "mouse") budz(); };
  const obs = new ResizeObserver(() => { zmierz(); rysuj(performance.now()); budz(); });
  budWczytaj().then(() => { if (zyje) obs.observe(dom); });      // pierwszy pomiar i kadr robi obserwator
  window.addEventListener("pointermove", wskaznik, { passive: true });
  document.addEventListener("visibilitychange", budz);
  bezRuchu.addEventListener("change", budz);

  return {
    stan(n) {
      const t = performance.now();
      if (n.agenci !== undefined && n.agenci !== S.agenci) { S.agenci = n.agenci; klucz = ""; zmierz(); }
      if (n.krok && n.krok !== S.krok) {
        const cel = BUD_PIETRA[n.krok];
        if (S.krok === "witaj" && zapalOd === null) zapalOd = -1e9;
        if (cel === 1 && ku === 0 && ruch() && W) { wejscie = t; naPrzejscie(true); }
        else if (cel === 0 && ku === 1 && ruch() && W) { pomin(); zanik = { od: t, ms: 420, d: buf.d.slice() }; poz = z = ku = 0; }
        else if (cel !== ku) { pomin(); z = poz; ku = cel; jazda = t; }
      }
      if (n.zapala && !S.zapala && zapalOd === null) { zapalOd = t; powiedziano = 0; mrugnij = t + 3400; }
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
    odRazu(k) { poz = z = ku = BUD_PIETRA[k]; zapalOd = k === "witaj" ? null : -1e9; S.krok = k; if (W) ustawRobota(-1e9); },
    pomin,
    swieci() { if (zapalOd === null) return; zapalOd = Math.min(zapalOd, performance.now() - BUD_ZAPAL.koniec); mowZeSwieci(BUD_ZAPAL.koniec); budz(); },
    pisze() { przypina = Math.max(performance.now(), wejscie === null ? 0 : wejscie + WEJSCIE_MS - 250); budz(); },
    koniec() { zyje = false; if (raf) cancelAnimationFrame(raf); obs.disconnect(); window.removeEventListener("pointermove", wskaznik); document.removeEventListener("visibilitychange", budz); bezRuchu.removeEventListener("change", budz); },
  };
}

// Scena w React: `krok`, `imie`, `lampki` (0..1 z długości opowieści), `prad` (0..1 pobierania modelu), `final` (mózg
// podłączony), `patrz` ([x, y] kierunek oczu), `tablica` (plan w biurze: { imie, lista: [{ klucz, rodzaj, temat, opis,
// tekst, stala, zdejmij }], obrys, napisy, zdejmij }). Dzieci (dymek) dostają w stylu --p, --os (oś sceny) i --grunt
// (wysokość podłogi) w pikselach CSS, a --sale i --tresc to lewy brzeg pokojów pokazu i miejsce na tekst obok nich; --sala-…
// to rozmiar pokoju i odstęp. `pokaz` = { nr, gotowe, od, ms }: pokój, w którym trwa praca, ile pokojów skończyło, kiedy
// zaczęła się scena (performance.now) i ile trwa; `nazwa` trafia na stronę w pokoju. W czasie wejścia do biura rodzic ma
// atrybut data-wchodzi, a klawisz albo dotknięcie przeskakuje na koniec. `zapala` = kliknięto „Zapal światło”: Jarvo zapala je
// sam (BUD_ZAPAL), a `naSwiatlo` dostaje „jasno”, gdy lampa świeci, i „koniec”, gdy dłoń wróciła do kieszeni.
function Budynek({ krok, imie, lampki = 0, prad = 0, final = false, tablica = null, mowi = false, agenci = 9, patrz = null, pokaz = null, nazwa = "", widmo, zapala = false, naSwiatlo, children }) {
  const dom = useRef(null), plotno = useRef(null), scena = useRef(null), [uklad, setUklad] = useState(null), swieci = useRef(null);
  swieci.current = naSwiatlo;
  // w windzie do pokazu plan jedzie razem ze ścianą, już tylko do patrzenia
  const ostatnia = useRef(null), zywa = tablica;
  if (tablica) ostatnia.current = tablica; else if (krok !== "pokaz") ostatnia.current = null;
  tablica = tablica || ostatnia.current;
  const zapis = tablica ? tablica.lista.map((e) => `${e.klucz}:${e.stala ? e.tekst : ""}`).join("|") + (tablica.obrys || "") : "", bylo = useRef(zapis);
  useEffect(() => {
    const poz = dom.current.parentElement, zdejmij = () => { for (const n of ["pointerdown", "keydown"]) window.removeEventListener(n, pomin, true); };
    const pomin = (e) => { if (!e.repeat) scena.current.pomin(); };
    const s = scena.current = budScena(plotno.current, dom.current, (u) => {
      for (const [k, v] of Object.entries({ sale: u.sale, tresc: u.tresc, p: u.p, os: u.os, grunt: u.grunt, px: u.px, "dym-x": u.dym.x, "dym-w": u.dym.w, "dym-ogon": u.dym.ogon, "dym-d": u.dym.d, "sala-w": BUD_SALA.w * u.px, "sala-h": BUD_SALA.h * u.px, "sala-kx": u.kx, "sala-ky": u.ky })) poz.style.setProperty(`--${k}`, `${v}px`);
      if (u.siatka) delete poz.dataset.jednaSala; else poz.dataset.jednaSala = "";
      setUklad((b) => (b && ["px", "waski"].every((k) => b[k] === u[k]) && ["x", "y", "w", "h"].every((k) => b.tab[k] === u.tab[k]) ? b : { px: u.px, waski: u.waski, tab: u.tab }));
    }, (trwa) => {
      zdejmij();
      if (trwa) { poz.dataset.wchodzi = ""; setTimeout(() => { if ("wchodzi" in poz.dataset) for (const n of ["pointerdown", "keydown"]) window.addEventListener(n, pomin, true); }, 0); } else delete poz.dataset.wchodzi;
    }, (co) => swieci.current(co));
    s.stan({ widmo });
    s.odRazu(krok);
    return () => { zdejmij(); s.koniec(); };
  }, []);
  useEffect(() => { scena.current.stan({ krok, imie, lampki, prad, final, mowi, agenci, patrz, pokaz, nazwa, tablica, zapala }); },
    [krok, zapala, imie, lampki, prad, final, mowi, agenci, patrz && patrz.join(), pokaz && Object.values(pokaz).join(), nazwa, zapis]);
  // zapalanie światła: Enter, spacja, Escape albo dotknięcie sceny przeskakuje na koniec; górny pasek działa jak zawsze
  useEffect(() => {
    if (!zapala || krok !== "witaj") return undefined;
    const pomin = (e) => {
      if (e.type === "keydown" ? e.repeat || !["Enter", " ", "Escape"].includes(e.key) : e.target.closest && e.target.closest(".j-poz-gora")) return;
      e.preventDefault(); e.stopPropagation(); scena.current.swieci();
    };
    const t = setTimeout(() => { for (const n of ["pointerdown", "keydown"]) window.addEventListener(n, pomin, true); }, 0);
    return () => { clearTimeout(t); for (const n of ["pointerdown", "keydown"]) window.removeEventListener(n, pomin, true); };
  }, [zapala, krok]);
  useEffect(() => { if (zapis.length > bylo.current.length) scena.current.pisze(); bylo.current = zapis; }, [zapis]);
  return html`<div class="j-bud" ref=${dom}><canvas ref=${plotno} aria-hidden="true"></canvas>${tablica && uklad && html`<${Tablica} ...${tablica} uklad=${uklad} martwa=${!zywa}/>`}${children}</div>`;
}

// tekst na tablicy: prawdziwy tekst krojem markera, w miejscach z budPlan; kreski i rysunki maluje scena pod spodem.
// Wiersze łamie budPlan, więc czytnik ekranu dostaje całą odpowiedź osobno, a widać ją też w podpowiedzi.
const budDotyk = () => !!window.matchMedia && !window.matchMedia("(hover: hover)").matches;
function Tablica({ imie, lista, obrys, napisy, zdejmij, martwa = false, uklad: { px, waski, tab } }) {
  const [rozwin, setRozwin] = useState(false);
  const plan = budPlan(imie, lista, tab.w, tab.h, waski, { px, dotyk: budDotyk() }), im = plan.imie, dodatki = lista.filter((e) => !e.stala), stos = plan.reszta > 0;
  const miejsce = (x, y, w, h) => ({ left: `${x * px}px`, top: `${y * px}px`, width: `${w * px}px`, height: h ? `${h * px}px` : undefined });
  const pismo = (firet, wiersz) => ({ fontSize: `${firet * px}px`, lineHeight: `${wiersz * px}px` });
  const tresc = (e) => html`<b title=${e.pelny || e.tekst}><span class="j-sr">${e.pelny || e.tekst}</span>${(e.linie || [e.tekst]).map((l, i) => html`<span key=${i} aria-hidden="true">${l}</span>`)}</b>`;
  const wpis = (e) => (e.stala ? html`<div data-kartka=${e.rodzaj}>${!e.maly && html`<small style=${e.wys ? { height: `${e.wys * px}px`, lineHeight: `${e.wys * px}px` } : undefined}>${e.opis}</small>`}${tresc(e)}</div>`
    : html`<button type="button" data-kartka=${e.rodzaj} aria-label=${e.zdejmij} onClick=${() => zdejmij(e.klucz)}>${tresc(e)}<${Ikona} n="x" r=${14}/></button>`);
  return html`<div class="j-tab" inert=${martwa} aria-hidden=${martwa || undefined} style=${{ left: `${tab.x * px}px`, top: `${tab.y * px}px`, width: `${tab.w * px}px`, height: `${tab.h * px}px`, ...pismo(plan.firet, plan.wiersz) }}>
    <ul aria-label=${napisy.sciana}>
      <li key="imie" class="j-tab-imie" style=${{ ...miejsce(im.x - 2, im.y, im.w + 4), ...pismo(im.firet, im.h) }}><b title=${imie}>${im.napis}</b></li>
      ${!rozwin && plan.wezly.map((e) => html`<li key=${`${e.klucz}:${e.stala ? e.tekst : ""}`} class=${cx(e.maly && "is-maly")} style=${{ ...miejsce(e.x, e.y, e.w, e.h), "--dx": `${e.dx * px}px`, "--kolor": `var(--tab-${e.kolor})` }}>${wpis(e)}</li>`)}
      ${stos && html`<li key="stos" class="j-tab-stos" style=${waski || rozwin ? { right: "6px", top: "6px" } : miejsce(...plan.resztaXY, 24)}><button type="button" aria-expanded=${rozwin} aria-label=${rozwin ? napisy.mniej : napisy.wiecej} onClick=${() => setRozwin(!rozwin)}>${rozwin ? html`<${Ikona} n="x" r=${16}/>` : `+${plan.reszta}`}</button></li>`}
      ${rozwin && stos && html`<li key="lista" class="j-tab-lista"><ul>${(waski ? lista : dodatki).map((e) => html`<li key=${e.klucz}>${wpis(e)}</li>`)}</ul></li>`}
    </ul>${obrys && html`<p class="j-tab-obrys">${obrys}</p>`}</div>`;
}

Zasoby.daj({ Budynek, Napis, Rysunek });
