// Piętro „co umiemy” w pierwszym spotkaniu (docs/HQ.md „Pierwsze spotkanie”, pakiet „budynek”, scena w 37-budynek.js):
// cztery pokoje zespołu, w każdym na dużym ekranie jedna praca od początku do gotowego wyniku. Pokój bez ekranu to
// rekwizyt „sala-…” z atlasu, a ekran to czysta funkcja postępu p (0..1), więc długość sceny idzie za nagraniem, a wynik
// (p = 1) stoi dalej bez liczenia klatek. p < 0 = w pokoju ciemno, nikt jeszcze nie pracuje.

const BUD_SALA = { w: 140, h: 118, ex: 16, ey: 9, ew: 108, eh: 62 };     // pokój i miejsce ekranu w pokoju
const BUD_SALE = [["sala-strona", 0], ["sala-film", 3], ["sala-research", 6], ["sala-komputer", -1]];      // rysunek pokoju i kto pracuje (-1 = komputer sam)

// gdzie stoją pokoje: na szerokim ekranie 2 × 2 przy prawym brzegu z windą po lewej, na węższym jeden obok Jarva
function budSaleUklad(W, H, szeroko) {
  const { w, h } = BUD_SALA, gy = H - BUD_PODLOGA, dol = gy - h - 2, kx = w + 5, ky = h + 5, siatka = szeroko && W >= 590;
  const x = siatka ? W - 2 * w - 5 - Math.max(6, Math.min(44, Math.round((W - 590) / 3) + 6)) : szeroko ? W - w - 24 : Math.max(74, Math.min(W - w - 2, Math.round((W - w - 74) / 2) + 74));
  // [x, y] pokoju; gdy mieści się jeden, widać tylko ten, o którym mowa
  const miejsce = (i, teraz = i) => (siatka ? [x + (i % 2) * kx, dol - (i < 2 ? ky : 0)] : i === teraz ? [x, dol] : null);
  return { x, dol, kx, ky, robot: x - (szeroko ? 86 : 76), siatka, miejsce, gora: siatka ? dol - ky : dol };
}
function budPokazPietro(W, H, sale) {
  const B = budPlansza(W, H), gy = H - BUD_PODLOGA, f = gy - BUD_GLAB, { w, h } = BUD_SALA, sw = sale.siatka ? 2 * w + 5 : w;
  // przekrój budynku: mur z dużych pustaków
  B.rect(0, 0, W, H, "m2");
  const q = budLos(6);
  for (let y = f % 16 - 16, k = 0; y < f; y += 16, k++) for (let x = -(k % 2) * 18; x < W; x += 36) { const v = q(); B.rect(x + 1, y + 1, 35, 15, v < 0.2 ? "1C2435" : v < 0.3 ? "141A26" : "m2"); B.rect(x + 1, y + 1, 35, 1, "m3"); B.rect(x + 1, y + 1, 1, 15, "m3"); B.rect(x, y, 36, 1, "m0"); B.rect(x, y, 1, 16, "m0"); if (v > 0.7) { B.rect(x + 6 + (v * 90 | 0) % 20, y + 7, 4, 1, "m3"); B.rect(x + 9 + (v * 70 | 0) % 18, y + 11, 2, 1, "m1"); } }
  B.cien(0, f - 14, W, 14); budPlyta(B, -2, f - 6, W + 4, 7, ["m0", "m1", "m2", "m3", "m4"]);
  budPodloga(B, ["m1", "m3", "m4", "m5"], ["m1", "m3", "m6", "m4"]);
  if (sale.siatka) {                           // szyb windy: Jarvo jeździ między rzędami pokojów
    const x = sale.robot - 9;
    B.rect(x, 0, 90, f, "m0"); B.rect(x + 1, 0, 88, f, "m1"); B.dith(x + 1, 0, 88, f, "m2", (i, j) => 0.55 - Math.abs(i - x - 45) / 60);
    for (let y = f % 28; y < f; y += 28) { B.rect(x + 9, y, 72, 3, "m0"); B.rect(x + 9, y, 72, 1, "m3"); }
    for (const a of [2, 81]) { B.rect(x + a, 0, 7, f, "m0"); B.rect(x + a + 1, 0, 5, f, "m4"); B.rect(x + a + 1, 0, 1, f, "m6"); B.rect(x + a + 5, 0, 1, f, "m2"); for (let y = f % 14; y < f; y += 14) { B.rect(x + a + 1, y, 5, 2, "m2"); B.dot(x + a + 3, y + 7, "m7"); B.dot(x + a + 3, y + 8, "m1"); } }
  }
  // stalowa rama pokojów z nitami
  const X = sale.x, Y = sale.gora, hh = gy - Y;
  B.cien(X - 6 + sw + 12, Y, 6, hh - BUD_GLAB);
  budPlyta(B, X - 6, Y - 8, sw + 12, hh + 6, ["m2", "m3", "m4", "m5", "m7"]);
  for (let a = X; a < X + sw; a += 20) budSruba(B, a, Y - 6, "m6", "m7", "m2");
  for (let b = Y + 8; b < gy - 12; b += 24) { budSruba(B, X - 4, b, "m6", "m7", "m2"); budSruba(B, X + sw + 1, b, "m6", "m7", "m2"); }
  for (let i = 0; i < (sale.siatka ? 4 : 1); i++) { const [a, b] = sale.miejsce(i); B.rect(a - 1, b - 1, w + 2, h + 2, "m0"); }
  return B;
}

