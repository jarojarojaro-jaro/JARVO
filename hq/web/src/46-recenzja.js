// ------------------------------------------------------------------ edytor: recenzja zmian Wideografa
// Każda zmiana agenta (projekt.rs i typografia.rs → <film>.zmiany.json, edytor.zmiana_dodaj) to pozycja do recenzji:
// Przed/Po (klawisz \), Zostaw, Popraw (notatka wraca do agenta jako uwaga z osi), Odrzuć (serwer cofa tylko tę zmianę
// i zapisuje regułę przy filmie i w orzeczeniach Wideografa). Za Scarlet (MIT): pasek recenzji z Keep / Revise / Reject
// i kolejką „Needs review”.

const ZM_STATUS = { czeka: ["czeka", "pending"], zostawiona: ["zostawiona", "kept"], poprawka: ["do poprawy", "to revise"],
  odrzucona: ["odrzucona", "rejected"] };
const zmKopia = (v) => (v === undefined ? null : JSON.parse(JSON.stringify(v)));
const zmSlownik = (v) => !!v && typeof v === "object" && !Array.isArray(v);
// pole słownika albo undefined, gdy go nie ma (pole undefined = brak pola, jak po JSON)
const zmPole = (o, p) => (zmSlownik(o) && Object.prototype.hasOwnProperty.call(o, p) ? o[p] : undefined);
// równość jak w Pythonie po JSON: słowniki bez kolejności kluczy, pole undefined = brak pola
function zmRowne(a, b) {
  if (a === b) return true;
  if (typeof a !== "object" || typeof b !== "object" || a === null || b === null || Array.isArray(a) !== Array.isArray(b)) return false;
  if (Array.isArray(a)) return a.length === b.length && a.every((x, i) => zmRowne(x, b[i]));
  const ka = Object.keys(a).filter((p) => a[p] !== undefined);
  return ka.length === Object.keys(b).filter((p) => b[p] !== undefined).length && ka.every((p) => zmRowne(a[p], zmPole(b, p)));
}
// Bieżąca wartość `cur` po zmianie wzor → cel, bez ruszania późniejszych poprawek: słownik pole po polu (pole, które
// zmiana zmieniła, a od tamtej pory nikt go nie zmienił, bierze `cel`; reszta zostaje z `cur`), inna wartość w całości,
// gdy bieżąca jest jeszcze równa `wzor`; undefined = klucza nie ma. Bliźniak scal z rust/jarvo-panel/src/media.rs.
function zmScal(cur, cel, wzor) {
  if (zmSlownik(cur) && zmSlownik(cel) && zmSlownik(wzor)) {
    const out = { ...cur };
    for (const p of new Set([...Object.keys(cel), ...Object.keys(wzor)])) {
      const a = zmPole(cel, p), b = zmPole(wzor, p);
      if (zmRowne(a, b) || !zmRowne(zmPole(cur, p), b)) continue;
      if (a === undefined) delete out[p];
      else out[p] = zmKopia(a);
    }
    return out;
  }
  return zmRowne(cur, wzor) ? cel : cur;
}

