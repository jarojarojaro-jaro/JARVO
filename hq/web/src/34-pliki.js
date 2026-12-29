// Pliki w rozmowie (docs/HQ.md „Aplikacja”): karta pliku z miniaturą i akcjami (Podgląd, Pobierz, Kopiuj ścieżkę,
// Odpal dla HTML, Otwórz w nowej karcie, Kopiuj obraz, Pokaż w folderze), ścieżka floty w tekście (klik = podgląd),
// obraz z dysku floty w Markdownie; okno podglądu to pakiet „plik” (34-plik-podglad.js). Bezpieczeństwo (§16.4): blob tylko jako src obrazu, wideo i dźwięku
// albo <a download>; SVG nigdy jako blob (<img> z adresem /file, który ma CSP sandbox); „Otwórz w nowej karcie” zawsze
// na /file; PDF w <iframe sandbox> z /file, z linkiem zapasowym, gdy przeglądarka nie pokaże PDF w ramce. Bez logowania
// (127.0.0.1, docs/NATYWNIE.md W11) /file nie dostanie tokenu sesji: SVG jako data:, a nowa karta i PDF przez link
// podglądu :9120 (useSvgUrl, useAdresPliku, otworzPlik w 10-api.js); PDF z :9120 w ramce bez atrybutu sandbox, bo to
// inne pochodzenie z CSP sandbox z serwera, a w ramce z sandbox Chrome nie uruchomi przeglądarki PDF.

const jestSvg = (path) => /\.svg$/i.test(String(path || ""));
const krotkaSciezka = (path) => Sciezki.krotka(path);

// obraz z dysku floty: SVG z /file albo data: (bez bloba), reszta przez blob z autoryzacją (działa też bez logowania)
function useObrazPliku(path) {
  const svg = jestSvg(path);
  const blob = useBlobUrl(path && !svg ? path : null);
  const svgUrl = useSvgUrl(path && svg ? path : null);
  return svg ? svgUrl : blob;
}

function dotknijPliku(plik) {
  if ((plik.kind === "text" || plik.kind === "html") && !Zasoby.oszczednie()) Zasoby.wez("tekstPliku")?.(plik.path).catch(() => {});
}
function SciezkaPliku({ sciezka, kod, children }) {
  const plik = useMemo(() => fileFromPath(sciezka), [sciezka]);
  return html`<button type="button" class=${cx("j-sciezka", kod && "is-kod")} title=${sciezka}
    onPointerDown=${() => dotknijPliku(plik)} onClick=${() => akcje.podglad(plik)}>${children && children.length ? children : krotkaSciezka(sciezka)}</button>`;
}

function ObrazPliku({ sciezka, alt }) {
  const src = useObrazPliku(sciezka);
  return html`<button type="button" class="j-md-obraz" title=${sciezka} onClick=${() => akcje.podglad({ ...fileFromPath(sciezka), miniatura: src })}>
    ${src ? html`<img src=${src} alt=${alt || fileFromPath(sciezka).name} loading="lazy"/>` : html`<span>${fileFromPath(sciezka).name}</span>`}</button>`;
}

const IKONA_RODZAJU = { image: "palette", video: "play", audio: "mic", pdf: "book", text: "book", html: "globe", archive: "folder", doc: "book", other: "clip" };

function MiniaturaPliku({ plik, src }) {
  // obraz, który przeglądarka już ma (data URL wysłanej wiadomości), rysuje się w tej samej klatce co karta
  if (plik.kind === "image" && src) {
    const gotowy = src.startsWith("data:");
    return html`<span class="j-plik-mini is-obraz"><img loading=${gotowy ? "eager" : "lazy"} decoding=${gotowy ? "sync" : "async"} src=${src} alt=""/></span>`;
  }
  return html`<span class=${cx("j-plik-mini", `is-${plik.kind}`, src === false && "is-brak")}><${Ikona} n=${src === false ? "x" : IKONA_RODZAJU[plik.kind] || "clip"} r=${20}/></span>`;
}

// Rozmiary filmu i jego lżejszej wersji, pytane dopiero przy otwartym menu albo podglądzie
function useWersje(plik, otwarte) {
  const [wersje, setWersje] = useState(null);
  const path = otwarte && plik && plik.kind === "video" ? plik.path : null;
  useEffect(() => {
    if (!path) return undefined;
    let zywy = true;
    api.wersjePliku(path).then((w) => zywy && setWersje(w), () => {});   // bez rozmiarów menu nadal działa
    return () => { zywy = false; };
  }, [path]);
  return wersje;
}

