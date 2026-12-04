// ------------------------------------------------------------------ edytor: podgląd pracy Wideografa na żywo
// `?n=edytor&z=<id zadania>` (przycisk „Podgląd na żywo” w zadaniu rozmowy, 35-karty.js): wygląd edytora tylko do
// oglądania. Stan z GET /edit/nazywo (edytor.NaZywo: etapy toru nagrań z plików katalogu zadania, filmy, plan cięcia)
// co NZ_CO_MS, dopóki agent pracuje i karta przeglądarki jest widoczna (ten sam `znak` = bez zmian), od razu po
// zmianie osi rozmowy (koniec zadania). Odtwarzacz gra najnowszy skończony film; nowszy czeka na pauzę albo „Pokaż
// nowszy”. Cięcia z edl.json (tekst „Mowa” jak w edytorze: 47-ciecie.js slowaTekstu), czytanego po każdej jego zmianie;
// projekt edytora (*.edycja.json) powstaje u Wideografa dopiero na końcu toru. Zapis jest wyłączony (serwer i tak
// odmawia: 423, dopóki zadanie trwa); po końcu „Edytuj” otwiera zwykły edytor gotowego filmu.
// Czysta logika (nz*) bez DOM: testy w node (tests/test_edytor_nazywo.py).

const NZ_CO_MS = 3000;
const NZ_ETAPY = ["stabilizacja", "ciecie", "kolor", "kadr", "glosnosc", "napisy", "kontrola"];

// bieżący etap: indeks w `etapy` etapu z najświeższym plikiem, gdy agent pracuje; -1 po końcu albo bez plików
function nzBiezacy(etapy, pracuje) {
  let k = -1;
  if (!pracuje) return k;
  (etapy || []).forEach((e, i) => { if (e.pliki.length && (k < 0 || e.czas >= etapy[k].czas)) k = i; });
  return k;
}

// film w odtwarzaczu: najnowszy skończony wchodzi od razu, gdy odtwarzacz stoi; przy odtwarzaniu czeka jako `nowszy`
function nzWybierzFilm(obecny, najnowszy, gra) {
  if (!najnowszy || (obecny && obecny.path === najnowszy.path && obecny.mtime === najnowszy.mtime)) return { pokaz: obecny || null, nowszy: null };
  return obecny && gra ? { pokaz: obecny, nowszy: najnowszy } : { pokaz: najnowszy, nowszy: null };
}

// oś planu cięcia w procentach długości nagrania: zostające kawałki (segmenty) i aktywne wycięcia
function nzOs(edl) {
  const d = +(edl && edl.dlugosc) || 0;
  if (!d) return { zostaje: [], wyciete: [] };
  const pr = (a, b) => ({ x: +(a / d * 100).toFixed(3), w: +((b - a) / d * 100).toFixed(3) });
  return { zostaje: (edl.segmenty || []).map(([a, b]) => pr(a, b)),
    wyciete: (edl.decyzje || []).filter((x) => x.aktywna !== false).map((x) => ({ ...pr(x.od, x.do), rodzaj: x.rodzaj, tekst: x.tekst })) };
}

// tekst „Mowa”: edl.json (słowa nagrania, segmenty, decyzje) albo sama analiza mowy (*.mowa.json, przed planem cięcia)
// jako jedno źródło dla slowaTekstu; czas `t` słowa to chwila w filmie po cięciu
function nzMowa(edl, mowa) {
  if (edl && edl.zrodlo) {
    const src = edl.zrodlo, clips = (edl.segmenty || []).map(([a, b], i) => ({ id: `s${i}`, src, in: a, out: b, speed: 1 }));
    return { clips, mowy: { [src]: { words: edl.slowa || [] } }, lista: (edl.decyzje || []).map((x) => ({ ...x, src })) };
  }
  const w = (mowa && mowa.words) || [];
  if (!w.length) return null;
  return { clips: [{ id: "s0", src: "m", in: 0, out: +mowa.duration || w[w.length - 1][1], speed: 1 }], mowy: { m: mowa }, lista: [] };
}

