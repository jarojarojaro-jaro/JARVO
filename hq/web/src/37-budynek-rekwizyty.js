// Rekwizyty sceny 16-bit w siatce postaci (1 piksel rysunku = 1 piksel Jarva). Rzeczy z prostych brył rysuje kod: każda ma
// ciemny obrys, 3–5 odcieni na materiał, światło z lewej z góry, odblask i cień. BUD_REKWIZYTY to atlas (WebP bez strat)
// na rysunki z PNG w hq/web/postac/rekwizyty/; pola: nazwa → [x, y, szerokość, wysokość].
const BUD_REKWIZYTY = { obraz: "", pola: {} };

// ---------------------------------------------------------------- materiały: każdy ma obrys, 3–5 odcieni, fakturę i światło z lewej z góry
// drewno: [ciemny słój, deska, jasny słój]; słoje wzdłuż deski, czasem sęk
function budDrewno(B, x, y, w, h, [lo, c, hi], ziarno = 1, pion = false) {
  const q = budLos(ziarno * 7919 + 13), dl = pion ? h : w, sz = pion ? w : h;
  const kr = (a, b, n, k) => { const e = Math.min(dl, a + n); if (e > Math.max(0, a)) { a = Math.max(0, a); pion ? B.rect(x + b, y + a, 1, e - a, k) : B.rect(x + a, y + b, e - a, 1, k); } };
  B.rect(x, y, w, h, c);
  for (let b = 0; b < sz; b++) for (let a = -Math.floor(q() * 30); a < dl;) { const n = 6 + Math.floor(q() * 26), k = q(); if (k < 0.36) kr(a, b, n, lo); else if (k > 0.8) kr(a, b, n, hi); a += n + 2 + Math.floor(q() * 14); }
  if (sz > 7) for (let k = 0; k < dl * sz / 900; k++) { const a = 5 + Math.floor(q() * (dl - 10)), b = 2 + Math.floor(q() * (sz - 5)); kr(a - 3, b - 1, 7, lo); kr(a - 4, b, 2, lo); kr(a - 1, b, 3, lo); kr(a + 3, b, 2, lo); kr(a - 3, b + 1, 7, lo); }
}
// płyta z fazą: obrys, dwa rzędy światła u góry i z lewej, cień u dołu i z prawej
function budPlyta(B, x, y, w, h, [lo2, lo, c, hi, hi2], obrys = "m0") {
  if (obrys) B.rect(x, y, w, h, obrys);
  const o = obrys ? 1 : 0;
  x += o; y += o; w -= 2 * o; h -= 2 * o;
  B.rect(x, y, w, h, c);
  B.rect(x, y, w, 2, hi); B.rect(x, y, 2, h, hi); B.rect(x, y, w, 1, hi2); B.rect(x, y, 1, h - 1, hi2);
  B.rect(x + 1, y + h - 2, w - 1, 2, lo); B.rect(x + w - 2, y + 1, 2, h - 1, lo); B.rect(x, y + h - 1, w, 1, lo2); B.rect(x + w - 1, y, 1, h, lo2);
}
// wgłębienie: odwrotnie niż płyta, cień pada od górnej krawędzi
function budWneka(B, x, y, w, h, [lo2, lo, c, hi]) {
  B.rect(x, y, w, h, c); B.rect(x, y, w, 2, lo); B.rect(x, y, 2, h, lo); B.rect(x, y, w, 1, lo2); B.rect(x, y, 1, h, lo2); B.rect(x + 1, y + h - 1, w - 1, 1, hi); B.rect(x + w - 1, y + 1, 1, h - 1, hi);
}
const budSruba = (B, x, y, c, hi, lo) => { B.rect(x, y, 3, 3, c); B.dot(x, y, hi); B.dot(x + 1, y, hi); B.dot(x + 2, y + 2, lo); B.dot(x + 1, y + 1, lo); };
// chropowaty tynk: rzadkie plamki o ton jaśniejsze i ciemniejsze
function budTynk(B, x, y, w, h, c, hi, lo, ziarno, gest = 90) {
  B.rect(x, y, w, h, c);
  const q = budLos(ziarno);
  for (let i = 0; i < w * h / gest; i++) { const a = x + Math.floor(q() * (w - 3)), b = y + Math.floor(q() * (h - 1)), k = q(); B.rect(a, b, 1 + Math.floor(q() * 3), 1, k < 0.5 ? hi : lo); }
}

