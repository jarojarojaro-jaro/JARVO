// Okno podglądu pliku (pakiet „plik”, wejście w rdzeniu: PodgladPliku w 34-pliki.js): obraz, wideo, dźwięk, PDF, tekst
// i kod HTML (jako tekst, bez wykonywania). Zasady bezpieczeństwa podglądu stoją na górze 34-pliki.js.

Object.assign(SLOWNIK.pl, {
  "plik.pdf_zapas": "Nie widać dokumentu?", "plik.kopiuj_calosc": "Kopiuj całość",
  "plik.skopiowano_calosc": "Skopiowano cały plik ({n} znaków)", "plik.wczytuje": "Wczytuję…",
  "plik.bez_podgladu": "Tego pliku nie da się tu pokazać. Pobierz go albo otwórz w nowej karcie.",
});
Object.assign(SLOWNIK.en, {
  "plik.pdf_zapas": "Can't see the document?", "plik.kopiuj_calosc": "Copy all",
  "plik.skopiowano_calosc": "Copied the whole file ({n} characters)", "plik.wczytuje": "Loading…",
  "plik.bez_podgladu": "This file cannot be shown here. Download it or open it in a new tab.",
});

Object.assign(SLOWNIK.pl, {
  "plik.poprzedni": "Poprzedni obraz", "plik.nastepny": "Następny obraz", "plik.ktory": "{i} z {n}",
  "plik.media_laczy": "Wczytuję początek…", "plik.media_cisza": "Od 10 s nie przychodzą dane. Łącze jest wolne albo przerwane, czekam dalej.",
  "plik.media_siec": "Połączenie się przerwało i plik przestał się wczytywać.", "plik.media_format": "Ta przeglądarka nie odtworzy tego formatu. Pobierz plik.",
});
Object.assign(SLOWNIK.en, {
  "plik.poprzedni": "Previous image", "plik.nastepny": "Next image", "plik.ktory": "{i} of {n}",
  "plik.media_laczy": "Loading the beginning…", "plik.media_cisza": "No data for 10 s. The connection is slow or broken, still waiting.",
  "plik.media_siec": "The connection dropped and the file stopped loading.", "plik.media_format": "This browser cannot play this format. Download the file.",
});

// Film i dźwięk z dysku floty strumieniem: przeglądarka prosi o kolejne kawałki (Range) i gra, zanim przyjdzie cały plik.
// 24.12 właściciel: film na iPhonie wisiał na kółku, bo podgląd ściągał najpierw całość. Cisza na łączu przez 10 s
// i każdy błąd mówią, co się dzieje; ponowienie wraca do tego samego miejsca z nowym biletem i gra dalej, jeśli grało.
const CISZA_MEDIOW_MS = 10_000;
// czeka na sieć: element pobiera, a nie ma czego pokazać; wstrzymany film z gotową klatką nie czeka na nic
const czekaNaDane = (el) => el.networkState === 2 && el.readyState < 3 && (!el.paused || el.readyState < 2);
function Odtwarzacz({ plik }) {
  const [url, setUrl] = useState(null);
  const [stan, setStan] = useState("laczy");                 // laczy | gotowy | cisza | siec | format | brak
  const [proba, setProba] = useState(0);
  const el = useRef(null), ruch = useRef(0), miejsce = useRef(0), gral = useRef(false);
  useEffect(() => {
    let zywy = true;
    setStan("laczy"); setUrl(null);
    ruch.current = Date.now();
    adresZBiletem(plik.path).then((u) => zywy && setUrl(u), (e) => zywy && setStan(e.status === 404 ? "brak" : "siec"));
    const zegar = setInterval(() => {
      const v = el.current;
      if (Date.now() - ruch.current > CISZA_MEDIOW_MS && (!v || czekaNaDane(v))) setStan((s) => (s === "laczy" || s === "gotowy" ? "cisza" : s));
    }, 1000);
    return () => { zywy = false; clearInterval(zegar); };
  }, [plik.path, proba]);
  const naRuch = () => {
    const v = el.current;
    ruch.current = Date.now();
    if (!v) return;
    if (v.readyState >= 2 && !v.seeking) miejsce.current = v.currentTime;
    if (v.readyState >= 2) setStan("gotowy");
    else setStan((s) => (s === "cisza" ? "laczy" : s));
  };
  const naStart = () => {
    if (miejsce.current) el.current.currentTime = miejsce.current;
    if (gral.current) el.current.play().catch(() => {});      // przeglądarka może chcieć kliknięcia: zostają przyciski filmu
    naRuch();
  };
  // kod 4 bez danych to zły format albo odmowa serwera; jedno małe pytanie mówi, które z nich
  const naBlad = async (zdarzenie) => {
    const v = zdarzenie.currentTarget, kod = v.error ? v.error.code : 0;
    const ok = await fetch(url, { headers: { Range: "bytes=0-0" }, cache: "no-store" }).then((r) => r.ok, () => false);
    if (el.current === v) setStan(ok && kod >= 3 ? "format" : "siec");
  };
  const zdarzenia = { ref: el, src: url && `${url}#t=0.001`, controls: true, preload: "metadata", onLoadedMetadata: naStart, onLoadedData: naRuch,
    onSeeking: () => { miejsce.current = el.current.currentTime; }, onProgress: naRuch, onTimeUpdate: naRuch, onPlay: () => { gral.current = true; naRuch(); },
    onPause: (e) => { if (el.current === e.currentTarget && !e.currentTarget.error) gral.current = false; },
    onError: naBlad };
  const gra = url && !["siec", "format", "brak"].includes(stan);
  return html`${gra && (plik.kind === "audio" ? html`<audio class="j-podglad-audio" ...${zdarzenia}></audio>`
      : html`<video class=${cx("j-podglad-obraz", stan === "laczy" && "is-laczy")} playsinline ...${zdarzenia}></video>`)}
    ${stan !== "gotowy" && html`<p class="j-podglad-uwaga" role="status">${(stan === "laczy" || stan === "cisza") && html`<${Spinner}/> `}${T(`plik.media_${stan}`)}</p>`}
    ${(stan === "cisza" || stan === "siec") && html`<${Przycisk} maly ikona="repeat" onClick=${() => setProba((n) => n + 1)}>${T("ui.ponow")}</${Przycisk}>`}`;
}

