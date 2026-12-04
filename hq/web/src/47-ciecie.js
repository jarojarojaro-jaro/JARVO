// ------------------------------------------------------------------ edytor: szybkie cięcie
// Bez Reacta i bez DOM (testy w node: tests/test_edytor_ciecie.py). Te same reguły u Wideografa: projekt.py tnij
// (podział) i wytnij (odcinek osi). Przejście (transition) zostaje zawsze na ostatniej części, czyli na tym samym cięciu.

// Klip c podzielony na n równych części (np. 7,5 s → 3 × 2,5 s); pierwsza część zostawia id klipu.
function podzielKlip(c, n, noweId) {
  const d = (c.out - c.in) / n;
  return Array.from({ length: n }, (_, k) => ({ ...c, id: k ? noweId() : c.id, in: k ? +(c.in + k * d).toFixed(4) : c.in,
    out: k === n - 1 ? c.out : +(c.in + (k + 1) * d).toFixed(4), transition: k === n - 1 ? c.transition : undefined }));
}

// Usuń z lewej ("l": od początku klipu do wskaźnika, chwili osi t) albo z prawej ("r": od t do końca klipu).
// s = odcinek osi klipu z layoutClips ({c, start, end}); null, gdy t nie leży w klipie z zapasem min.
function przytnijKlip(s, t, side, min = 0.1) {
  if (!s || t <= s.start + min / 2 || t >= s.end - min / 2) return null;
  const cut = +(s.c.in + (t - s.start) * (s.c.speed || 1)).toFixed(4);
  return side === "l" ? { ...s.c, in: cut } : { ...s.c, out: cut };
}

// ------------------------------------------------------------------ edytor: cięcie przez tekst (zakładka „Mowa”)
// Plan i krawędzie słów liczy serwer (edytor.py speech_data → <źródło>.mowa.json: `plan`, `krawedzie`), tak samo jak
// ciecie.py Wideografa; tu tylko czas źródła → klipy osi. Decyzje (format edl.json z polem src) leżą w projekcie
// w `ciecia_tekstu`, więc cofanie edytora i projekt z `ciecie.py projekt` widzą te same wycięcia.
// lay = [{c, start, end}] (layoutClips), mowa = analiza mowy jednego źródła, decyzje = projekt.ciecia_tekstu.

// Wycięcie słów i..j jednego źródła z krawędziami z mowa.json (edytor.py zakres_slow i decyzja).
function decyzjaSlow(mowa, src, i, j, rodzaj = "reczne", powod = "usunięte w tekście") {
  const w = mowa.words, k = mowa.krawedzie, dur = +mowa.duration || (w.length ? w[w.length - 1][1] : 0);
  const od = i > 0 ? k[i - 1][1] : 0, d = j + 1 < w.length ? k[j + 1][0] : +dur.toFixed(3);
  const ciasno = (i > 0 && k[i - 1][2] & 2) || (j + 1 < w.length && k[j + 1][2] & 1);
  return { rodzaj, slowa: [i, j], od, do: d, sek: +(d - od).toFixed(3), tekst: w.slice(i, j + 1).map((x) => x[2]).join(" "),
    powod, aktywna: true, src, ...(ciasno ? { uwaga: "ciasno: słowa stykają się, krawędź na środku przerwy krótszej niż 60 ms" } : {}) };
}

// Klipy po wycięciu odcinka źródła [od, d] pliku src: każdy klip tego pliku traci ten odcinek (dzieli się na dwa, gdy
// odcinek leży w środku); kawałek krótszy niż 0,04 s osi wypada. Przejście zostaje na ostatnim kawałku.
function wytnijZrodlo(clips, src, od, d, noweId) {
  return clips.flatMap((c) => {
    if (c.src !== src || d <= c.in || od >= c.out) return [c];
    const sp = c.speed || 1;
    const ks = [[c.in, Math.min(od, c.out)], [Math.max(d, c.in), c.out]].filter(([a, b]) => (b - a) / sp >= 0.04);
    return ks.map(([a, b], n) => ({ ...c, id: n ? noweId() : c.id, in: +(+a).toFixed(4), out: +(+b).toFixed(4),
      transition: n === ks.length - 1 ? c.transition : undefined }));
  });
}

// Odcinek źródła [x, y] wraca na oś: klip, który kończy się w x, wydłuża się do y; bez niego klip, który zaczyna się
// w y, zaczyna się od x; bez obu (odcinek między dwiema wyciętymi ciszami) wchodzi nowy klip za ostatnim klipem tego
// pliku, który kończy się przed x (przejście przechodzi na nowy klip), albo przed pierwszym, który zaczyna się po y.
// null: na osi nie ma klipu z tego pliku.
function wstawZrodlo(clips, src, x, y, noweId) {
  const E = 2e-3;
  let i = clips.findIndex((c) => c.src === src && Math.abs(c.out - x) < E);
  if (i >= 0) return clips.map((c, k) => (k === i ? { ...c, out: y } : c));
  i = clips.findIndex((c) => c.src === src && Math.abs(c.in - y) < E);
  if (i >= 0) return clips.map((c, k) => (k === i ? { ...c, in: x } : c));
  let przed = -1, po = -1;
  clips.forEach((c, k) => {
    if (c.src !== src) return;
    if (c.out <= x + E && (przed < 0 || c.out > clips[przed].out)) przed = k;
    if (c.in >= y - E && (po < 0 || c.in < clips[po].in)) po = k;
  });
  if (przed >= 0) {
    const a = clips[przed];
    return [...clips.slice(0, przed), { ...a, transition: undefined }, { ...a, id: noweId(), in: x, out: y },
      ...clips.slice(przed + 1)];
  }
  if (po >= 0) return [...clips.slice(0, po), { ...clips[po], id: noweId(), in: x, out: y, transition: undefined }, ...clips.slice(po)];
  return null;
}