// drzwi w stalowej ościeżnicy, 92 × 141 z ramą; (x, y) = lewy górny róg skrzydła, skrzydło 78 × 133
function budDrzwi(B, x, y) {
  const w = 78, h = 133;
  B.cien(x + w + 7, y - 2, 7, h + 2); B.cien(x + w + 14, y + 6, 3, h - 6, BUD_CIEN, (i, j) => (i + j) % 2 === 0);
  budPlyta(B, x - 7, y - 8, w + 14, h + 8, ["m2", "m3", "m4", "m5", "m7"]);
  B.rect(x - 4, y - 5, w + 8, h + 5, "m3"); B.rect(x - 3, y - 4, w + 6, h + 4, "m5"); B.rect(x - 3, y - 4, w + 6, 1, "m6"); B.rect(x - 3, y - 4, 1, h + 4, "m6");
  for (const [a, b] of [[x - 6, y + 18], [x - 6, y + 98], [x + w + 3, y + 18], [x + w + 3, y + 98]]) budSruba(B, a, b, "m6", "m7", "m2");
  B.rect(x - 1, y - 1, w + 2, h + 1, "m0");
  budDrewno(B, x, y, w, h, ["c2", "c3", "c3"], 5, true);
  B.rect(x, y, w, 2, "c5"); B.rect(x, y, 2, h, "c4"); B.rect(x, y, w, 1, "c6"); B.rect(x + w - 2, y + 1, 2, h, "c2"); B.rect(x + 2, y + 2, w - 4, 2, "c2");    // cień ościeżnicy
  for (const [a, b, c, d] of [[9, 11, 27, 46], [42, 11, 27, 46], [9, 72, 27, 40], [42, 72, 27, 40]]) {
    const X = x + a, Y = y + b;
    B.rect(X - 1, Y - 1, c + 2, d + 2, "c1"); B.rect(X - 1, Y + d, c + 2, 1, "c5"); B.rect(X + c, Y - 1, 1, d + 2, "c4");
    budDrewno(B, X, Y, c, d, ["c1", "c2", "c2"], a + b, true);
    B.rect(X, Y, c, 2, "c1"); B.rect(X, Y, 2, d, "c1");
    budPlyta(B, X + 5, Y + 5, c - 10, d - 10, ["c1", "c2", "c3", "c4", "c5"], null);
    budDrewno(B, X + 7, Y + 7, c - 14, d - 14, ["c2", "c3", "c3"], a * 3 + b, true);
  }
  // blacha dolna, zawiasy i klamka na długiej płytce
  budPlyta(B, x + 4, y + h - 15, w - 8, 12, ["m3", "m4", "m5", "m6", "m7"]);
  for (let i = 0; i < 9; i++) B.rect(x + 9 + i * 7, y + h - 11 + (i % 3), 5, 1, i % 2 ? "m6" : "m4");
  for (const b of [16, 62, 104]) { B.rect(x - 2, y + b, 4, 9, "m0"); B.rect(x - 1, y + b + 1, 2, 7, "m6"); B.rect(x - 1, y + b + 1, 1, 7, "m7"); }
  budPlyta(B, x + 66, y + 52, 8, 25, ["m3", "m4", "m5", "m6", "m7"]);
  B.rect(x + 68, y + 69, 3, 5, "m0"); B.rect(x + 69, y + 74, 1, 1, "m0"); B.cien(x + 57, y + 63, 14, 3);
  B.rect(x + 55, y + 57, 17, 6, "m0"); B.rect(x + 56, y + 58, 15, 4, "m6"); B.rect(x + 56, y + 58, 14, 1, "w0"); B.rect(x + 56, y + 59, 15, 1, "m7"); B.rect(x + 56, y + 61, 15, 1, "m4");
}
// okno w ścianie: rama ze szprosami, szkło z odbiciem i parapet; widok daje S
function budOkno(B, x, y, S, [s2, s1, s0, h1, h0]) {
  const { w, h } = S;
  B.cien(x + w + 8, y - 2, 6, h + 14); B.cien(x - 4, y + h + 15, w + 16, 4);
  budPlyta(B, x - 8, y - 8, w + 16, h + 16, [s2, s1, s0, h1, h0]);
  B.rect(x - 3, y - 3, w + 6, h + 6, s2); B.rect(x - 1, y - 1, w + 2, h + 2, "m0");
  for (let j = 0; j < h; j++) B.d.set(S.d.subarray(j * w, j * w + Math.min(w, B.w - x)), (y + j) * B.w + x);
  B.cien(x, y, w, 3); B.cien(x, y, 2, h);
  const sz = w >> 1, po = Math.round(h * 0.4);
  for (const [a, b, c, d] of [[x + sz - 2, y, 5, h], [x, y + po, w, 5]]) { B.rect(a, b, c, d, "m0"); B.rect(a + (c < 9 ? 1 : 0), b + (d < 9 ? 1 : 0), c < 9 ? 3 : c, d < 9 ? 3 : d, s0); B.rect(a + (c < 9 ? 1 : 0), b + (d < 9 ? 1 : 0), c < 9 ? 1 : c, d < 9 ? 1 : d, h1); }
  for (const [a, b, n] of [[6, 6, 16], [11, 5, 9], [sz + 8, po + 12, 20], [sz + 13, po + 12, 12]]) for (let k = 0; k < n; k++) { const i = x + a + n - k, j = y + b + k; if (i < x + w && j < y + h && i < B.w) B.d[j * B.w + i] = budRazy(B.d[j * B.w + i], [330, 330, 330]); }
  budPlyta(B, x - 12, y + h + 6, w + 24, 8, [s2, s1, s0, h1, h0]);
}