// przejście po obrazach rzędu w podglądzie: przyciski, strzałki klawiatury i przesunięcie palcem (bez powiększenia)
const PRZESUNIECIE_PX = 50;
function usePoGrupie(plik) {
  const grupa = plik.grupa || [], i = grupa.findIndex((p) => p.path === plik.path);
  const idz = (o) => { const p = grupa[i + o]; if (p) akcje.podglad({ ...p, grupa }); };
  const start = useRef(null);
  useEffect(() => {
    if (grupa.length < 2) return undefined;
    const klawisz = (e) => { const o = { ArrowLeft: -1, ArrowRight: 1 }[e.key]; if (o) { e.preventDefault(); idz(o); } };
    window.addEventListener("keydown", klawisz);
    return () => window.removeEventListener("keydown", klawisz);
  }, [plik.path]);
  if (grupa.length < 2) return null;
  return { grupa, i, idz, palec: {
    onTouchStart: (e) => { start.current = e.touches.length === 1 && !(window.visualViewport && window.visualViewport.scale > 1.01) ? e.touches[0] : null; },
    onTouchEnd: (e) => {
      const a = start.current, b = e.changedTouches[0];
      start.current = null;
      if (!a) return;
      const dx = b.clientX - a.clientX, dy = b.clientY - a.clientY;
      if (Math.abs(dx) > PRZESUNIECIE_PX && Math.abs(dx) > 1.5 * Math.abs(dy)) idz(dx < 0 ? 1 : -1);
    } } };
}