const nzNazwa = (e) => (e.nazwa || {
  stabilizacja: L("Stabilizacja", "Stabilisation"), ciecie: L("Cięcie", "Cut"), kolor: L("Kolor", "Colour"), kadr: L("Kadr", "Framing"),
  glosnosc: L("Głośność", "Loudness"), napisy: L("Napisy", "Captions"), kontrola: L("Kontrola", "Check") }[e.id] || e.id);

// plik z katalogu zadania z parametrem wersji (adres /file ma pamięć przeglądarki 30 s, a plik zmienia się w miejscu)
const nzPlik = (path, v) => rawFetch(`${API_ROOT}/file?path=${encodeURIComponent(path)}&v=${v}`);

function useNzJson(o) {
  const [d, setD] = useState(null);
  useEffect(() => {
    if (!o) { setD(null); return undefined; }
    let zywy = true;
    nzPlik(o.path, o.mtime).then((r) => r.json()).then((j) => zywy && setD(j), () => {});
    return () => { zywy = false; };
  }, [o && o.path, o && o.mtime]);
  return d;
}

function EdytorNaZywo({ zadanie, onClose }) {
  const [stan, setStan] = useState(null);
  const [blad, setBlad] = useState(null);
  const [gra, setGra] = useState(false);
  const [film, setFilm] = useState({ pokaz: null, nowszy: null });
  const [url, setUrl] = useState(null);
  const [zakl, setZakl] = useState("mowa");
  const vid = useRef(null), chwila = useRef(0);
  const karta = useSklep((s) => s.karty[zadanie] || null);
  const mobile = useTelefon();
  useOverDashboard();

  useEffect(() => {
    let zywy = true, czas = 0, znak = "", w = false, dalej = true;
    const pytaj = async () => {
      clearTimeout(czas);
      if (!zywy || w || document.visibilityState !== "visible") return;
      w = true;
      try {
        const d = await api.editNaZywo(zadanie, znak);
        if (zywy && !d.bez_zmian) {
          znak = d.znak;
          dalej = d.pracuje || d.wideo.some((v) => !v.gotowy);
          setStan(d);
        }
        setBlad(null);
      } catch (e) { if (zywy) setBlad(e.message || String(e)); }
      w = false;
      if (zywy && dalej) czas = setTimeout(pytaj, NZ_CO_MS);
    };
    pytaj();
    const off = Strumien.naZdarzenie("watek.os", () => { dalej = true; pytaj(); });
    document.addEventListener("visibilitychange", pytaj);
    return () => { zywy = false; clearTimeout(czas); off(); document.removeEventListener("visibilitychange", pytaj); };
  }, [zadanie]);

  useEffect(() => { setFilm((f) => nzWybierzFilm(f.pokaz, stan && stan.film, gra)); }, [stan && stan.film, gra]);

  const pokaz = film.pokaz;
  useEffect(() => {
    if (!pokaz) return undefined;
    let zywy = true, u = null;
    chwila.current = vid.current ? vid.current.currentTime : 0;
    if (!zTokenem()) setUrl(`${urlPliku(pokaz.path)}&v=${pokaz.mtime}`);
    else nzPlik(pokaz.path, pokaz.mtime).then((r) => r.blob()).then((b) => { u = URL.createObjectURL(b); if (zywy) setUrl(u); }, () => {});
    return () => { zywy = false; if (u) setTimeout(() => URL.revokeObjectURL(u), 1000); };
  }, [pokaz && pokaz.path, pokaz && pokaz.mtime]);

  const edl = useNzJson(stan && stan.edl);
  const mowaJ = useNzJson(stan && !stan.edl ? stan.mowa : null);
  const mowa = useMemo(() => nzMowa(edl, mowaJ), [edl, mowaJ]);
  const slowa = useMemo(() => (mowa ? slowaTekstu(layoutClips(mowa.clips), mowa.mowy, mowa.lista) : []), [mowa]);
  const os = useMemo(() => nzOs(edl), [edl]);
  // bieżący etap widoczny także na wąskim pasku telefonu (pasek przewija się w bok)
  const pasek = useRef(null);
  const biez = stan ? nzBiezacy(stan.etapy, stan.pracuje) : -1;
  useEffect(() => {
    const li = pasek.current && pasek.current.querySelector(".is-teraz");
    if (li) li.scrollIntoView({ block: "nearest", inline: "center" });
  }, [biez]);

  if (!stan) {
    return html`<div class="thq-ed" role="dialog" aria-modal="true" aria-label=${L("Podgląd na żywo", "Live preview")}>
      <div class="thq-ed-msg">${blad ? html`<p>${L("Nie widzę filmu w katalogu tego zadania.", "No film in this task's folder.")}</p>
        <button type="button" class="thq-ed-btn" onClick=${onClose}>${L("Zamknij", "Close")}</button>`
        : html`<span class="thq-ed-spin"></span><p>${L("Otwieram podgląd…", "Opening the preview…")}</p>`}</div></div>`;
  }
  const agent = nazwaAgenta(stan.agent || "jarvo-wideo");
  const koniec = stan.status === "done" || stan.status === "archived";
  const doEdycji = stan.projekt || stan.film || pokaz;
  const etapFilmu = pokaz ? stan.etapy.find((e) => e.id === pokaz.etap) : null;
  const poCieciu = pokaz && NZ_ETAPY.indexOf(pokaz.etap) > 0;
  const plan = stan.plan;
  const edytuj = () => Trasa.idz({ n: "edytor", p: doEdycji.path, z: null }, { scal: true });
  const pokazNowszy = () => { setFilm({ pokaz: film.nowszy, nowszy: null }); };
  const naStart = () => { const v = vid.current; if (v && chwila.current && chwila.current < v.duration) v.currentTime = chwila.current; };

  const etapy = html`<ol class="thq-nz-etapy" ref=${pasek} aria-label=${L("Etapy montażu", "Editing steps")}>
    ${stan.etapy.map((e, i) => html`<li key=${e.id} class=${cx(i === biez && "is-teraz", i !== biez && e.pliki.length && "is-za", !e.pliki.length && "is-pusty")}
      aria-current=${i === biez ? "step" : undefined} title=${e.pliki.join(", ")}>
      ${i !== biez && e.pliki.length > 0 && ED_ICON.check}<span>${nzNazwa(e)}</span></li>`)}</ol>`;
  const scena = html`<section class="thq-nz-scena">
    <div class="thq-nz-wideo">
      ${url ? html`<video ref=${vid} src=${url} controls playsinline preload="metadata" onLoadedMetadata=${naStart}
          onPlaying=${() => setGra(true)} onPause=${() => setGra(false)} onEnded=${() => setGra(false)} onEmptied=${() => setGra(false)}></video>`
        : html`<p class="thq-ed-note">${L("Czekam na pierwszy film z tego zadania…", "Waiting for the first film from this task…")}</p>`}
      ${film.nowszy && html`<button type="button" class="thq-ed-btn is-main thq-nz-nowszy" onClick=${pokazNowszy}>
        ${L("Pokaż nowszy", "Show newer")}: ${film.nowszy.nazwa}</button>`}
    </div>
    ${pokaz && html`<p class="thq-nz-film">${ED_ICON.film}<span>${pokaz.nazwa}</span>${etapFilmu && html`<small>${nzNazwa(etapFilmu)}</small>`}</p>`}
    ${(os.zostaje.length > 0 || plan) && html`<div class="thq-nz-plan">
      <div class="thq-nz-os" aria-hidden="true">${os.zostaje.map((s, i) => html`<i key=${`z${i}`} style=${{ left: `${s.x}%`, width: `${s.w}%` }}></i>`)}
        ${os.wyciete.map((s, i) => html`<b key=${`w${i}`} class=${`is-${s.rodzaj}`} title=${s.tekst} style=${{ left: `${s.x}%`, width: `${Math.max(s.w, 0.4)}%` }}></b>`)}</div>
      ${plan && html`<p>${L(`${plan.ciec} cięć · wycięte ${fmtSek(plan.wyciete_s)} · ${fmtT(plan.przed_s)} → ${fmtT(plan.po_s)}`,
        `${plan.ciec} cuts · ${fmtSek(plan.wyciete_s)} removed · ${fmtT(plan.przed_s)} → ${fmtT(plan.po_s)}`)}</p>`}
    </div>`}
    ${karta && !koniec && html`<${TerazKarty} k=${karta}/>`}
  </section>`;
  const tekst = slowa.length ? html`<div class="thq-ed-tekst">${slowa.map((x) => (x.cisza != null
      ? html`<span key=${`c${x.src}${x.cisza}`} class="thq-ed-tw is-cisza">⟨${fmtSek(x.sek)}⟩</span>`
      : html`<button type="button" key=${`w${x.src}${x.i}`} class=${cx("thq-ed-tw", x.t == null && "is-cut")}
          disabled=${x.t == null || !poCieciu} onClick=${() => { if (vid.current) vid.current.currentTime = x.t; }}>${x.text}</button>`))}</div>`
    : html`<p class="thq-ed-note">${L("Tekst pojawi się po transkrypcji nagrania.", "The text appears once the recording is transcribed.")}</p>`;
  const pliki = html`<ul class="thq-nz-pliki">${stan.wideo.slice().reverse().map((v) => html`<li key=${v.path} class=${cx(pokaz && v.path === pokaz.path && "is-on")}>
    ${ED_ICON.film}<span>${v.nazwa}</span><small>${v.gotowy ? Czas.godzina(v.mtime) : L("powstaje…", "being made…")}</small></li>`)}</ul>`;
  const bok = html`<aside class="thq-ed-side thq-nz-bok">
    <div class="thq-ed-tabs">
      <button type="button" class=${cx(zakl === "mowa" && "is-on")} onClick=${() => setZakl("mowa")}>${ED_ICON.speech}<span>${L("Mowa", "Speech")}</span></button>
      <button type="button" class=${cx(zakl === "pliki" && "is-on")} onClick=${() => setZakl("pliki")}>${ED_ICON.film}<span>${L("Filmy", "Films")}</span></button>
    </div>
    <div class="thq-ed-form is-tekst">${zakl === "mowa" ? tekst : pliki}</div>
  </aside>`;
  return html`<div class=${cx("thq-ed thq-nz", mobile && "is-mobile")} role="dialog" aria-modal="true" aria-label=${L("Podgląd na żywo", "Live preview")}>
    <header class="thq-ed-top">
      <button type="button" class="thq-ed-ico" onClick=${onClose} aria-label=${L("Wróć", "Back")}>${ED_ICON.back}</button>
      <strong class="thq-ed-title" title=${stan.katalog || ""}>${(stan.katalog || "").split("/").pop()}</strong>
      <span class=${cx("thq-nz-stan", stan.pracuje && "is-zywo")} role="status">
        ${stan.pracuje ? html`<i class="thq-nz-kropka" aria-hidden="true"></i>${L(`Na żywo: ${agent} pracuje`, `Live: ${agent} is working`)}`
          : koniec ? html`${ED_ICON.check}${L("Gotowe", "Done")}` : L(`${agent} nie pracuje`, `${agent} is not working`)}</span>
      <span class="thq-ed-grow"></span>
      ${koniec && doEdycji ? html`<button type="button" class="thq-ed-btn is-main" onClick=${edytuj}>${ED_ICON.edit} ${L("Edytuj", "Edit")}</button>`
        : html`<button type="button" class="thq-ed-btn is-main" disabled title=${L("Edycja po zakończeniu pracy agenta", "Editing once the agent is done")}>${L("Eksportuj", "Export")}</button>`}
    </header>
    ${etapy}
    <div class="thq-nz-body">${mobile ? [scena, bok] : [bok, scena]}</div>
    ${!mobile && html`<div class="thq-ed-tools">
      ${[["split", L("Tnij", "Split")], ["text", L("Napis", "Text")], ["copy", L("Duplikuj", "Duplicate")], ["trash", L("Usuń", "Delete")]].map(([ic, t]) =>
        html`<button type="button" key=${ic} class="thq-ed-tool" disabled>${ED_ICON[ic]}<span>${t}</span></button>`)}
      <span class="thq-ed-grow"></span><span class="thq-ed-saved">${koniec ? L("Agent skończył: „Edytuj” otwiera film w edytorze", "The agent is done: Edit opens the film in the editor")
        : L("Tylko podgląd: edycja po zakończeniu pracy agenta", "Preview only: editing once the agent is done")}</span>
    </div>`}
  </div>`;
}