const budE = (p, a, b) => { const t = (p - a) / (b - a); return t <= 0 ? 0 : t >= 1 ? 1 : t * t * (3 - 2 * t); };
const budLin = (p, a, b) => Math.max(0, Math.min(1, (p - a) / (b - a)));

// kursor 12 × 17, kółko kliknięcia i zielona pieczątka gotowej pracy (wyskakuje i staje)
const BUD_KURSOR = ["##.........", "#l#........", "#Ll#.......", "#Lll#......", "#Llll#.....", "#Lllll#....", "#Llllll#...", "#Lllllll#..", "#Llllllll#.", "#Llllllddd#", "#Lllll#####", "#Ld#dl#....", "#d#.#dl#...", "##..#dl#...", ".....##...."];
const BUD_KURSOR_KOL = { "#": "m0", l: "l3", L: "l4", d: "l2" };
function budKursor(R, x, y, klik) {
  if (klik > 0 && klik < 1) {
    const r = 4 + klik * 8;
    for (let k = 0; k < 28; k++) R.dot(Math.round(x + Math.cos(k * 0.2244) * r), Math.round(y + Math.sin(k * 0.2244) * r), klik < 0.6 || k % 2 ? "c4" : "c6");
  }
  const d = klik > 0 && klik < 0.5 ? 1 : 0;
  BUD_KURSOR.forEach((r, j) => [...r].forEach((c, i) => c !== "." && R.dot(Math.round(x) + i + d, Math.round(y) + j + d, BUD_KURSOR_KOL[c])));
}
function budPieczatka(R, x, y, q) {
  if (q <= 0) return;
  const d = q < 0.5 ? 2 : 0;
  R.cien(x - d + 2, y - d + 2, 17 + d * 2, 15 + d * 2);
  budPlyta(R, x - d, y - d, 17 + d * 2, 15 + d * 2, ["l1", "l2", "l3", "l3", "l4"]);
  for (const [i, j] of [[4, 7], [5, 8], [6, 9], [7, 10], [8, 9], [9, 8], [10, 7], [11, 6], [12, 5]]) R.rect(x + i, y + j - 2, 1, 3, "m0");
}
const budPtaszek = (R, x, y, c) => { for (const [a, b] of [[2, 5], [3, 6], [4, 7], [5, 6], [6, 5], [7, 4], [8, 3]]) R.rect(x + a, y + b, 1, 2, c); };
const budKreski = (R, x, y, w, h, c) => { for (let k = 0; k < w; k += 3) { R.rect(x + k, y, Math.min(2, w - k), 1, c); R.rect(x + k, y + h - 1, Math.min(2, w - k), 1, c); } for (let k = 0; k < h; k += 3) { R.rect(x, y + k, 1, Math.min(2, h - k), c); R.rect(x + w - 1, y + k, 1, Math.min(2, h - k), c); } };
// wiersze tekstu: ciemniejszy środek słów, przerwy między słowami, `ile` 0..1 = ile już napisane
function budWiersze(R, x, y, szer, ile, c = "m5", co = 4, ziarno = 1) {
  const q = budLos(ziarno * 31 + 7), razem = szer.reduce((a, b) => a + b, 0);
  let zost = razem * ile;
  szer.forEach((w, i) => { const e = Math.min(w, Math.round(zost)); zost -= w; for (let a = 0; a < e;) { const s = Math.min(e - a, 3 + Math.floor(q() * 7)); R.rect(x + a, y + i * co, s, 2, c); a += s + 2; } });
}
// napis, który mieści się w szerokości: całość, węższe litery, potem samo słowo („Pizzeria Kometa” = „Kometa”, bo rodzaj
// lokalu nic nie mówi); null = krój nie ma tych znaków albo za długi
const BUD_RODZAJE = /^(pizzeria|restauracja|kawiarnia|cukiernia|piekarnia|bar|bistro|salon|studio|sklep|firma|gabinet|biuro|kancelaria|warsztat|hotel|fryzjer|the|cafe|restaurant|bakery|shop)\s+/i;
function budZmiesc(tekst, maks) {
  const caly = String(tekst || "").trim(), slowo = caly.replace(BUD_RODZAJE, "").split(/\s+/)[0];
  return [budNapis(caly), budNapis(caly, true), budNapis(slowo), budNapis(slowo, true)].find((n) => n && n.w > 0 && n.w <= maks) || null;
}
// widok ze wzgórzami i słońcem; `s` = wysokość słońca 0..1
function budWidok(w, h, s) {
  const S = budPlansza(w, h);
  S.vgrad(0, h, ["c2", "c3", "c4", "c5", "c6", "c7", "c8"]);
  const sx = Math.round(w * 0.64), sy = Math.round(h * (1.05 - 0.62 * s)), r = Math.max(4, Math.round(h * 0.2));
  S.disc(sx, sy, r + 2, "c7"); S.disc(sx, sy, r, "c8"); S.disc(sx - 1, sy - 1, r - 1.6, "w0");
  for (let i = 0; i < w; i++) {
    const a = Math.round(h * 0.34 + Math.sin(i / 8 + 1) * h * 0.1 + (i % 7 < 2 ? 1 : 0)), b = Math.round(h * 0.19 + Math.sin(i / 11 + 4) * h * 0.09);
    S.rect(i, h - a, 1, a, "c1"); S.rect(i, h - a, 1, 1, "c3"); S.rect(i, h - b, 1, b, i % 9 < 5 ? "l1" : "l0"); S.rect(i, h - b, 1, 2, "l2"); S.rect(i, h - b, 1, 1, i % 5 ? "l2" : "l3");
  }
  return S;
}
const budWklej = (R, S, x, y, ile = 1) => R.wklej(S, x, y, { gest: ile });
const budRama = (R, x, y, w, h, c) => { R.rect(x, y, w, 1, c); R.rect(x, y + h - 1, w, 1, c); R.rect(x, y, 1, h, c); R.rect(x + w - 1, y, 1, h, c); };
// guzik z fazą; wcisk = piksel niżej, bez cienia
function budGuzik(R, x, y, w, h, [lo, c, hi], wcisk) {
  const d = wcisk ? 1 : 0;
  if (!wcisk) R.cien(x + 1, y + h, w, 1);
  R.rect(x, y + d, w, h - d, "m0"); R.rect(x + 1, y + 1 + d, w - 2, h - 2 - d, c); if (!wcisk) { R.rect(x + 1, y + 1, w - 2, 1, hi); R.rect(x + 1, y + h - 3, w - 2, 2, lo); }
}