// lampa pod sufitem: kabel, oprawka, emaliowany klosz z odblaskiem i żarówka; y = dół żarówki
function budLampa(B, x, y) {
  B.rect(x - 1, 0, 3, y - 26, "m0"); B.rect(x, 0, 1, y - 26, "m4");
  budPlyta(B, x - 4, y - 28, 9, 8, ["m2", "m3", "m5", "m6", "m7"]);
  const pol = [5, 9, 12, 14, 16, 18, 19, 20, 21, 21];
  pol.forEach((r, j) => {
    const Y = y - 20 + j;
    B.rect(x - r - 1, Y, 2 * r + 3, 1, "m0"); B.rect(x - r, Y, 2 * r + 1, 1, "c4");
    B.rect(x - r, Y, Math.max(2, r >> 2), 1, "c5"); B.rect(x + Math.round(r * 0.35), Y, r - Math.round(r * 0.35) + 1, 1, "c3"); B.rect(x + Math.round(r * 0.75), Y, r - Math.round(r * 0.75) + 1, 1, "c2");
    if (j > 0 && j < 7) B.rect(x - Math.round(r * 0.62), Y, 2, 1, j < 4 ? "w0" : "c7");
  });
  B.rect(x - 5, y - 21, 11, 1, "m0");
  B.rect(x - 23, y - 10, 47, 3, "m0"); B.rect(x - 22, y - 9, 45, 1, "c2"); B.rect(x - 22, y - 9, 14, 1, "c5");
  B.rect(x - 7, y - 7, 15, 1, "m0"); B.rect(x - 7, y - 7, 15, 4, "y3"); B.rect(x - 6, y - 3, 13, 2, "y3"); B.rect(x - 4, y - 1, 9, 1, "y2"); B.rect(x - 5, y - 7, 9, 4, "w0"); B.rect(x + 6, y - 7, 2, 3, "y2");
}