// akcje pliku jako lista (menu karty i stopka podglądu); `uwaga` pokazuje wynik (skopiowano, pobieranie, błąd)
function akcjePliku(plik, host, uwaga, { miniatura, wersje } = {}) {
  const wykonaj = (fn, ok) => async () => {
    try { const wynik = await fn(); if (ok || typeof wynik === "string") uwaga(ok || wynik); } catch (e) { uwaga(e.message || String(e), true); }
  };
  const p = [
    { id: "podglad", ikona: "ext", tekst: T("plik.podglad"), akcja: () => akcje.podglad(miniatura ? { ...plik, miniatura } : plik) },
    { id: "pobierz", ikona: "dl", tekst: T("plik.pobierz"), akcja: wykonaj(() => downloadFile(plik)) },
    ...(wersje && wersje.lekka ? [{ id: "oryginal", ikona: "dl", tekst: T("plik.pobierz_oryginal", { rozmiar: bytes(wersje.oryginal) }),
      akcja: wykonaj(() => downloadFile(plik, true)) }] : []),
    { id: "kopiuj", ikona: "copy", tekst: T("plik.kopiuj_sciezke"),
      akcja: wykonaj(() => copyText(hostPathOf(plik.path, host)), T("plik.skopiowano")) },
  ];
  if (plik.kind === "html") p.unshift({ id: "odpal", ikona: "play", tekst: T("plik.odpal"), akcja: wykonaj(() => openSite(plik.path)) });
  if (plik.kind === "video") p.unshift({ id: "edytuj", ikona: "pen", tekst: T("plik.edytuj"), akcja: () => otworzEdytor(plik.path) });
  if (plik.kind === "image" && !jestSvg(plik.path)) {
    p.push({ id: "obraz", ikona: "copy", tekst: T("plik.kopiuj_obraz"), akcja: wykonaj(() => copyImage(plik), T("plik.obraz_w_schowku")) });
  }
  p.push({ id: "karta", ikona: "ext", tekst: T("plik.nowa_karta"), akcja: wykonaj(() => otworzPlik(plik.path)) });
  if (host.explorer) p.push({ id: "folder", ikona: "folder", tekst: T("plik.w_folderze"), akcja: wykonaj(() => api.reveal(plik.path), T("plik.otwieram_folder")) });
  return p;
}

// edytor filmów (pakiet „edytor”) nad bieżącym widokiem: `?n=edytor&p=<film>` w adresie, więc link i odświeżenie go otwierają
function otworzEdytor(sciezka) {
  akcje.podglad(null);
  Trasa.idz({ n: "edytor", p: sciezka }, { scal: true });
}

function useUwaga() {
  const [uwaga, setUwaga] = useState(null);
  const czas = useRef(0);
  useEffect(() => () => clearTimeout(czas.current), []);
  const pokaz = (tekst, zle) => {
    clearTimeout(czas.current);
    setUwaga({ tekst, zle });
    czas.current = setTimeout(() => setUwaga(null), zle ? 6000 : 2500);
  };
  return [uwaga, pokaz];
}

// karta pliku: miniatura i nazwa otwierają podgląd; obok Pobierz (Odpal dla HTML) i menu z resztą akcji; film ma
// wyraźny przycisk z napisem „Edytuj film” (26.11 właściciel: mały długopis był niewidoczny)
function KartaPliku({ plik, kompakt = false }) {
  const host = useHost();
  const [menu, setMenu] = useState(null);
  const [uwaga, pokazUwage] = useUwaga();
  const src = useObrazPliku(plik && plik.kind === "image" ? plik.path : null);
  const wersje = useWersje(plik, !!menu);
  if (!plik || !plik.path) return null;
  const pozycje = akcjePliku(plik, host, pokazUwage, { miniatura: src, wersje });
  const glowna = pozycje.find((x) => x.id === ({ html: "odpal", video: "edytuj" }[plik.kind] || "pobierz"));
  const opis = src === false ? T("plik.nie_wczytano")
    : [T(`plik.r_${plik.kind || "other"}`), plik.size != null ? bytes(plik.size) : null].filter(Boolean).join(" · ");
  return html`<div class=${cx("j-plik", kompakt && "is-kompakt", plik.kind === "image" && !kompakt && src !== false && "is-obraz")}
    data-plik=${plik.path}>
    <button type="button" class="j-plik-otworz" onPointerDown=${() => dotknijPliku(plik)} onClick=${() => akcje.podglad(src ? { ...plik, miniatura: src } : plik)} title=${plik.path}
      aria-label=${T("plik.otworz", { nazwa: plik.name })}>
      <${MiniaturaPliku} plik=${plik} src=${src}/>
      <span class="j-plik-t"><span class="j-plik-n">${plik.name}</span><span class="j-plik-o">${opis}</span></span>
    </button>
    <span class="j-plik-akcje">
      ${plik.kind === "video"
        ? html`<${Przycisk} rodzaj="glowny" maly ikona=${glowna.ikona} klasa="j-plik-edytuj" onClick=${glowna.akcja}>${glowna.tekst}</${Przycisk}>`
        : html`<${Przycisk} rodzaj="cichy" maly ikona=${glowna.ikona} etykieta=${glowna.tekst} podpowiedz=${glowna.tekst} onClick=${glowna.akcja}/>`}
      <${Przycisk} rodzaj="cichy" maly ikona="more" etykieta=${T("plik.wiecej", { nazwa: plik.name })}
        aria-haspopup="menu" aria-expanded=${menu ? "true" : "false"} onClick=${(e) => setMenu(e.currentTarget)}/>
    </span>
    ${uwaga && html`<span class=${cx("j-plik-uwaga", uwaga.zle && "is-zle")} role="status">${uwaga.tekst}</span>`}
    ${menu && html`<${Menu} kotwica=${menu} etykieta=${plik.name} onZamknij=${() => setMenu(null)}
      pozycje=${pozycje.filter((x) => x.id !== glowna.id)}/>`}
  </div>`;
}