// 1. pusta przeglądarka → szkic z kresek → gotowa strona z nazwą, obrazem i przyciskiem, który już działa
function budPokazStrona(R, p, t, { nazwa }) {
  const w = R.w, h = R.h, tlo = budLin(p, 0.18, 0.26);
  R.rect(0, 0, w, h, "w0");
  if (tlo) { const T = budPlansza(w, h - 21); T.rect(0, 0, w, h, "c8"); T.dith(0, 0, w, h, "c7", (i, j) => i / w * 0.9 - 0.3 + j / h * 0.5); for (const [r, c] of [[23, "FFCBA0"], [17, "FFE3C4"], [11, "w1"]]) T.disc(82, 20, r, c); budWklej(R, T, 0, 21, tlo); }
  // pasek przeglądarki z adresem
  R.rect(0, 0, w, 10, "m4"); R.rect(0, 0, w, 1, "m6"); R.rect(0, 9, w, 1, "m0");
  ["c5", "y2", "l3"].forEach((c, i) => { R.rect(3 + i * 5, 3, 4, 4, "m0"); R.rect(4 + i * 5, 4, 2, 2, c); R.dot(4 + i * 5, 4, "w0"); });
  R.rect(21, 2, 74, 6, "m0"); R.rect(22, 3, 72, 4, "m2"); const adres = Math.round(budLin(p, 0.03, 0.13) * 42);
  R.rect(24, 4, 2, 2, "l3"); for (let x = 0; x < adres; x += 4) R.rect(28 + x, 4, Math.min(3, adres - x), 2, x < 10 ? "m6" : "w1");
  if (p < 0.13 && (t / 220 | 0) % 2) R.rect(29 + adres, 3, 1, 4, "l3");
  R.rect(99, 3, 5, 1, "m6"); R.rect(99, 5, 5, 1, "m6"); R.rect(99, 7, 5, 1, "m6");
  // szkic: ramki z kresek w miejscach, które zaraz się wypełnią
  const szkic = [[4, 12, 9, 7, 0.16], [4, 22, 100, 14, 0.26], [58, 37, 46, 23, 0.42], [4, 39, 48, 8, 0.56], [4, 49, 34, 11, 0.68]];
  szkic.forEach(([x, y, a, b, gotowe], i) => { if (p > 0.1 + i * 0.025 && p < gotowe + 0.05) budKreski(R, x, y, a, b, "w4"); });
  const logo = budE(p, 0.16, 0.22);
  if (logo) {
    R.rect(0, 10, w, 11, "w0"); R.rect(0, 20, w, 1, "w3"); R.rect(4, 12, 7, 7, "m0"); R.rect(5, 13, 5, 5, "c4"); R.rect(5, 13, 5, 1, "c6"); R.rect(7, 15, 2, 2, "w0");
    [52, 66, 80].forEach((x, i) => R.rect(x, 15, Math.round(10 * budLin(p, 0.17 + i * 0.02, 0.23 + i * 0.02)), 2, "m5")); R.rect(94, 12, 10, 7, "m0"); R.rect(95, 13, 8, 5, "m4"); R.rect(97, 15, 4, 1, "l3");
  }
  const n = budZmiesc(nazwa, 98), pisz = budLin(p, 0.26, 0.4);
  if (n) for (const [c, d] of [["c5", 1], ["m0", 0]]) for (const [a, b, d2] of n.rz) { const e = Math.min(d2, Math.round(n.w * pisz) - a); if (e > 0) R.rect(5 + a + d, 21 + b + d, e, 1, c); }
  else for (const [y, a] of [[25, 80], [31, 54]]) R.rect(5, y, Math.round(a * pisz), 4, "m1");
  const ob = budLin(p, 0.42, 0.58);
  if (ob) { if (ob >= 1) R.cien(60, 39, 46, 23); budWklej(R, budWidok(46, 23, budE(p, 0.44, 0.7)), 58, 37, ob); if (ob >= 1) { budRama(R, 58, 37, 46, 23, "m0"); budRama(R, 59, 38, 44, 21, "w0"); } }
  budWiersze(R, 5, 38, [46, 38], budLin(p, 0.56, 0.68), "m4", 4, 3);
  const g = budLin(p, 0.68, 0.74), wcisk = p > 0.87 && p < 0.91, klikniety = p >= 0.87;
  if (g) {
    const d = g < 0.5 ? 1 : 0;
    budGuzik(R, 5 - d, 48 - d, 34 + d * 2, 12 + d * 2, klikniety ? ["l2", "l3", "l4"] : ["c3", "c4", "c6"], wcisk);
    const y = 53 + (wcisk ? 1 : 0), c = klikniety ? "m0" : "w0"; budWiersze(R, 10, y, [17], 1, c, 4, 9); R.rect(30, y - 1, 2, 1, c); R.rect(31, y, 2, 2, c); R.rect(30, y + 2, 2, 1, c);
  }
  const k = budE(p, 0.76, 0.86);
  if (k) budKursor(R, 100 - 74 * k, 62 - 8 * k, budLin(p, 0.87, 0.95));
  budPieczatka(R, 40, 46, budLin(p, 0.93, 0.98));
}