// Klucz `k` słownika `d` po fragmencie `f` (lista z id po elementach albo wartość); zmienia `d` (płytka kopia).
// `w` = ten klucz w drugim fragmencie zmiany: zmienia się tylko to, czego od zmiany nikt nie poprawił (zmScal).
function zmKlucz(d, k, f, w) {
  if (!f || !("el" in f)) {
    const wartosc = (x) => (x && x.v !== undefined ? x.v : null);     // jak f.get("v") w Pythonie
    let cel = f && f.brak ? undefined : wartosc(f);
    if (w && !("el" in w)) cel = zmScal(zmPole(d, k), cel, w.brak ? undefined : wartosc(w));
    if (cel === undefined) delete d[k];
    else d[k] = zmKopia(cel);
    return;
  }
  const el = f.el || {}, ids = f.ids || [], pos = new Map(ids.map((i, n) => [i, n]));
  const wel = w && zmSlownik(w.el) ? w.el : {};
  const idOf = (x) => (x && typeof x === "object" ? x.id : undefined);
  const ma = (i) => i !== undefined && Object.prototype.hasOwnProperty.call(el, i);
  const nowy = (x) => (zmPole(wel, idOf(x)) != null ? zmScal(x, el[idOf(x)], wel[idOf(x)]) : zmKopia(el[idOf(x)]));
  let cur = (Array.isArray(d[k]) ? d[k] : []).filter((x) => !(ma(idOf(x)) && el[idOf(x)] == null))
    .map((x) => (ma(idOf(x)) ? nowy(x) : x));
  const jest = new Set(cur.map(idOf)), braki = [];
  ids.forEach((i, n) => { if (ma(i) && el[i] != null && !jest.has(i)) braki.push([n, i]); });
  if (braki.length) {    // brakujący wraca za ostatni element, który we fragmencie stał przed nim (istniejący albo już wstawiony)
    const ost = new Array(ids.length).fill(-1), przerwy = new Map();   // przerwa g = miejsce przed cur[g]; liniowo
    cur.forEach((x, m) => { if (pos.has(idOf(x))) ost[pos.get(idOf(x))] = m; });
    let g = 0, za = -1, v = 0;
    for (const [n, i] of braki) {
      for (; v < n; v++) za = Math.max(za, ost[v]);
      g = Math.max(g, za + 1);
      if (!przerwy.has(g)) przerwy.set(g, []);
      przerwy.get(g).push(zmKopia(el[i]));
    }
    cur = [...cur.flatMap((x, m) => [...(przerwy.get(m) || []), x]), ...(przerwy.get(cur.length) || [])];
  }
  if (f.przestaw) {      // zmiana przestawiła elementy: znane fragmentowi wracają do jego kolejności, obce zostają
    const miejsca = cur.map((x, m) => (pos.has(idOf(x)) ? m : -1)).filter((m) => m >= 0);
    const znane = miejsca.map((m) => cur[m]).sort((a, b) => pos.get(a.id) - pos.get(b.id));
    miejsca.forEach((m, n) => { cur[m] = znane[n]; });
  }
  d[k] = cur;
}

// Projekt z nałożonym fragmentem zmiany (zm.przed = jak przed zmianą, zm.po = jak po niej): zmieniony element
// podmieniony w miejscu, usunięty znika, brakujący wraca za swoim poprzednikiem; elementy spoza fragmentu zostają
// na miejscu; klucz „typo.bloki” to bloki typografii po id. Z `wzor` (drugi fragment: zm.po przy podglądzie Przed)
// zmieniają się tylko pola, których od tej zmiany nikt nie poprawił. Bliźniak zmiana_zastosuj z rust/jarvo-panel/src/media.rs
// (ten sam wynik, test w tests/test_edytor_recenzja.py).
function zmianaStan(P, frag, wzor) {
  const out = { ...P };
  for (const [k, f] of Object.entries(frag || {})) {
    const w = zmPole(wzor, k), kropka = k.indexOf(".");
    if (kropka < 0) { zmKlucz(out, k, f, w); continue; }
    const top = k.slice(0, kropka), v = out[top];
    out[top] = v && typeof v === "object" && !Array.isArray(v) ? { ...v } : {};
    zmKlucz(out[top], k.slice(kropka + 1), f, w);
  }
  return out;
}

// Fragmenty przed i po zmiany (GET /edit/zmiana): lista zmian w /edit/info jest bez nich, bo przebudowa napisów długiego
// filmu to megabajty w każdej zmianie. Pamięć per film i zmiana; edytor czyści ją przy każdym wczytaniu projektu z dysku
// i po decyzji (wtedy przychodzi nowa lista zmian), a nie przy własnym autozapisie, który zmian nie rusza.
const zmStany = new Map();             // `${film}\n${id}` → obietnica {id, przed, po}
function zmianaStany(path, id) {
  const k = `${path}\n${id}`;
  if (!zmStany.has(k)) zmStany.set(k, api.editZmianaStany(path, id).catch((e) => { zmStany.delete(k); throw e; }));
  return zmStany.get(k);
}
function zmStanyWyczysc(path) {
  for (const k of [...zmStany.keys()]) if (k.startsWith(`${path}\n`)) zmStany.delete(k);
}

