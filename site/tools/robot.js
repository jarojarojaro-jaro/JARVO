// Postać Jarva na stronę jarvo.pl: mapy pikseli głowy i tułowia, ręce liczone z póz, kolory z hq/web/src/37-budynek.js. Uruchomienie: bun site/tools/robot.js [plansza.png]
//   → site/tools/robot-czesci.png  części do atlasu strony (head, body, bare, up, out), czyta je jarvo skrypt swiat
//   → plansza.png                  wszystkie pozy i klatki pośrednie ×4, do obejrzenia obok siebie
import fs from "fs"; import path from "path"; import vm from "vm"; import zlib from "zlib";
const KAT = import.meta.dir, c = vm.createContext({ Zasoby: { daj() {} } });
vm.runInContext(fs.readFileSync(path.join(KAT, "../../hq/web/src/37-budynek.js"), "utf8") + ";globalThis.B = { BUD_K };", c);
const { BUD_K } = c.B;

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