// 2. ujęcia z kosza wskakują na oś, dochodzą napisy i dźwięk, głowica jedzie, a podgląd gra kolejne ujęcia
const BUD_UJECIA = [[3, 21, ["c2", "c4", "c6"]], [24, 19, ["l0", "l1", "l2"]], [43, 23, ["n2", "n4", "n5"]], [66, 16, ["m4", "m6", "m7"]], [82, 23, ["y1", "y2", "y3"]]];      // x na osi, długość, kolory
const BUD_MACHA = 1;                           // kto macha do kamery
function budUjecie(S, nr, u, t, nazwa) {
  const { w, h } = S;
  if (nr === 0) { budWklej(S, budWidok(w, h, 0.2 + u * 0.8), 0, 0); return; }
  if (nr === 1) {                              // ktoś macha do kamery
    S.rect(0, 0, w, h, "l1"); for (let x = 0; x < w; x += 8) { S.rect(x, 0, 1, h, "l0"); S.rect(x + 1, 0, 1, h, "l2"); }
    S.swiec(0, 0, w, h, "y1", (i, j) => 0.7 - Math.hypot((i - w * 0.4) / 40, (j - 8) / 26)); budAgent(S, (w >> 1) - 12, h + ((u * 8 | 0) % 2 ? 0 : 1), BUD_MACHA, { macha: 1 + (u * 7 | 0) % 2 });
    return;
  }
  if (nr === 2) {                              // przejazd po mieście
    S.vgrad(0, h, ["n1", "n2", "c3", "c5", "c7"]);
    const M = budPlansza(w + 34, h); budMiasto(M, h, -2, ["m0", "s0", "3A2038"], ["c8", "y3"], 0.4, 7, [11, 24], [9, 16]);
    S.klocek(M, Math.round(u * 32), 0, w, h, 0, 0);
    return;
  }
  if (nr === 3) {                              // rosnące serce
    S.rect(0, 0, w, h, "w1"); S.dith(0, 0, w, h, "c8", (i, j) => 0.7 - Math.hypot(i - w / 2, j - h / 2) / 26); const s = u < 0.35 ? 2 : u < 0.55 ? 4 : 3;
    for (const [d, a, b] of [[1, "m0", "m0"], [0, "c4", "c6"]]) [".#.#.", "#####", "#####", ".###.", "..#.."].forEach((r, j) => [...r].forEach((c, i) => c === "#" && S.rect((w >> 1) + (i - 2) * s - (s >> 1) - d, (h >> 1) + (j - 2) * s - (s >> 1) - d, s + 2 * d, s + 2 * d, j === 1 && i === 1 ? b : a)));
    return;
  }
  S.rect(0, 0, w, h, "m1");                    // plansza końcowa z nazwą
  S.blask(w >> 1, h >> 1, 32, 0.7 * Math.min(1, u * 3), "c3");
  const n = budZmiesc(nazwa, w - 6);
  if (n) { S.napis(n, ((w - n.w) >> 1) + 1, (h >> 1) - 9, "c3"); S.napis(n, (w - n.w) >> 1, (h >> 1) - 10, "w0"); } else S.rect(10, (h >> 1) - 3, w - 20, 5, "w0");
  S.rect((w >> 1) - Math.round(16 * Math.min(1, u * 2)), h - 7, Math.round(32 * Math.min(1, u * 2)), 2, "l3");
}
function budPokazFilm(R, p, t, { nazwa }) {
  R.rect(0, 0, R.w, R.h, "m2"); budPlyta(R, 0, 35, R.w, 27, ["m1", "m2", "m3", "m3", "m5"], null);
  for (let x = 3; x < 106; x += 5) R.rect(x, 37, 1, (x - 3) % 20 === 0 ? 3 : 1, (x - 3) % 20 === 0 ? "m7" : "m5");
  for (const [y, a] of [[41, 11], [53, 3], [57, 4]]) { R.rect(2, y, 104, a, "m0"); R.rect(3, y, 102, a, "m1"); }
  budPlyta(R, 1, 1, 20, 33, ["m0", "m1", "m2", "m3", "m4"]); R.rect(4, 4, 8, 1, "m6");      // kosz z ujęciami
  const wpadlo = BUD_UJECIA.map((_, i) => budLin(p, 0.05 + i * 0.065, 0.14 + i * 0.065));
  const klocek = (x, y, w, h, [lo, c, hi], pelny) => {
    R.rect(x, y, w, h, "m0"); R.rect(x + 1, y + 1, w - 2, h - 2, c); R.rect(x + 1, y + 1, w - 2, 1, hi); R.rect(x + 1, y + h - 2, w - 2, 1, lo); R.rect(x + w - 2, y + 1, 1, h - 2, lo);
    if (pelny) for (let a = x + 3; a < x + w - 5; a += 7) { R.rect(a, y + 3, 5, h - 6, "m0"); R.rect(a + 1, y + 3, 3, h - 7, lo); R.rect(a + 1, y + 3, 3, 2, hi); }
  };
  BUD_UJECIA.forEach(([, , c], i) => { if (!wpadlo[i]) klocek(4, 7 + i * 5, 14, 5, c); });
  const napisy = budLin(p, 0.36, 0.44), dzwiek = budLin(p, 0.4, 0.5);
  for (let x = 5; x < 5 + 96 * napisy; x += 18) { R.rect(x, 53, 13, 3, "y2"); R.rect(x, 53, 13, 1, "y3"); R.rect(x + 2, 54, 7, 1, "y1"); }
  for (let x = 4; x < 4 + 100 * dzwiek; x++) { const h = Math.round(Math.abs(Math.sin(x * 0.7) * Math.cos(x * 0.23)) * 4); R.rect(x, 61 - h, 1, h, h > 3 ? "l3" : "l2"); }
  BUD_UJECIA.forEach(([x, w, c], i) => {
    const q = wpadlo[i];
    if (!q) return;
    const e = q * q * (3 - 2 * q), px = Math.round(4 + (x - 4) * e), py = Math.round(7 + i * 5 + (41 - 7 - i * 5) * e - Math.sin(e * Math.PI) * 13), pw = Math.round(14 + (w - 14) * e);
    klocek(px, py, pw, 11, c, q >= 1);
  });
  // podgląd: przed graniem pierwsza klatka, w trakcie ujęcie spod głowicy, na końcu plansza
  const u = budLin(p, 0.5, 0.92), gx = 3 + u * 101;
  let nr = BUD_UJECIA.findIndex(([x, w]) => gx < x + w);
  if (nr < 0) nr = 4;
  const S = budPlansza(58, 30);
  if (wpadlo[0] >= 1) budUjecie(S, nr, u >= 1 ? 1 : (gx - BUD_UJECIA[nr][0]) / BUD_UJECIA[nr][1], t, nazwa); else { S.rect(0, 0, 58, 30, "m0"); S.dith(0, 0, 58, 30, "m1", (i, j) => 0.6 - (i + j) / 90); }
  R.rect(22, 1, 62, 33, "m0"); budRama(R, 23, 1, 60, 32, "m5"); R.rect(23, 1, 60, 1, "m7"); R.wklej(S, 24, 2);
  if (u <= 0) { R.disc(52, 17, 9, "m0"); R.disc(52, 17, 7.6, "l3"); for (let k = 0; k < 5; k++) R.rect(50 + k, 13 + k, 1, 9 - k * 2, "m0"); }
  // mierniki dźwięku
  budPlyta(R, 85, 1, 22, 33, ["m0", "m1", "m2", "m3", "m4"]);
  for (let i = 0; i < 5; i++) { const g = u > 0 && u < 1 ? 2 + ((t / 90 + i * 5) | 0) * (i + 3) % 8 : 3; for (let k = 0; k < 9; k++) R.rect(88 + i * 3, 29 - k * 3, 2, 2, k < g ? (k > 6 ? "c5" : k > 4 ? "y2" : "l3") : "m0"); }
  if (p > 0.46) { const x = Math.round(gx); R.rect(x - 1, 38, 3, 24, "m0"); R.rect(x, 38, 1, 24, "w0"); R.rect(x - 2, 35, 5, 4, "m0"); R.rect(x - 1, 36, 3, 2, "c5"); }
  budPieczatka(R, 87, 17, budLin(p, 0.93, 0.98));
}