// karton po przeprowadzce: klapy, taśma z połyskiem, nadruk ze strzałkami
function budSkrzynka(B, x, dol, w, h) {
  const y = dol - h;
  B.cien(x + w, y + 4, 5, h - 4); B.cienPod(x + (w >> 1) + 3, dol, (w >> 1) + 5, 3);
  B.rect(x, y, w, h, "m0"); budDrewno(B, x + 1, y + 1, w - 2, h - 2, ["d3", "d4", "d4"], w);
  B.rect(x + 1, y + 1, w - 2, 1, "d5"); B.rect(x + 1, y + 1, 1, h - 2, "d5"); B.rect(x + w - 3, y + 2, 2, h - 3, "d3"); B.rect(x + 1, y + h - 3, w - 2, 2, "d3"); B.rect(x + w - 2, y + 1, 1, h - 2, "d2");
  B.rect(x + 1, y + 7, w - 2, 1, "d2"); B.rect(x + 1, y + 8, w - 2, 1, "d5");
  const t = x + (w >> 1) - 4; B.rect(t, y + 1, 9, 14, "d5"); B.rect(t, y + 1, 1, 14, "d3"); B.rect(t + 8, y + 1, 1, 14, "d3"); B.rect(t + 2, y + 1, 2, 12, "w1"); B.rect(t, y + 14, 9, 1, "d3");
  for (const a of [x + 6, x + 13]) { B.rect(a + 1, dol - 11, 2, 6, "d1"); B.rect(a, dol - 10, 4, 1, "d1"); B.rect(a - 1, dol - 9, 1, 1, "d1"); B.rect(a + 4, dol - 9, 1, 1, "d1"); }
  B.rect(x + 5, dol - 4, 13, 1, "d1");
  if (w > 40) { B.rect(x + w - 17, dol - 13, 12, 9, "w1"); B.rect(x + w - 17, dol - 13, 12, 1, "w0"); B.rect(x + w - 15, dol - 11, 8, 1, "c4"); B.rect(x + w - 15, dol - 9, 6, 1, "m5"); B.rect(x + w - 15, dol - 7, 7, 1, "m5"); }
}