// 12.12: podgląd ucinał tekst do 60 tys. znaków, więc „zaznacz wszystko, kopiuj” z pliku promptu (131 tys.) dawało
// połowę promptu; podgląd trzyma do 2 mln znaków, a „Kopiuj całość” kopiuje cały plik
const PODGLAD_TEKST_MAKS = 2_000_000;
const podgladyTekstu = new Map();
function tekstPliku(path) {
  return czytajRaz(podgladyTekstu, path, () => api.fileBlob(path).then((b) => b.text()), (t) => t.length <= PODGLAD_TEKST_MAKS, 5);
}
function OknoPodgladu({ plik }) {
  const host = useHost();
  const [uwaga, pokazUwage] = useUwaga();
  const src = useObrazPliku(plik.kind === "image" && !plik.miniatura ? plik.path : null);
  const pdf = useAdresPliku(plik.kind === "pdf" ? plik.path : null);
  const [tekst, setTekst] = useState(null);
  const podglad = tekst ?? podgladyTekstu.get(plik.path)?.dane;
  const [blad, setBlad] = useState(false);
  useEffect(() => {
    if (plik.kind !== "text" && plik.kind !== "html") return undefined;
    let zywy = true;
    tekstPliku(plik.path).then((t) => zywy && setTekst(t), () => zywy && setBlad(true));
    return () => { zywy = false; };
  }, [plik.path]);
  const zamknij = () => akcje.podglad(null);
  const rzad = usePoGrupie(plik);
  const pozycje = akcjePliku(plik, host, pokazUwage, { wersje: useWersje(plik, true) }).filter((x) => x.id !== "podglad");
  if (plik.kind === "text" || plik.kind === "html") pozycje.push({ id: "kopiuj-calosc", ikona: "copy", tekst: T("plik.kopiuj_calosc"), akcja: !tekst ? undefined : async () => {
    try { await copyText(tekst); pokazUwage(T("plik.skopiowano_calosc", { n: tekst.length.toLocaleString() })); }
    catch (e) { pokazUwage(e.message || String(e), true); }
  } });
  const stopka = html`<div class="j-podglad-akcje">
    ${pozycje.map((x, i) => html`<${Przycisk} key=${x.id} rodzaj=${i === 0 ? "mocny" : "zwykly"} maly ikona=${x.ikona} disabled=${!x.akcja} onClick=${x.akcja}>${x.tekst}</${Przycisk}>`)}
    ${uwaga && html`<span class=${cx("j-plik-uwaga", uwaga.zle && "is-zle")} role="status">${uwaga.tekst}</span>`}</div>`;
  let tresc;
  if (plik.kind === "image") tresc = plik.miniatura || src ? html`<img class="j-podglad-obraz" src=${plik.miniatura || src} alt=${plik.name}/>` : src === false ? html`<p class="j-podglad-uwaga">${T("plik.nie_wczytano")}</p>` : html`<${Spinner}/>`;
  else if (plik.kind === "video" || plik.kind === "audio") tresc = html`<${Odtwarzacz} plik=${plik}/>`;
  else if (plik.kind === "pdf") {
    // /file (to samo pochodzenie co panel) tylko w <iframe sandbox>; link podglądu :9120 to inne pochodzenie z CSP
    // sandbox z serwera, więc ramka bez atrybutu sandbox (z nim Chrome blokuje przeglądarkę PDF w każdej ramce)
    tresc = pdf ? html`<iframe class="j-podglad-pdf" sandbox=${zTokenem() ? undefined : ""} src=${pdf} title=${plik.name} referrerpolicy="no-referrer"></iframe>
      <p class="j-podglad-uwaga">${T("plik.pdf_zapas")} <a class="j-link" href=${pdf} target="_blank" rel="noopener noreferrer">${T("plik.nowa_karta")}</a></p>`
      : pdf === false ? html`<p class="j-podglad-uwaga">${T("plik.nie_wczytano")}</p>` : html`<${Spinner}/>`;
  } else if (plik.kind === "text" || plik.kind === "html") {
    tresc = blad ? html`<p class="j-podglad-uwaga">${T("plik.nie_wczytano")}</p>`
      : html`<pre class="j-podglad-tekst" tabIndex="0">${podglad == null ? html`<${Spinner}/> ${T("plik.wczytuje")}` : podglad.slice(0, PODGLAD_TEKST_MAKS)}</pre>`;
  } else tresc = html`<p class="j-podglad-uwaga">${T("plik.bez_podgladu")}</p>`;
  return html`<${Okno} tytul=${plik.name} onZamknij=${zamknij} klasa="j-podglad" stopka=${stopka}>
    <p class="j-podglad-sciezka" title=${plik.path}>${hostPathOf(plik.path, host)}${plik.size != null ? ` · ${bytes(plik.size)}` : ""}</p>
    <div class=${cx("j-podglad-t", `is-${plik.kind}`)} ...${rzad ? rzad.palec : {}}>${tresc}</div>
    ${rzad && html`<div class="j-podglad-rzad">
      <${Przycisk} rodzaj="cichy" ikona="left" etykieta=${T("plik.poprzedni")} disabled=${rzad.i <= 0} onClick=${() => rzad.idz(-1)}/>
      <span aria-live="polite">${T("plik.ktory", { i: rzad.i + 1, n: rzad.grupa.length })}</span>
      <${Przycisk} rodzaj="cichy" ikona="right" etykieta=${T("plik.nastepny")} disabled=${rzad.i >= rzad.grupa.length - 1} onClick=${() => rzad.idz(1)}/></div>`}
  </${Okno}>`;
}

Zasoby.daj({ OknoPodgladu, tekstPliku });