// 3. trzy artykuły, lupa zaznacza w każdym jedno zdanie, a zdanie ląduje w notatce z kolorem swojego źródła
const BUD_ZRODLA = [[3, ["c3", "c4", "c6"]], [26, ["l1", "l2", "l3"]], [49, ["n3", "n4", "n5"]]];
function budPokazResearch(R, p, t) {
  // blat z drewna
  budDrewno(R, 0, 0, R.w, R.h, ["d1", "d2", "d2"], 4); for (const y of [15, 31, 47]) { R.rect(0, y, R.w, 1, "d0"); R.rect(0, y + 1, R.w, 1, "d3"); }
  const cele = [[13, 26], [36, 35], [59, 22]], start = [0.17, 0.39, 0.61];
  BUD_ZRODLA.forEach(([x, c], i) => {
    const e = budE(p, 0.02 + i * 0.03, 0.09 + i * 0.03), y = 4 + Math.round((1 - e) * 62), zazn = budLin(p, start[i] + 0.05, start[i] + 0.13);
    R.cien(x + 2, y + 2, 21, 51); R.rect(x, y, 21, 51, "m0"); R.rect(x + 1, y + 1, 19, 49, "w0"); R.rect(x + 19, y + 1, 1, 49, "w2"); R.rect(x + 1, y + 49, 19, 1, "w3");
    R.rect(x + 1, y + 1, 19, 6, c[1]); R.rect(x + 1, y + 1, 19, 1, c[2]); R.rect(x + 1, y + 6, 19, 1, c[0]); R.rect(x + 3, y + 3, 11, 2, "w0"); R.rect(x + 3, y + 9, 13, 2, "m1");
    // zdjęcie, wykres albo mapa zależnie od źródła
    const oy = y + [35, 14, 36][i];
    if (i === 0) { budWklej(R, budWidok(15, 11, 0.8), x + 3, oy); budRama(R, x + 3, oy, 15, 11, "m0"); }
    if (i === 1) [3, 6, 4, 8, 10].forEach((v, k) => { R.rect(x + 3 + k * 3, oy + 11 - v, 2, v, k === 4 ? "c4" : "n5"); R.dot(x + 3 + k * 3, oy + 11 - v, k === 4 ? "c6" : "n6"); });
    if (i === 2) { R.rect(x + 3, oy, 15, 11, "l4"); R.rect(x + 3, oy + 4, 15, 2, "w0"); R.rect(x + 9, oy, 2, 11, "w0"); R.rect(x + 12, oy + 7, 6, 4, "n5"); R.disc(x + 6, oy + 2, 1.6, "c4"); R.dot(x + 6, oy + 4, "c4"); budRama(R, x + 3, oy, 15, 11, "m0"); }
    for (let j = 0; j < 9; j++) { const Y = y + 14 + j * 4; if (Y > y + 45 || (Y > oy - 3 && Y < oy + 12)) continue; budWiersze(R, x + 3, Y, [[15, 14, 15, 10][(j + i) % 4]], 1, "m6", 4, j + i * 9); }
    const ly = y + cele[i][1] - 4;
    if (zazn) { R.rect(x + 2, ly - 3, Math.round(17 * zazn), 8, "l3"); R.rect(x + 2, ly - 3, Math.round(17 * zazn), 1, "l4"); budWiersze(R, x + 3, ly - 1, [15, 11], 1, "m0", 3, 5 + i); }
  });
  // notatka z prawej: nagłówek i trzy zdania, każde z numerem w kolorze źródła
  const wjazd = budE(p, 0.12, 0.2), nx = 74 + Math.round((1 - wjazd) * 38);
  R.cien(nx + 2, 5, 32, 54); R.rect(nx, 3, 32, 54, "m0"); R.rect(nx + 1, 4, 30, 52, "c8"); R.rect(nx + 1, 4, 30, 1, "w0"); R.rect(nx + 30, 5, 1, 51, "c7"); R.rect(nx + 1, 55, 30, 1, "c7");
  R.rect(nx + 11, 1, 10, 5, "m0"); R.rect(nx + 12, 2, 8, 3, "c4"); R.rect(nx + 12, 2, 8, 1, "c6"); budWiersze(R, nx + 4, 8, [22], 1, "c3", 4, 2); R.rect(nx + 4, 12, 24, 1, "c7");
  start.forEach((s, i) => {
    const e = budE(p, s + 0.13, s + 0.2), pisz = budLin(p, s + 0.19, s + 0.24), [cx, cy] = cele[i], y = 16 + i * 11, [lo, c, hi] = BUD_ZRODLA[i][1];
    if (e > 0 && e < 1) { const X = Math.round(cx - 7 + (nx + 3 - cx + 7) * e), Y = Math.round(cy + (y - cy) * e - Math.sin(e * Math.PI) * 11); R.cien(X + 1, Y + 3, 16, 5); R.rect(X, Y, 16, 6, "m0"); R.rect(X + 1, Y + 1, 14, 4, "l3"); R.rect(X + 1, Y + 1, 14, 1, "l4"); }
    if (pisz) { R.rect(nx + 3, y, 6, 6, "m0"); R.rect(nx + 4, y + 1, 4, 4, c); R.rect(nx + 4, y + 1, 4, 1, hi); R.rect(nx + 4, y + 4, 4, 1, lo); budWiersze(R, nx + 11, y, [17, [12, 15, 10][i]], pisz, "m2", 4, 20 + i); }
  });
  // spis źródeł pod notatką: trzy podkreślone adresy
  BUD_ZRODLA.forEach(([, [, c]], i) => { const q = budLin(p, 0.86 + i * 0.015, 0.9 + i * 0.015); if (q) { R.rect(nx + 4 + i * 8, 50, Math.round(7 * q), 2, c); R.rect(nx + 4 + i * 8, 53, Math.round(7 * q), 1, "c7"); } });
  // lupa: droga między zdaniami, w środku ten sam obraz dwa razy większy
  const punkty = [[0.08, 40, 74], [0.17, 13, 26], [0.31, 14, 27], [0.39, 36, 35], [0.53, 37, 36], [0.61, 59, 22], [0.77, 60, 23], [0.88, 48, 82]];
  const k = punkty.findIndex(([q]) => p < q);
  if (k > 0) {
    const [a, ax, ay] = punkty[k - 1], [b, bx, by] = punkty[k], e = budE(p, a, b), x = Math.round(ax + (bx - ax) * e), y = Math.round(ay + (by - ay) * e), r = 11, zrodlo = R.d.slice();
    R.cienPod(x + 4, y + 6, 12, 11);
    R.line(x + 8, y + 8, x + 17, y + 17, "m0", 6); R.line(x + 8, y + 8, x + 17, y + 17, "c4", 4); R.line(x + 8, y + 7, x + 16, y + 15, "c6", 1);
    for (let j = -r - 1; j <= r + 1; j++) for (let i = -r - 1; i <= r + 1; i++) {
      const q = Math.hypot(i, j), sx = x + Math.trunc(i / 2), sy = y + Math.trunc(j / 2);
      if (q > r + 1) continue;
      R.dot(x + i, y + j, q > r ? "m0" : q > r - 1.2 ? (i + j < 0 ? "w0" : "m6") : q > r - 2.2 ? (i + j < 0 ? "m7" : "m5") : sx >= 0 && sy >= 0 && sx < R.w && sy < R.h ? zrodlo[sy * R.w + sx] : "d1");
    }
    R.rect(x - 5, y - 7, 5, 1, "w0"); R.rect(x - 7, y - 5, 1, 4, "w0"); R.dot(x - 6, y - 6, "w0");
  }
  budPieczatka(R, 57, 46, budLin(p, 0.93, 0.98));
}

