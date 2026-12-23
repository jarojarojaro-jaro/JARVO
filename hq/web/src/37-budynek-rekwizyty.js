// Rekwizyty sceny 16-bit w siatce postaci (1 piksel rysunku = 1 piksel Jarva). Rzeczy z prostych brył rysuje kod: każda ma
// ciemny obrys, 3–5 odcieni na materiał, światło z lewej z góry, odblask i cień. BUD_REKWIZYTY to atlas (WebP bez strat)
// na rysunki z PNG w hq/web/postac/rekwizyty/; pola: nazwa → [x, y, szerokość, wysokość].
const BUD_REKWIZYTY = { obraz: "data:image/webp;base64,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", pola: {"sala-film":[0,0,140,118],"sala-komputer":[140,0,140,118],"sala-research":[280,0,140,118],"sala-strona":[0,118,140,118],"dom-1-noc":[140,118,66,112],"dom-1-swit":[206,118,66,112],"regal":[272,118,60,104],"latarnia-noc":[332,118,26,102],"latarnia-swit":[358,118,26,102],"dom-0-noc":[384,118,60,90],"dom-0-swit":[444,118,60,90],"drzewo-noc":[0,236,60,84],"drzewo-swit":[60,236,60,84],"dom-2-noc":[120,236,42,76],"dom-2-swit":[162,236,42,76],"roslina":[204,236,40,66],"krzeslo":[244,236,30,52],"roslina-jasna":[274,236,34,52],"plakat-gory":[308,236,34,44],"zbiornik-noc":[342,236,24,42],"zbiornik-swit":[366,236,24,42],"rolki":[390,236,26,40],"plakat-jarvo":[416,236,28,38],"globus":[444,236,26,36],"plakat-kafle":[470,236,30,36],"biurko":[0,320,96,34],"monitor":[96,320,36,32],"chmura-noc":[132,320,56,26],"chmura-swit":[188,320,56,26],"lampka":[244,320,26,26],"skrzynia":[270,320,40,26],"puszki":[310,320,38,18],"hydrant":[348,320,13,17],"kubek":[361,320,12,12]} };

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

// ---------------------------------------------------------------- zespół: ta sama rodzina co Jarvo, każdy w swojej kurtce i z rzeczą od swojej pracy
const BUD_OBRAZKI = [                          // plakat na ścianie pokoju: czym się tu pracuje
  "...../..#../.###./#####/.....", "#..../##.../###../##.../#....", "####./#..#./####./#..../#....", ".###./#...#/#...#/.###./....#",
  "....#/..#.#/#.#.#/#.#.#/.....", ".#.#./#####/#####/.###./..#..", ".#.../#..../.#.#./....#/...#.", "#####/#.#.#/#####/#.#.#/#####"];