// liść: elipsa wzdłuż kierunku `kat` (radiany), jaśniejsza połowa od światła, nerw i obrys; `ciecia` = nacięcia monstery
function budLisc(B, x, y, kat, dl, sz, [ob, lo, c, hi], ciecia = 0) {
  const ux = Math.cos(kat), uy = Math.sin(kat), R = Math.ceil(dl + 3), pole = new Set(), px = [];
  for (let j = -R; j <= R; j++) for (let i = -R; i <= R; i++) {
    const u = (i * ux + j * uy) / dl, v = i * -uy + j * ux;
    if (u < 0 || u > 1) continue;
    let r = sz * Math.sin(Math.PI * u ** 0.62) + 0.4;
    if (ciecia && Math.abs(v) > sz * 0.3 && (u * ciecia + Math.abs(v) * 0.06) % 1 < 0.24) continue;
    if (Math.abs(v) > r) continue;
    const gora = v * (ux >= 0 ? 1 : -1) < 0;
    px.push([i, j, Math.abs(v) < 0.6 ? (u < 0.85 ? hi : c) : gora ? (Math.abs(v) > r - 1.4 ? hi : c) : Math.abs(v) > r - 1.5 ? lo : (i + j) % 5 === 0 ? lo : c]);
    pole.add(i * 1000 + j);
  }
  for (const [i, j] of px) for (const [a, b] of [[1, 0], [-1, 0], [0, 1], [0, -1]]) if (!pole.has((i + a) * 1000 + j + b)) B.dot(x + i + a, y + j + b, ob);
  for (const [i, j, k] of px) B.dot(x + i, y + j, k);
}
const BUD_ZIELEN = ["m0", "l0", "l1", "l2"], BUD_ZIELEN2 = ["m0", "0F2410", "l0", "l1"];
// doniczka: stożek z rantem i ziemią; [cień, ciemny, kolor, jasny, odblask]
function budDonica(B, x, dol, w, h, [lo2, lo, c, hi, hi2]) {
  B.cienPod(x + 3, dol, (w >> 1) + 4, 3);
  for (let j = 0; j < h; j++) {
    const r = Math.round((w >> 1) - (j / h) * w * 0.14), y = dol - h + j;
    B.rect(x - r - 1, y, 2 * r + 3, 1, "m0"); B.rect(x - r, y, 2 * r + 1, 1, c); B.rect(x - r, y, Math.round(r * 0.4), 1, hi); B.rect(x - r + 2, y, 1, 1, hi2); B.rect(x + Math.round(r * 0.35), y, r - Math.round(r * 0.35) + 1, 1, lo); B.rect(x + Math.round(r * 0.8), y, r - Math.round(r * 0.8) + 1, 1, lo2);
  }
  const r = (w >> 1) + 1; B.rect(x - r, dol - 1, 0, 0, "m0"); B.rect(x - r, dol, 2 * r - 1, 1, "m0");
  B.rect(x - r - 1, dol - h - 3, 2 * r + 3, 5, "m0"); B.rect(x - r, dol - h - 2, 2 * r + 1, 3, c); B.rect(x - r, dol - h - 2, r, 1, hi2); B.rect(x + (r >> 1), dol - h - 2, r - (r >> 1) + 1, 3, lo); B.rect(x - r, dol - h, 2 * r + 1, 1, lo);
}
function budMonstera(B, x, dol, donica = ["w4", "w3", "w2", "w1", "w0"]) {
  budDonica(B, x, dol, 22, 17, donica);
  const g = dol - 20, liscie = [[-0.35, 25, 9, 20], [-2.75, 24, 9, 22], [-1.15, 28, 10, 30], [-2.05, 27, 10, 34], [-0.75, 25, 9, 38], [-2.5, 22, 8, 42], [-1.55, 26, 10, 46]];
  for (const [k, , , h] of liscie) { const bx = x + Math.cos(k) * 7, by = g - h; B.line(x, g + 1, Math.round(bx), Math.round(by), "m0", 3); B.line(x, g + 1, Math.round(bx), Math.round(by), "l1", 1); }
  liscie.forEach(([k, dl, sz, h], i) => budLisc(B, Math.round(x + Math.cos(k) * 7), g - h, k + (k > -1.57 ? 0.35 : -0.35), dl, sz, i < 2 ? BUD_ZIELEN2 : BUD_ZIELEN, 5));
}
// gaśnica na uchwycie; y = dół butli
function budGasnica(B, x, y) {
  B.cien(x + 13, y - 32, 5, 34);
  B.rect(x + 1, y - 31, 12, 32, "m0"); B.rect(x, y - 28, 14, 28, "m0");
  B.rect(x + 1, y - 28, 12, 27, "c4"); B.rect(x + 2, y - 30, 10, 2, "c4"); B.rect(x + 2, y - 28, 2, 26, "c5"); B.rect(x + 4, y - 27, 1, 22, "c7"); B.rect(x + 9, y - 29, 3, 28, "c3"); B.rect(x + 12, y - 28, 1, 27, "c2"); B.rect(x + 1, y - 3, 12, 2, "c2");
  B.rect(x + 1, y - 20, 12, 9, "w1"); B.rect(x + 1, y - 20, 12, 1, "w3"); B.rect(x + 3, y - 18, 5, 1, "c4"); B.rect(x + 3, y - 16, 8, 1, "m5"); B.rect(x + 3, y - 14, 6, 1, "m5"); B.rect(x + 10, y - 19, 3, 8, "w3");
  B.rect(x + 4, y - 36, 6, 6, "m0"); B.rect(x + 5, y - 35, 4, 5, "m6"); B.rect(x + 5, y - 35, 1, 5, "m7");
  B.rect(x + 1, y - 39, 13, 4, "m0"); B.rect(x + 2, y - 38, 11, 1, "m5"); B.rect(x + 2, y - 38, 5, 1, "m7");
  B.line(x + 10, y - 33, x + 15, y - 30, "m0", 2); B.line(x + 15, y - 30, x + 16, y - 14, "m0", 2); B.rect(x + 14, y - 14, 4, 6, "m0"); B.rect(x + 15, y - 13, 1, 4, "m5");
}
// stojący wieszak: drążek, haki, kurtka i czapka z daszkiem
function budWieszak(B, x, dol) {
  const g = dol - 104;
  B.cienPod(x + 5, dol, 17, 3);
  for (const [a, b] of [[-14, 0], [14, 0]]) { B.line(x, dol - 12, x + a, dol - 2, "m0", 4); B.line(x, dol - 12, x + a, dol - 2, "d2", 2); }
  B.rect(x - 2, g, 5, 104, "m0"); B.rect(x - 1, g, 3, 103, "d2"); B.rect(x - 1, g, 1, 103, "d4"); B.rect(x + 1, g, 1, 103, "d1");
  B.disc(x, g - 1, 4.4, "m0"); B.disc(x, g - 1, 3.4, "d3"); B.rect(x - 2, g - 3, 2, 2, "d5");
  for (const s of [-1, 1]) { B.line(x, g + 14, x + s * 11, g + 8, "m0", 3); B.line(x, g + 14, x + s * 11, g + 8, "m6", 1); B.disc(x + s * 12, g + 7, 2.4, "m0"); B.disc(x + s * 12, g + 7, 1.4, "m7"); }
  // kurtka robocza: spadziste ramiona, rękawy ze ściągaczem, zamek i kołnierz
  const kx = x + 13, ky = g + 9;
  B.cien(kx + 11, ky + 10, 6, 36);
  for (let j = 0; j < 47; j++) {
    const Y = ky + j, r = j < 9 ? 4 + j : j < 39 ? 13 : 9;          // z rękawami do 39 rzędu
    B.rect(kx - r - 1, Y, 2 * r + 3, 1, "m0"); B.rect(kx - Math.min(r, 8), Y, 2 * Math.min(r, 8) + 1, 1, "n3");
    if (r > 8) for (const s of [-1, 1]) {
      const a = s < 0 ? kx - r : kx + 9, d = r - 8;
      B.rect(a, Y, d, 1, j > 34 ? "n1" : s < 0 ? "n4" : "n2"); if (s < 0 && d > 2) B.rect(a + d - 2, Y, 2, 1, j > 34 ? "n1" : "n3"); if (j > 10 && j < 34 && j % 8 < 2) B.rect(a + (j % 3), Y, 2, 1, s < 0 ? "n3" : "n1");
      if (j > 11) B.rect(kx + s * 9, Y, 1, 1, "n0");
    }
    if (j > 4) { B.rect(kx, Y, 1, 1, j % 2 ? "m7" : "m5"); B.rect(kx + 1, Y, 1, 1, "n1"); B.rect(kx + 5, Y, 4, 1, "n2"); B.rect(kx - 8, Y, 1, 1, "n4"); }
    if (j > 12 && j % 9 < 2) B.rect(kx - 6 + (j % 4), Y, 4, 1, "n2");
    if (j > 41) for (let i = -8; i < 9; i += 2) B.rect(kx + i, Y, 1, 1, "n1");
  }
  B.rect(kx - 10, ky + 47, 21, 1, "m0"); B.rect(kx - 6, ky + 27, 5, 1, "n1"); B.rect(kx + 3, ky + 27, 5, 1, "n1"); B.rect(kx + 3, ky + 14, 5, 2, "l3");
  B.rect(kx - 6, ky - 1, 13, 5, "m0"); B.rect(kx - 5, ky, 5, 3, "n2"); B.rect(kx + 1, ky, 5, 3, "n2"); B.rect(kx - 5, ky, 5, 1, "n4"); B.rect(kx - 1, ky, 3, 3, "m1");
  // czapka
  const cy = g + 3;
  B.rect(x - 18, cy, 13, 9, "m0"); B.rect(x - 17, cy - 1, 11, 1, "m0"); B.rect(x - 17, cy + 1, 11, 7, "c4"); B.rect(x - 16, cy, 9, 1, "c5"); B.rect(x - 17, cy + 1, 3, 4, "c5"); B.rect(x - 9, cy + 1, 3, 7, "c3");
  B.rect(x - 24, cy + 7, 13, 4, "m0"); B.rect(x - 23, cy + 8, 11, 1, "c5"); B.rect(x - 23, cy + 9, 11, 1, "c2"); B.rect(x - 13, cy + 3, 3, 2, "l3");
}