// 4. kursor bez człowieka: klika pola, wpisuje, zaznacza i wysyła formularz
function budPokazKomputer(R, p, t) {
  const w = R.w, h = R.h;
  R.rect(0, 0, w, h, "n2"); R.dith(0, 0, w, h, "n3", (i, j) => j / h * 1.2 - 0.3 + i / w * 0.2); R.dith(0, 0, w, h, "n1", (i, j) => 0.55 - j / h * 1.2);
  R.rect(0, h - 8, w, 8, "m1"); R.rect(0, h - 8, w, 1, "m4"); R.rect(2, h - 6, 5, 5, "l2"); R.rect(2, h - 6, 5, 1, "l4"); ["c4", "m7", "y2", "n5"].forEach((c, i) => R.rect(11 + i * 7, h - 6, 4, 4, c)); R.rect(w - 14, h - 5, 10, 2, "m6");
  for (const y of [5, 24]) { R.rect(3, y, 5, 2, "m0"); R.rect(2, y + 1, 11, 9, "m0"); R.rect(3, y + 2, 9, 7, "d4"); R.rect(3, y + 2, 9, 1, "d5"); R.rect(3, y + 8, 9, 1, "d2"); R.rect(3, y + 11, 8, 1, "w2"); }      // foldery
  // okno z formularzem
  R.cien(21, 4, 84, 50); budPlyta(R, 18, 2, 84, 50, ["w4", "w3", "w1", "w0", "w0"]); R.rect(19, 3, 82, 8, "c4"); R.rect(19, 3, 82, 1, "c6"); R.rect(19, 10, 82, 1, "c2");
  budWiersze(R, 22, 6, [26], 1, "w0", 4, 6); budRama(R, 94, 4, 5, 5, "w0"); budRama(R, 87, 4, 5, 5, "c7");
  const pola = [[14, 0.13, 0.17, 0.31, 44], [25, 0.36, 0.4, 0.52, 31]];                 // y, kliknięcie, pisanie od i do, długość wpisu
  pola.forEach(([y, klik, a, b, dl], i) => {
    const teraz = p > klik && p < b + 0.03, ile = Math.round(dl * budLin(p, a, b));
    budWiersze(R, 23, y + 3, [[15, 12][i]], 1, "m4", 4, 40 + i);
    R.rect(42, y, 56, 9, teraz ? "c4" : "m6"); R.rect(43, y + 1, 54, 7, "w0"); R.rect(43, y + 1, 54, 1, teraz ? "c7" : "w2");
    for (let x = 0; x < ile; x++) if (x % 7 !== 6) R.rect(46 + x, y + 4 - (x * 7 % 3 === 0 ? 1 : 0), 1, x * 5 % 4 === 0 ? 3 : 2, "m1");
    if (teraz && (t / 200 | 0) % 2) R.rect(47 + ile, y + 2, 1, 5, "c4");
  });
  const zazn = p > 0.62;
  R.rect(23, 37, 10, 10, "m0"); R.rect(24, 38, 8, 8, zazn ? "l3" : "w0"); R.rect(24, 38, 8, 1, zazn ? "l4" : "w3"); if (zazn) budPtaszek(R, 23, 37, "m0"); budWiersze(R, 36, 39, [22, 15], 1, "m5", 4, 8);
  const wcisk = p > 0.78 && p < 0.82, po = p >= 0.83;
  budGuzik(R, 64, 37, 34, 12, po ? ["l2", "l3", "l4"] : ["c3", "c4", "c6"], wcisk);
  if (po) budPtaszek(R, 76, 37, "m0"); else budWiersze(R, 71, 42 + (wcisk ? 1 : 0), [20], 1, "w0", 4, 12);
  // wysłane: koperta odlatuje z okna
  const lot = budLin(p, 0.84, 0.96);
  if (lot > 0 && lot < 1) {
    const x = Math.round(68 + lot * 40), y = Math.round(36 - lot * 48);
    R.cien(x + 3, y + 5, 20, 14); R.rect(x, y, 20, 14, "m0"); R.rect(x + 1, y + 1, 18, 12, "w0"); R.rect(x + 1, y + 11, 18, 2, "w3"); for (let k = 0; k < 9; k++) { const j = Math.round(k * 0.75); R.dot(x + 1 + k, y + 1 + j, "m6"); R.dot(x + 18 - k, y + 1 + j, "m6"); }
    R.rect(x + 8, y + 6, 4, 4, "c4"); R.rect(x + 8, y + 6, 3, 1, "c6"); for (let k = 1; k < 4; k++) R.rect(x - k * 6, y + 9 + k * 5, 4, 1, k < 2 ? "w0" : "n5");
  }
  const droga = [[0, 100, 58], [0.05, 100, 58], [0.13, 58, 19], [0.3, 58, 19], [0.36, 52, 30], [0.52, 54, 31], [0.6, 28, 42], [0.68, 28, 42], [0.77, 82, 44], [1, 82, 44]];
  const k = Math.max(1, droga.findIndex(([q]) => p < q)), [a, ax, ay] = droga[p >= 1 ? 8 : k - 1], [b, bx, by] = droga[p >= 1 ? 9 : k], e = budE(p, a, b);
  const klik = [0.13, 0.36, 0.61, 0.78].map((q) => budLin(p, q, q + 0.07)).find((q) => q > 0 && q < 1) || 0;
  budKursor(R, ax + (bx - ax) * e, ay + (by - ay) * e, klik);
  budPieczatka(R, 1, 37, budLin(p, 0.93, 0.98));
}

