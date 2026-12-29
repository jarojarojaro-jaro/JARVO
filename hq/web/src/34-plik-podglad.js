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
});
Object.assign(SLOWNIK.en, {
  "plik.poprzedni": "Previous image", "plik.nastepny": "Next image", "plik.ktory": "{i} of {n}",
});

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
  const blob = useBlobUrl(plik.kind === "video" || plik.kind === "audio" ? plik.path : null);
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
  const pozycje = akcjePliku(plik, host, pokazUwage).filter((x) => x.id !== "podglad");
  if (plik.kind === "text" || plik.kind === "html") pozycje.push({ id: "kopiuj-calosc", ikona: "copy", tekst: T("plik.kopiuj_calosc"), akcja: !tekst ? undefined : async () => {
    try { await copyText(tekst); pokazUwage(T("plik.skopiowano_calosc", { n: tekst.length.toLocaleString() })); }
    catch (e) { pokazUwage(e.message || String(e), true); }
  } });
  const stopka = html`<div class="j-podglad-akcje">
    ${pozycje.map((x, i) => html`<${Przycisk} key=${x.id} rodzaj=${i === 0 ? "mocny" : "zwykly"} maly ikona=${x.ikona} disabled=${!x.akcja} onClick=${x.akcja}>${x.tekst}</${Przycisk}>`)}
    ${uwaga && html`<span class=${cx("j-plik-uwaga", uwaga.zle && "is-zle")} role="status">${uwaga.tekst}</span>`}</div>`;
  let tresc;
  if (plik.kind === "image") tresc = plik.miniatura || src ? html`<img class="j-podglad-obraz" src=${plik.miniatura || src} alt=${plik.name}/>` : src === false ? html`<p class="j-podglad-uwaga">${T("plik.nie_wczytano")}</p>` : html`<${Spinner}/>`;
  else if (plik.kind === "video" || plik.kind === "audio") {
    tresc = blob === false ? html`<p class="j-podglad-uwaga">${T("plik.nie_wczytano")}</p>` : !blob ? html`<${Spinner}/>`
      : plik.kind === "audio" ? html`<audio class="j-podglad-audio" src=${blob} controls></audio>`
        : html`<video class="j-podglad-obraz" src=${blob} controls playsinline></video>`;
  }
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
