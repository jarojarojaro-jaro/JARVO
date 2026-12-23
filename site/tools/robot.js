// Postać Jarva dla strony i dla oka: źródłem jest hq/web/src/37-budynek.js (mapy pikseli głowy i tułowia, ręce liczone
// z póz), ten sam rysunek co w pierwszym spotkaniu panelu. Uruchomienie: bun site/tools/robot.js [plansza.png]
//   → site/tools/robot-czesci.png  części do atlasu strony (head, body, bare, up, out), czyta je jarvo skrypt swiat
//   → plansza.png                  wszystkie pozy i klatki pośrednie ×4, do obejrzenia obok siebie
import fs from "fs"; import path from "path"; import vm from "vm"; import zlib from "zlib";
const KAT = import.meta.dir, c = vm.createContext({ Zasoby: { daj() {} } });
vm.runInContext(fs.readFileSync(path.join(KAT, "../../hq/web/src/37-budynek.js"), "utf8") + ";globalThis.B = { budReka, BUD_POZY, BUD_TULOW, BUD_GLOWA, BUD_PALETA, BUD_K };", c);
const { budReka, BUD_POZY, BUD_TULOW, BUD_GLOWA, BUD_PALETA, BUD_K } = c.B;

function plotno(w, h, tlo) {
  const d = Buffer.alloc(w * h * 4);
  if (tlo) for (let i = 0; i < w * h; i++) d.set([...tlo, 255], i * 4);
  return { w, h, d, set(x, y, zn) { if (x >= 0 && y >= 0 && x < w && y < h) d.writeUInt32LE(BUD_K[BUD_PALETA[zn]], (y * w + x) * 4); } };
}
function png({ w, h, d }) {
  const T = Array.from({ length: 256 }, (_, n) => { let v = n; for (let k = 0; k < 8; k++) v = v & 1 ? 0xedb88320 ^ (v >>> 1) : v >>> 1; return v >>> 0; });
  const crc = (b) => { let v = 0xffffffff; for (const x of b) v = T[(v ^ x) & 255] ^ (v >>> 8); return (v ^ 0xffffffff) >>> 0; };
  const blok = (typ, b) => { const t = Buffer.concat([Buffer.from(typ), b]), o = Buffer.alloc(t.length + 8); o.writeUInt32BE(b.length, 0); t.copy(o, 4); o.writeUInt32BE(crc(t), t.length + 4); return o; };
  const ih = Buffer.alloc(13), raw = Buffer.alloc((w * 4 + 1) * h);
  ih.writeUInt32BE(w, 0); ih.writeUInt32BE(h, 4); ih[8] = 8; ih[9] = 6;
  for (let y = 0; y < h; y++) d.copy(raw, y * (w * 4 + 1) + 1, y * w * 4, (y + 1) * w * 4);
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), blok("IHDR", ih), blok("IDAT", zlib.deflateSync(raw, { level: 9 })), blok("IEND", Buffer.alloc(0))]);
}
const mapa = (p, rz, x, y) => rz.forEach((r, j) => [...r].forEach((zn, i) => zn !== "." && p.set(x + i, y + j, zn)));
const reka = (p, poza, lewa, x, y) => budReka(poza, lewa).forEach(([i, j, zn]) => p.set(x + i, y + j, zn));
const posrednia = (a, b, e) => a.map((v, i) => (i === 3 ? (e > 0.45 ? b[3] : v) : v.map((q, j) => q + (b[i][j] - q) * e)));

// części do atlasu: na stronie ciało z rękami na biodrach albo bez rąk, ręka w górze i ręka w bok
const cz = plotno(256, 72);
mapa(cz, BUD_GLOWA, 0, 0);
mapa(cz, BUD_TULOW, 56, 0); reka(cz, BUD_POZY.biodro, true, 56, 0); reka(cz, BUD_POZY.biodro, false, 56, 0);
mapa(cz, BUD_TULOW, 112, 0);
reka(cz, BUD_POZY.radosc, false, 168 - 32, 46);
reka(cz, [[41, 7], [49, 11], [58, 4], "piesc"], false, 212 - 32, 25);
fs.writeFileSync(path.join(KAT, "robot-czesci.png"), png(cz));

if (process.argv[2]) {
  const P = BUD_POZY, b = P.luz, k = P.kieszen, rzedy = [["na luzie i na biodrach", [b, k, 0], [b, k, 1], [posrednia(b, P.biodro, 0.5), posrednia(k, P.biodro, 0.5), 0], [P.biodro, P.biodro, 0]], ["włącznik", ...[0.3, 0.7].map((e) => [posrednia(b, P.siega, e), k, 0]), [P.siega, k, 0], [P.naciska, k, 0]],
    ["wskazuje", ...[0.3, 0.7].map((e) => [posrednia(b, P.wskazuje, e), k, 0]), [P.wskazuje, k, 0]], ["trzyma i unosi mózg", ...[0.3, 0.7].map((e) => [posrednia(b, P.trzyma, e), k, 0]), [P.trzyma, k, 0], [P.unosi, k, 0]],
    ["macha", [posrednia(b, P.macha, 0.5), k, 0], [P.macha, k, 0], [P.macha2, k, 0]], ["radość", [posrednia(b, P.radosc, 0.5), posrednia(k, P.radosc, 0.5), 0], [P.radosc, P.radosc2, 0], [P.radosc2, P.radosc, 1]]];
  const s = 4, cw = 100, ch = 100, m = plotno(cw * 5, ch * rzedy.length, [82, 92, 114]);
  rzedy.forEach(([, ...kl], n) => kl.forEach(([r, l, oddech], nr) => {
    const x = nr * cw + 22, y = n * ch + 49;
    BUD_TULOW.forEach((rz, j) => (j === 22 && oddech ? 0 : mapa(m, [rz], x, y + j + (j < 22 ? oddech : 0))));
    reka(m, l.map((p, i) => (i < 2 ? [p[0], p[1] + oddech] : p)), true, x, y); reka(m, r.map((p, i) => (i < 2 ? [p[0], p[1] + oddech] : p)), false, x, y);
    mapa(m, BUD_GLOWA, x, y - 43 + oddech);
    for (let j = 0; j < 12; j++) for (let i = 0; i < 4; i++) m.set(x + 17 + i, y - 23 + j + oddech, "L");
    for (let q = 0; q < 6; q++) for (let j = 0; j < 2; j++) for (let i = 0; i < 4; i++) m.set(x + 29 + (q < 3 ? q * 2 : (5 - q) * 2) + i, y - 23 + q * 2 + j + oddech, "L");
  }));
  const d = plotno(m.w * s, m.h * s);
  for (let y = 0; y < d.h; y++) for (let x = 0; x < d.w; x++) m.d.copy(d.d, (y * d.w + x) * 4, ((y / s | 0) * m.w + (x / s | 0)) * 4, ((y / s | 0) * m.w + (x / s | 0)) * 4 + 4);
  fs.writeFileSync(process.argv[2], png(d));
}