// Kolejka „Do recenzji”: zmiany czekające na decyzję w kolejności osi (ta sama chwila: starsza pierwsza).
function doRecenzji(zmiany) {
  return (zmiany || []).filter((z) => z && z.status === "czeka").sort((a, b) => (+a.od || 0) - (+b.od || 0) || (+a.kiedy || 0) - (+b.kiedy || 0));
}

// Kropki zmian na pasku pod podglądem: x = początek zmiany, l i w = jej zakres (podświetlenie zaznaczonej) w % długości
// filmu, rzad = wiersz paska (kropki bliżej niż `odstep` % idą wiersz niżej, najwyżej 3 wiersze), status do koloru.
// Zmiana poza końcem filmu (np. po cięciu) przykleja się do końca.
function kropkiZmian(zmiany, total, odstep = 2.5) {
  const T = Math.max(+total || 0, 1e-6), c = (v) => Math.round(Math.min(100, Math.max(0, v)) * 100) / 100;
  const koniec = [];                                   // ostatnie x w każdym wierszu
  return (zmiany || []).filter((z) => z && z.id).sort((a, b) => (+a.od || 0) - (+b.od || 0)).map((z) => {
    const x = c(((+z.od || 0) / T) * 100), b = c(((+z.do || 0) / T) * 100);
    let rzad = koniec.findIndex((k) => x - k >= odstep);
    if (rzad < 0) rzad = koniec.length < 3 ? koniec.length : koniec.indexOf(Math.min(...koniec));
    koniec[rzad] = x;
    return { id: z.id, x, l: Math.min(x, b), w: c(Math.abs(b - x)), rzad, status: z.status || "czeka" };
  });
}

// Następna (krok 1) albo poprzednia (−1) zmiana z kolejki, w kółko; null, gdy kolejka pusta.
function zmianaSasiad(zmiany, id, krok) {
  const q = doRecenzji(zmiany);
  if (!q.length) return null;
  const i = q.findIndex((z) => z.id === id);
  if (i < 0) return q[krok < 0 ? q.length - 1 : 0].id;
  return q[(i + (krok < 0 ? -1 : 1) + q.length) % q.length].id;
}

// Treść uwagi z osi po „Popraw”: agent widzi, którą zmianę i co poprawić (projekt.rs pokaz pokazuje jej stan).
function recenzjaNotatka(z, tekst) {
  return `Popraw zmianę [${z.id}] ${z.op}: „${String(z.powod || "").trim()}”. ${String(tekst || "").trim()}`;
}