// Obrazy jednej wiadomości w jednym niskim rzędzie, całe i bez pasków z nazwą, a gdy się nie mieszczą, przewijane w bok
// (24.12 właściciel: trzy zrzuty zajęły cały ekran rozmowy). Stuknięcie otwiera podgląd, a w nim przechodzi się po rzędzie.
// `obrazy`: [{plik, obraz}], `obraz` = gotowy adres z kompozytora (jak w KartaPliku)
function ObrazRzedu({ plik, obraz, grupa }) {
  const zDysku = useObrazPliku(obraz ? null : plik.path);
  const src = obraz || zDysku;
  return html`<button type="button" class="j-rzad-o" title=${plik.name} disabled=${!plik.path} data-plik=${plik.path || undefined}
    aria-label=${src === false ? `${plik.name}: ${T("plik.nie_wczytano")}` : T("plik.otworz", { nazwa: plik.name })}
    onClick=${() => akcje.podglad({ ...plik, grupa, miniatura: src })}>
    ${src ? html`<img src=${src} alt="" decoding=${obraz ? "sync" : "async"}/>` : html`<${Ikona} n=${src === false ? "x" : IKONA_RODZAJU.image} r=${20}/>`}</button>`;
}

function RzadObrazow({ obrazy }) {
  const grupa = obrazy.map((x) => x.plik).filter((p) => p.path);
  return html`<div class=${cx("j-rzad", obrazy.length === 1 && "is-jeden")}>${obrazy.map((x, i) =>
    html`<${ObrazRzedu} key=${x.plik.path || i} plik=${x.plik} obraz=${x.obraz} grupa=${grupa}/>`)}</div>`;
}

// pliki w odpowiedzi agenta: jeden obraz to duża karta, od dwóch obrazy idą w rząd
function PlikiAgenta({ pliki }) {
  const obrazy = pliki.filter((p) => p.kind === "image");
  const rzad = obrazy.length > 1;
  return html`<div class="j-pliki">${rzad && html`<${RzadObrazow} obrazy=${obrazy.map((plik) => ({ plik }))}/>`}
    ${pliki.filter((p) => !rzad || p.kind !== "image").map((p) => html`<${KartaPliku} key=${p.path} plik=${p}/>`)}</div>`;
}

// okno podglądu (sklep.podglad); jeden klucz dla całego rzędu, żeby przejście do następnego obrazu nie otwierało okna od nowa
function PodgladPliku() {
  const plik = useSklep((s) => s.podglad);
  // Tytuł wybranego obrazu jest już widoczny, nawet gdy kod podglądu dopiero się pobiera.
  const grupa = plik?.grupa;
  React.useLayoutEffect(() => {
    if (!grupa || grupa.length < 2) return undefined;
    const klawisz = (e) => {
      if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey || (e.key !== "ArrowLeft" && e.key !== "ArrowRight")) return;
      const obecny = sklep.stan().podglad;
      if (obecny?.grupa !== grupa) return;
      e.preventDefault();
      const i = grupa.findIndex((p) => p.path === obecny.path);
      const kolejny = grupa[i + (e.key === "ArrowRight" ? 1 : -1)];
      if (kolejny) akcje.podglad({ ...kolejny, grupa });
    };
    window.addEventListener("keydown", klawisz);
    return () => window.removeEventListener("keydown", klawisz);
  }, [grupa]);
  return plik ? html`<${Leniwy} pakiet="plik" nazwa="OknoPodgladu" key=${plik.grupa ? "grupa" : plik.path} plik=${plik}
    zastepczy=${html`<${Okno} tytul=${plik.name} onZamknij=${() => akcje.podglad(null)} klasa="j-podglad"><${Spinner}/></${Okno}>`}/>` : null;
}