const budOdcienie = (nr) => { const k = budKolor(BUD_KURTKI[nr % BUD_KURTKI.length]); return [budRazy(k, [118, 110, 132]), budRazy(k, [190, 184, 196]), k, budRazy(k, [290, 290, 290])]; };
// agent zza biurka: głowa 17 × 12 z anteną i ramiona; (x, y) = lewy brzeg głowy i linia blatu, dy = kiwnięcie w dół
function budAgent(B, x, y, nr, { jasno = true, dy = 0, oczy = true, macha = 0 } = {}) {
  const moc = jasno ? null : BUD_NOC, k = (c) => (moc ? budRazy(budK(c), moc) : budK(c)), [k0, k1, k2, k3] = budOdcienie(nr);
  const r = (a, b, w, h, c) => { const e = Math.min(h, y - b); if (e > 0) B.rect(a, b, w, e, k(c)); };
  const gy = y - 18 + dy, by = gy + 12;
  // tułów: ramiona, koszulka, zamek
  r(x + 1, by, 15, 7, "m0"); r(x, by + 2, 17, 6, "m0"); r(x + 2, by, 13, 8, k2); r(x + 1, by + 2, 15, 6, k2); r(x + 1, by + 2, 2, 6, k3); r(x + 13, by, 2, 8, k1); r(x + 15, by + 2, 1, 6, k0); r(x + 3, by + 3, 1, 5, k1); r(x + 7, by, 4, 8, "m1"); r(x + 6, by, 1, 8, k3); r(x + 11, by, 1, 8, k1); r(x + 7, by, 4, 1, "m0");
  if (macha) { const m = macha > 1 ? 1 : 0; r(x + 16, by - 4, 5, 7, "m0"); r(x + 17, by - 3, 3, 5, k2); r(x + 17 + m, by - 9, 5, 6, "m0"); r(x + 18 + m, by - 8, 3, 4, "w0"); }
  // głowa: kadłub z jaśniejszym lewym bokiem, ekran, słuchawki
  B.rect(x + 1, gy, 15, 12, k("m0")); B.rect(x, gy + 1, 17, 10, k("m0"));
  B.rect(x + 1, gy + 1, 15, 10, k("w1")); B.rect(x + 2, gy + 1, 13, 1, k("w0")); B.rect(x + 1, gy + 2, 1, 8, k("w3")); B.rect(x + 2, gy + 10, 13, 1, k("w3")); B.rect(x + 15, gy + 2, 1, 8, k("w2"));
  B.rect(x + 3, gy + 3, 11, 6, k("m1")); B.rect(x + 4, gy + 2, 9, 8, k("m1")); B.dot(x + 4, gy + 3, k("m5")); B.dot(x + 5, gy + 3, k("m4"));
  for (const [a, h1, h2] of [[x - 2, k3, k2], [x + 16, k2, k1]]) { B.rect(a, gy + 3, 3, 6, k("m0")); B.rect(a + (a < x ? 0 : 0), gy + 4, 2, 4, k(h2)); B.rect(a, gy + 4, 1, 3, k(h1)); }
  B.rect(x + 12, gy - 2, 1, 2, k("l1")); B.rect(x + 11, gy - 5, 3, 3, jasno ? "l3" : k("m5")); if (jasno) { B.dot(x + 11, gy - 5, "l4"); B.dot(x + 13, gy - 3, "l2"); }
  const o = jasno ? "l3" : k("l2");
  if (oczy) { B.rect(x + 5, gy + 4, 2, 4, o); B.dot(x + 9, gy + 4, o); B.dot(x + 10, gy + 4, o); B.dot(x + 10, gy + 5, o); B.dot(x + 11, gy + 5, o); B.dot(x + 10, gy + 6, o); B.dot(x + 11, gy + 6, o); B.dot(x + 9, gy + 7, o); B.dot(x + 10, gy + 7, o); }
  else { B.rect(x + 5, gy + 6, 3, 1, o); B.rect(x + 9, gy + 6, 3, 1, o); }
}
// rzecz od zawodu na blacie, 5 × 5: kubek, klucz, lupa, notes, pędzle, koperta, stos monet, książka, tarcza
const BUD_PRZYBORY = [".ccc./.crc#/.crc#/.crc./.ccc.", "m...m/mm.mm/.mmm./..m../..m..", ".www./w.b.w/wb..w/.www./....d", "ddddd/dwwwd/dw-wd/dwwwd/ddddd", "r.y.l/r.y.l/ddddd/.ddd./.ddd.",
  "...../wwwww/w-w-w/ww-ww/wwwww", "...../.yyy./yyyyy/.yyy./yyyyy", "..ggg/.gggg/.gwwg/.gggg/.gggg", "bbbbb/bbwbb/bwwwb/.bwb./..b.."];
const BUD_PRZYB_KOL = { c: "w1", r: "c4", m: "m7", w: "w0", b: "n4", d: "d3", "-": "m5", y: "y2", l: "l2", g: "l1", "#": "w3" };
function budPrzybor(B, x, y, nr, k) {
  BUD_PRZYBORY[nr % BUD_PRZYBORY.length].split("/").forEach((r, j) => [...r].forEach((c, i) => c !== "." && B.dot(x + i, y + j, k(BUD_PRZYB_KOL[c]))));
}