// Pasek recenzji pod podglądem (komputer i telefon): kropki zmian na osi, kolejka, karta zaznaczonej zmiany.
function RecenzjaPasek({ zmiany, total, selId, przed, busy, onPick, onPrzed, onDecyzja }) {
  const [lista, setLista] = useState(false);
  const [nota, setNota] = useState(null);           // null = bez pola notatki, "" lub tekst = Popraw albo Odrzuć z powodem
  useEffect(() => { setNota(null); }, [selId]);     // notatka należy do jednej zmiany
  const q = doRecenzji(zmiany);
  const kropki = kropkiZmian(zmiany, total);
  const z = (zmiany || []).find((x) => x.id === selId) || null;
  const st = (s) => L(...(ZM_STATUS[s] || ZM_STATUS.czeka));
  // Zostaw bez notatki; tekst znika dopiero po zapisanej decyzji (błąd sieci go nie kasuje)
  const decyduj = async (d) => { if (await onDecyzja(z, d, d === "zostaw" ? "" : (nota || "").trim())) setNota(null); };
  const wiersz = (x) => html`<li key=${x.id}><button type="button" class=${cx("thq-ed-rv-row", `is-${x.status}`, x.id === selId && "is-sel")}
    onClick=${() => { onPick(x.id); setLista(false); }}><span>${edClock(x.od)}</span><strong>${x.op}</strong><em>${x.powod}</em><small>${st(x.status)}</small></button></li>`;
  return html`<div class="thq-ed-rv">
    <div class="thq-ed-rv-bar">
      <button type="button" class=${cx("thq-ed-rv-count", q.length > 0 && "is-on")} onClick=${() => setLista(!lista)} aria-expanded=${lista}>
        ${q.length ? L(`${q.length} do recenzji`, `${q.length} to review`) : L("Zmiany agenta", "Agent changes")}</button>
      <div class="thq-ed-rv-track" style=${{ height: `${14 + 8 * Math.max(0, ...kropki.map((k) => k.rzad))}px` }}>
        ${kropki.filter((k) => k.id === selId).map((k) => html`<i key="zakres" class="thq-ed-rv-span" style=${{ left: `${k.l}%`, width: `${Math.max(0.5, k.w)}%` }}></i>`)}
        ${kropki.map((k) => html`<button type="button" key=${k.id}
        class=${cx("thq-ed-rv-dot", `is-${k.status}`, k.id === selId && "is-sel")} style=${{ left: `${k.x}%`, top: `${2 + 8 * k.rzad}px` }}
        title=${((zmiany || []).find((x) => x.id === k.id) || {}).powod} onClick=${() => onPick(k.id)}></button>`)}</div>
      <button type="button" class="thq-ed-ico is-sm" disabled=${!q.length} onClick=${() => onPick(zmianaSasiad(zmiany, selId, -1))} aria-label=${L("Poprzednia zmiana", "Previous change")}>‹</button>
      <button type="button" class="thq-ed-ico is-sm" disabled=${!q.length} onClick=${() => onPick(zmianaSasiad(zmiany, selId, 1))} aria-label=${L("Następna zmiana", "Next change")}>›</button>
    </div>
    ${lista && html`<ol class="thq-ed-rv-list">${[...q, ...(zmiany || []).filter((x) => x.status !== "czeka").reverse()].map(wiersz)}</ol>`}
    ${z && html`<div class=${cx("thq-ed-rv-card", `is-${z.status}`)}>
      <p class="thq-ed-rv-head"><strong>${z.op}</strong><span>${edClock(z.od)}–${edClock(z.do)}</span><small>${st(z.status)}</small></p>
      <p class="thq-ed-rv-why">${z.powod}</p>
      ${z.notatka && html`<p class="thq-ed-note">${L("Twoja notatka", "Your note")}: ${z.notatka}</p>`}
      ${z.status !== "odrzucona" && html`<div class="thq-ed-rv-act">
        <button type="button" class=${cx("thq-ed-btn", przed && "is-on")} onClick=${onPrzed} aria-pressed=${przed}
          title=${L("Przełącz podgląd przed zmianą i po niej (\\)", "Toggle the preview before and after the change (\\)")}>${przed ? L("Przed", "Before") : L("Po", "After")} <kbd>\\</kbd></button>
        <span class="thq-ed-grow"></span>
        <button type="button" class="thq-ed-btn" disabled=${busy || z.status === "zostawiona"} onClick=${() => decyduj("zostaw")}>${L("Zostaw", "Keep")}</button>
        <button type="button" class=${cx("thq-ed-btn", nota !== null && "is-on")} disabled=${busy} onClick=${() => setNota(nota === null ? "" : null)}>${L("Popraw", "Revise")}</button>
        <button type="button" class="thq-ed-btn is-bad" disabled=${busy} onClick=${() => decyduj("odrzuc")}
          title=${L("Cofa tylko tę zmianę; notatka (jeśli jest) trafia do reguł Wideografa", "Reverts only this change; the note (if any) becomes a rule for the agent")}>${L("Odrzuć", "Reject")}</button>
      </div>`}
      ${nota !== null && z.status !== "odrzucona" && html`<div class="thq-ed-rv-nota">
        <textarea rows="2" value=${nota} onInput=${(e) => setNota(e.target.value)} placeholder=${L("Co agent ma zmienić? (wraca do niego jako uwaga z osi)", "What should the agent change? (goes back as a timeline note)")}></textarea>
        <button type="button" class="thq-ed-btn is-main" disabled=${busy || nota.trim().length < 3} onClick=${() => decyduj("popraw")}>${L("Wyślij poprawkę", "Send revision")}</button>
      </div>`}
    </div>`}
  </div>`;
}