const BUD_SALE_TLA = new Map();
const BUD_POKAZ = [budPokazStrona, budPokazFilm, budPokazResearch, budPokazKomputer];

// cały pokój: rysunek z atlasu, ekran z pracą i jego światło, ktoś za biurkiem; ciemny, dopóki nikt tu nie zajrzał
function budSala(nr, p, t, zyje, o) {
  const { w, h, ex, ey, ew, eh } = BUD_SALA, R = budPlansza(w, h), jasno = p >= 0, [rys, kto] = BUD_SALE[nr], praca = zyje && p > 0 && p < 1, blat = h - 26, moc = jasno ? null : BUD_NOC, k = (c) => (moc ? budRazy(budK(c), moc) : budK(c));
  let tlo = BUD_SALE_TLA.get(`${nr}${jasno}`);
  if (!tlo || !tlo.rys) {                      // pokój z poświatą ekranu liczony raz
    BUD_SALE_TLA.set(`${nr}${jasno}`, tlo = budPlansza(w, h)); tlo.rys = !!BUD_ATLAS.rekw; tlo.rekw(rys, 0, h, { moc });
    if (jasno) tlo.swiec(ex - 14, ey + eh + 4, ew + 28, 38, ["n3", "c2", "y1", "l0"][nr], (i, j) => 0.8 - Math.abs(i - w / 2) / 110 - (j - ey - eh) / 46);
  }
  R.kafel(tlo, 0, 0);
  if (jasno) { const E = budPlansza(ew, eh); BUD_POKAZ[nr](E, p, t, o); R.kafel(E, ex, ey); R.rect(ex, ey, ew, 1, "m0"); }
  else { R.rect(ex + ew - 7, ey + eh - 5, 4, 2, "c3"); R.rect(ex + ew - 7, ey + eh - 5, 2, 1, "c5"); }
  if (kto >= 0) {
    const sk = praca && Math.sin(t / 130) > 0;
    budAgent(R, 38, blat, kto, { jasno, dy: jasno ? (sk ? 1 : 0) : 3, oczy: jasno && !(praca && (t / 130 | 0) % 27 === 0) });
    if (jasno) { R.rect(39, blat - 1 + (sk ? 0 : 1), 4, 3, "m0"); R.rect(50, blat - 1 + (sk ? 1 : 0), 4, 3, "m0"); R.rect(40, blat - 1 + (sk ? 0 : 1), 3, 2, "w0"); R.rect(51, blat - 1 + (sk ? 1 : 0), 3, 2, "w0"); }
  }
  // klawiatura; w pokoju bez człowieka klawisze świecą same
  const kx = kto < 0 ? 34 : 36;
  R.rect(kx, blat, kto < 0 ? 38 : 22, 4, k("m0")); R.rect(kx + 1, blat, kto < 0 ? 36 : 20, 2, k("m4")); for (let x = kx + 2; x < kx + (kto < 0 ? 36 : 20); x += 3) R.rect(x, blat, 2, 1, praca && ((t / 90 | 0) * 7 + x) % 11 < 3 ? "l3" : k("m7"));
  return R;
}