const decAktywna = (d) => d.aktywna !== false;
const decTaSama = (a, b) => a.src === b.src && a.rodzaj === b.rodzaj && Math.abs(a.od - b.od) < 1e-3 && Math.abs(a.do - b.do) < 1e-3;

// Decyzje ds (np. plan ciszy) na oś: klipy bez ich odcinków, lista z nimi jako aktywnymi (ta sama decyzja z planu
// drugi raz nie dochodzi). Decyzja, która zabrałaby całą oś albo nic nie zmienia na osi, nie wchodzi.
function wytnijDecyzje(clips, lista, ds, noweId) {
  let cl = clips;
  const out = (lista || []).map((d) => ({ ...d }));
  let nid = out.reduce((m, d) => Math.max(m, +d.id || 0), 0);
  for (const d of ds) {
    const next = wytnijZrodlo(cl, d.src, d.od, d.do, noweId);
    if (!next.length || next.length === cl.length && next.every((c, k) => c === cl[k])) continue;
    cl = next;
    const k = out.findIndex((x) => decTaSama(x, d));
    if (k >= 0) out[k].aktywna = true;
    else out.push({ ...d, id: ++nid, aktywna: true });
  }
  return { clips: cl, lista: out };
}

// Decyzja id wraca: jej odcinek bez części, które nadal zabierają inne aktywne decyzje tego źródła, wraca na oś
// (wstawZrodlo), a decyzja zostaje w liście jako nieaktywna. null: odcinka nie da się wstawić.
function przywrocDecyzje(clips, lista, id, noweId) {
  const dec = (lista || []).find((d) => d.id === id && decAktywna(d));
  if (!dec) return null;
  let ks = [[dec.od, dec.do]];
  for (const d of lista) {
    if (d === dec || !decAktywna(d) || d.src !== dec.src) continue;
    ks = ks.flatMap(([a, b]) => (d.do <= a || d.od >= b ? [[a, b]] : [[a, Math.min(b, d.od)], [Math.max(a, d.do), b]]))
      .filter(([a, b]) => b - a > 1e-3);
  }
  let cl = clips;
  for (const [a, b] of ks) { cl = wstawZrodlo(cl, dec.src, a, b, noweId); if (!cl) return null; }
  return { clips: cl, lista: lista.map((d) => (d === dec ? { ...d, aktywna: false } : d)) };
}

// Widok tekstu: słowa każdego źródła z osi (w kolejności pierwszego klipu), od najwcześniejszego do najpóźniejszego
// miejsca użytego na osi albo wyciętego decyzją; słowo na osi ma `t` (chwila osi), wycięte ma `dec` (id aktywnej
// decyzji, która je zabrała, albo null). Cisza wycięta decyzją to osobny element {cisza: id, sek} po słowie.
function slowaTekstu(lay, mowy, lista) {
  const out = [], akt = (lista || []).filter(decAktywna);
  for (const src of [...new Set(lay.map((s) => s.c.src))]) {
    const m = mowy[src];
    if (!m || !(m.words || []).length) continue;
    const ds = akt.filter((d) => d.src === src), ls = lay.filter((s) => s.c.src === src);
    const lo = Math.min(...ls.map((s) => s.c.in), ...ds.map((d) => d.od)), hi = Math.max(...ls.map((s) => s.c.out), ...ds.map((d) => d.do));
    const cisze = new Map(ds.filter((d) => d.rodzaj === "cisza").map((d) => [d.po_slowie, d]));
    m.words.forEach((w, i) => {
      const mid = (w[0] + w[1]) / 2;
      if (mid < lo || mid >= hi) return;
      const s = ls.find((x) => mid >= x.c.in && mid < x.c.out);
      const d = s ? null : ds.find((x) => x.slowa && x.slowa[0] <= i && i <= x.slowa[1]);
      out.push({ src, i, text: w[2], t: s ? +(s.start + (Math.max(w[0], s.c.in) - s.c.in) / (s.c.speed || 1)).toFixed(3) : null, dec: d ? d.id : null });
      const c = cisze.get(i);
      if (c) out.push({ src, cisza: c.id, sek: c.sek });
    });
  }
  return out;
}

// Zaznaczenie dotknięciami: pierwsze zaznacza słowo, drugie w tym samym źródle rozciąga zaznaczenie do niego (w obie
// strony), drugie dotknięcie tego samego słowa odznacza, dotknięcie przy zaznaczonym zakresie zaczyna nowe.
function zaznaczSlowo(z, src, i) {
  if (z && z.src === src && z.a === z.b) return i === z.a ? null : { src, a: Math.min(z.a, i), b: Math.max(z.a, i) };
  return { src, a: i, b: i };
}
