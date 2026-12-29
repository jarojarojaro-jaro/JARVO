// Widok wątku (docs/HQ.md „Aplikacja”): oś czasu (role=log) z wiadomościami z 32-wiadomosc.js, „Nowe od tąd” (stała
// granica z liczby nieprzeczytanych przy otwarciu), przyklejenie do dołu przy nowych treściach (ResizeObserver),
// przycisk „Na dół”, wcześniejsze wiadomości przewijaniem w górę albo przyciskiem (pozycja przewijania zostaje),
// komunikaty dla czytnika ekranu (stan pracy, najwyżej jeden na 3 s) i kompozytor na dole. Menu wątku w nagłówku
// (Zmień nazwę, Przypnij, Szczegóły pracy, Eksportuj, Archiwizuj, Usuń) i okno pytań (praca w toku, trwałe usunięcie,
// wysyłka do więcej niż 3 agentów).

const OGLOSZENIA = { gotowe: "ogl.gotowe", czeka_na_zgode: "ogl.zgoda", blad: "ogl.blad", przerwane: "ogl.blad", zgubione: "ogl.blad" };

// region aria-live: jedno ogłoszenie na 3 s (późniejsze czeka i zastępuje wcześniejsze z kolejki)
function useOgloszenia() {
  const [tekst, setTekst] = useState("");
  const st = useRef({ ostatnie: 0, czeka: null, czas: 0 });
  useEffect(() => () => clearTimeout(st.current.czas), []);
  const oglos = useCallback((t) => {
    const s = st.current, teraz = Date.now();
    if (teraz - s.ostatnie >= 3000) { s.ostatnie = teraz; setTekst(t); return; }
    s.czeka = t;
    clearTimeout(s.czas);
    s.czas = setTimeout(() => { s.ostatnie = Date.now(); setTekst(s.czeka); s.czeka = null; }, 3000 - (teraz - s.ostatnie));
  }, []);
  return [tekst, oglos];
}

// Dopisek z API ani potwierdzenie nie są nową wysyłką z tego widoku. Przy kilku żądaniach
// potwierdzenie ostatniego może znowu odsłonić starsze, które nadal czeka na odpowiedź.
function usePrzewinPoWyslaniu(oczekujace, naDol) {
  const poprzednie = useRef(oczekujace);
  React.useLayoutEffect(() => {
    const ostatnia = oczekujace?.at(-1);
    const byly = poprzednie.current;
    poprzednie.current = oczekujace;
    if (ostatnia?.stan === "wysylanie" && !byly?.some((x) => x.klucz === ostatnia.klucz && x.stan === "wysylanie")) {
      naDol(true);
    }
  }, [oczekujace]);
}

// `przed`: treść na początku przewijanej osi (aplikacja agenta w rozmowie na telefonie, 66-aplikacje.js); z nią
// wcześniejsze wiadomości dochodzą tylko przyciskiem (samo dociąganie przy przewijaniu w górę odsuwałoby `przed`
// bez końca); `nadKompozytorem`: rząd nad polem wiadomości (szybkie wpisy aplikacji); `karta(tekst, pomin)`:
// odpowiedź agenta jako karta aplikacji albo null (wtedy zwykły tekst)
function Watek({ id, panel = 0, rozmowca = null, przed = null, nadKompozytorem = null, karta = null }) {
  const watek = useSklep((s) => s.watki[id] || (s.lista.wg_klucza[`w:${id}`] || {}).watek || null);
  const os = useSklep((s) => s.os[id]);
  // szkielety przebiegów (Os.szkielety): delta tekstu i myśli nie zmienia wątku, tylko żywy dymek (czyta przebieg po id)
  const przebiegi = useSklep((s) => Os.szkielety(s.przebiegi, id), plytko);
  const oczekujace = useSklep((s) => s.wysylane[id]);
  const szczegoly = useSklep((s) => s.ustawienia.szczegoly);
  const [blad, setBlad] = useState(null);
  const koordynator = (watek && watek.koordynator) || "jarvo";
  const scroller = useRef(null), tresc = useRef(null), gora = useRef(null);
  const naDole = useRef(true), kotwicaPrzed = useRef(null), stanOsi = useRef(null);
  const [pokazDol, setPokazDol] = useState(false);
  const [ogloszenie, oglos] = useOgloszenia();

  useEffect(() => {
    let zywy = true;
    setBlad(null);
    const wczytaj = () => akcje.otworzWatek(id).catch((e) => { if (zywy) setBlad(e); });
    Strumien.subskrybuj([id]).then(() => { if (zywy) wczytaj(); });
    const haki = [
      Strumien.naZdarzenie("watek.os", (d) => d.watek_id === id && akcje.dociagnijOs(id, d.pelny)),
      Strumien.naZdarzenie("przebieg.koniec", (d) => d.watek_id === id && akcje.dociagnijOs(id)),
      Strumien.naZdarzenie("reset", wczytaj),
    ];
    return () => { zywy = false; haki.forEach((f) => f()); Strumien.subskrybuj([]); akcje.zapomnijWatek(id); };
  }, [id]);

  // przeczytane: wątek otwarty i widoczny (także po powrocie do karty). Granica „do” = później z aktywności wątku
  // i zegara przeglądarki: nowa aktywność po wysłaniu (koniec przebiegu, druga odpowiedź) nie zostawia licznika
  const nieprzeczytane = watek && watek.nieprzeczytane;
  const aktywnosc = watek && watek.aktywnosc_at;
  useEffect(() => {
    const oznacz = () => {
      if (nieprzeczytane > 0 && document.visibilityState === "visible") {
        api.rozmowy.przeczytane(id, Math.max(aktywnosc || 0, Date.now() / 1000)).catch(() => {});
      }
    };
    oznacz();
    document.addEventListener("visibilitychange", oznacz);
    return () => document.removeEventListener("visibilitychange", oznacz);
  }, [id, nieprzeczytane, aktywnosc]);

  // „Nowe od tąd”: liczba nieprzeczytanych z chwili otwarcia, granica liczona raz po pierwszej stronie osi; w efekcie
  // układu (przed malowaniem), więc pierwsza klatka rozmowy stoi już na dole albo przy granicy. Zwykły efekt rysował
  // jedną klatkę od góry osi i dopiero potem skakał na dół (28.11: przeskok przy każdym przełączeniu rozmowy)
  const nieprzeczytane0 = useRef(null);
  if (nieprzeczytane0.current === null && watek) nieprzeczytane0.current = watek.nieprzeczytane || 0;
  const [granica, setGranica] = useState(undefined);
  React.useLayoutEffect(() => {
    if (granica === undefined && watek && os && !os.laduje) setGranica(Os.noweOdTad(os.pozycje, nieprzeczytane0.current || 0));
  }, [os, granica, watek]);

  // ten sam obiekt dla niezmienionej pozycji (Os.stabilny): ElementOsi (memo) rysuje tylko to, co się zmieniło
  const poprzednie = useRef(null);
  const pozycje = useMemo(() => {
    const p = Os.stabilny(Os.widok(os ? os.pozycje : [], przebiegi, { szczegoly, oczekujace }), poprzednie.current);
    poprzednie.current = new Map(p.map((x) => [x.id, x]));
    return p;
  }, [os, przebiegi, szczegoly, oczekujace]);
  // karty pracy przekazane w wątku: stan z tablicy na żywo (35-karty.js)
  const idsKart = useMemo(() => [...Os.kartyWatku(os ? os.pozycje : [])], [os]);
  useKartyWatku(id, idsKart);
  // ostatnia pozycja każdego przebiegu: pod nią zostaje wygasła zgoda
  const ostatnie = useMemo(() => {
    const m = {};
    for (const x of pozycje) if (x.rodzaj === "agent" && x.przebieg_id) m[x.przebieg_id] = x.id;
    return m;
  }, [pozycje]);
  // „[[czeka-na-tak]]”: ostatnia odpowiedź z planem bez odpowiedzi właściciela = przyciski Tak/Nie; odpowiedziana =
  // linia z odpowiedzią (pierwszy dymek właściciela po niej)
  const tak = useMemo(() => {
    const m = {};
    let pyta = null;
    for (const x of pozycje) {
      if (x.rodzaj === "agent" || x.rodzaj === "zywy") pyta = czekaNaTak(x) && x.rodzaj === "agent" ? x.id : null;
      else if (x.rodzaj === "wlasciciel" && pyta) { m[pyta] = String(x.tekst || "").slice(0, 90); pyta = null; }
    }
    if (pyta) m[pyta] = "czeka";
    return m;
  }, [pozycje]);
  stanOsi.current = os;

  // komunikaty czytnika: zmiana stanu przebiegu (gotowe, czeka na zgodę, błąd); pierwszy odczyt bez ogłoszeń
  const stany = useRef(null);
  useEffect(() => {
    const byly = stany.current || {}, nowe = {};
    for (const p of przebiegi) {
      nowe[p.id] = p.stan;
      if (stany.current && byly[p.id] !== p.stan && OGLOSZENIA[p.stan]) oglos(T(OGLOSZENIA[p.stan], { agent: nazwaAgenta(p.agent) }));
    }
    stany.current = nowe;
  }, [przebiegi]);

  // przewijanie: przyklejone do dołu, dopóki właściciel sam nie przewinie w górę
  const naDol = (gladko) => {
    const el = scroller.current;
    if (el) {
      const top = el.scrollHeight;
      // Długa wiadomość: nowy krok ma być widoczny od razu, nie po przejechaniu przez cały prompt.
      const blisko = gladko && top - el.scrollTop <= 2 * el.clientHeight;
      el.scrollTo({ top, behavior: blisko ? Ruch.zachowanie() : "auto" });
      pam.current.t = el.scrollTop;
    }
    naDole.current = true;
    setPokazDol(false);
  };
  // dół trzyma przewinięcie właściciela w górę; ruch w dół (gładkie przewinięcie na dół w toku, kotwica przeglądarki)
  // nie odkleja, więc treść dopisana w trakcie animacji dalej ciągnie oś na dół
  const pam = useRef({ t: 0 });
  const naScroll = () => {
    const el = scroller.current, t = el.scrollTop, d = el.scrollHeight - t - el.clientHeight <= 8;
    if (d || t < pam.current.t) naDole.current = d;
    pam.current.t = t;
    if (naDole.current === pokazDol) setPokazDol(!naDole.current);
  };
  // nowa treść (tresc) i zmiana wysokości samej osi (scroller: klawiatura telefonu zmienia --j-vh, a .jarvo-app jest
  // fixed, więc przeglądarka nie trzyma pozycji sama): przewinięcie z powrotem na dół, jeśli właściciel tam był
  useEffect(() => {
    const el = tresc.current;
    if (!el || !window.ResizeObserver) return undefined;
    const ro = new ResizeObserver(() => { if (naDole.current && !kotwicaPrzed.current) naDol(false); });
    ro.observe(el);
    if (scroller.current) ro.observe(scroller.current);
    // treść nad osią (panel aplikacji) rośnie po wczytaniu danych: dół zostaje na dole, bez skoku pod palcem
    const nad = el.previousElementSibling;
    if (nad) ro.observe(nad);
    return () => ro.disconnect();
  }, [!!przed]);
  // pierwsze ustawienie: na granicę „Nowe od tąd” albo na dół
  React.useLayoutEffect(() => {
    if (granica === undefined) return;
    const el = scroller.current, g = el && el.querySelector(".j-nowe");
    if (!g) { naDol(false); return; }
    // granica w górnej trzeci części; przewija tylko oś (scrollIntoView przesunąłby też korzeń aplikacji)
    el.scrollTop += g.getBoundingClientRect().top - el.getBoundingClientRect().top - el.clientHeight / 3;
    naDole.current = el.scrollHeight - el.scrollTop - el.clientHeight <= 8;
    setPokazDol(!naDole.current);
  }, [granica]);
  usePrzewinPoWyslaniu(oczekujace, naDol);
  // Przy dokładaniu historii mierz przesunięcie pierwszej starej pozycji, a nie odległość
  // od końca: w czasie pobierania na końcu może przybyć odpowiedź dowolnej wysokości.
  const wczesniej = () => {
    const el = scroller.current, o = stanOsi.current;
    if (!o?.przed || o.laduje || kotwicaPrzed.current) return;
    const wpis = el?.querySelector(".j-wczesniej")?.nextElementSibling;
    if (wpis) kotwicaPrzed.current = { wpis, y: wpis.getBoundingClientRect().top };
    akcje.wczesniejsze(id);
  };
  React.useLayoutEffect(() => {
    const el = scroller.current, k = kotwicaPrzed.current;
    if (!k || os?.laduje) return;
    kotwicaPrzed.current = null;
    if (!el || !k.wpis.isConnected) return;
    el.scrollTop += k.wpis.getBoundingClientRect().top - k.y;
    pam.current.t = el.scrollTop;
  }, [os]);
  useEffect(() => {
    const el = gora.current;
    if (!el || granica === undefined || przed || !window.IntersectionObserver) return undefined;
    const io = new IntersectionObserver((w) => { if (w.some((x) => x.isIntersecting)) wczesniej(); }, { root: scroller.current, rootMargin: "200px 0px 0px 0px" });
    io.observe(el);
    return () => io.disconnect();
  }, [granica, id, !!przed]);

  // upuszczone pliki gdziekolwiek w wątku trafiają do kompozytora
  const [nad, setNad] = useState(false);
  const zPlikami = (e) => e.dataTransfer && [...(e.dataTransfer.types || [])].includes("Files");
  const upusc = (e) => {
    if (!zPlikami(e)) return;
    e.preventDefault();
    setNad(false);
    akcje.doKompozytora(id, { pliki: [...e.dataTransfer.files], fokus: true });
  };

  // ctx stały między renderami (ElementOsi jest memo): nowy tylko przy zmianie wątku, ustawień albo języka; liczony
  // przed wczesnym returnem błędu (inaczej błąd ładowania wątku zmienia liczbę hooków i React gasi cały panel)
  const pl = isPL();
  // `jawne`: teksty między narzędziami widoczne w wiadomości (agenci Hermesa); rozmowca `s:…` to sesja omp
  const ctx = useMemo(() => ({ watek: id, k: id, koordynator, szczegoly, panel, pl, rozmowca, karta, jawne: !String(rozmowca || "").startsWith("s:") }),
    [id, koordynator, szczegoly, panel, pl, rozmowca, karta]);
  if (blad) {
    return html`<${Pusto} ikona="alert" tytul=${blad.status === 404 ? T("watek.brak") : blad.tekst ? blad.tekst() : String(blad)}>
      <a class="j-link" href="#/">${T("watek.do_startu")}</a></${Pusto}>`;
  }
  const wKoszu = !!(watek && watek.usuniety_at);
  return html`<div class=${cx("j-watek", nad && "is-nad")} onDragOver=${(e) => { if (zPlikami(e)) { e.preventDefault(); setNad(true); } }}
      onDragLeave=${(e) => { if (!e.currentTarget.contains(e.relatedTarget)) setNad(false); }} onDrop=${upusc}>
    <div class="j-watek-s" ref=${scroller} onScroll=${naScroll}>${przed}
      <div class="j-os" role="log" aria-live="off" tabIndex="0" aria-label=${(watek && watek.tytul) || T("watek.bez_tytulu")} ref=${tresc}>
        <div ref=${gora} class="j-os-gora"></div>
        ${os && os.przed && html`<button type="button" class="j-link j-wczesniej" disabled=${os.laduje} onClick=${wczesniej}>
          ${os.laduje ? html`<${Spinner}/>` : null}${T("os.wczesniejsze")}</button>`}
        ${!os && html`<p class="j-pasek-pusto"><${Spinner}/></p>`}
        ${os && !pozycje.length && html`<p class="j-os-pusto">${T("watek.pusty")}</p>`}
        ${pozycje.map((x) => html`<${React.Fragment} key=${x.id}>
          ${granica && granica === x.id && html`<div class="j-nowe" role="separator"><span>${T("watek.nowe_od_tad")}</span></div>`}
          <${ElementOsi} x=${x} ctx=${ctx} ostatniaPrzebiegu=${ostatnie[x.przebieg_id] === x.id} tak=${tak[x.id]}/></${React.Fragment}>`)}
      </div>
    </div>
    <p class="j-sr" aria-live="polite" aria-atomic="true">${ogloszenie}</p>
    <div class="j-dok">
      ${pokazDol && html`<button type="button" class="j-dodolu" onClick=${() => naDol(true)} aria-label=${T("watek.na_dol")}>
        <${Ikona} n="down" r=${18}/></button>`}
      ${rozmowca && html`<${BanerRozmowcy} klucz=${rozmowca}/>`}
      ${rozmowca && html`<${PasekPodagentow} klucz=${rozmowca}/>`}
      ${!wKoszu && html`<${BanerTrybu} watek=${id}/>`}
      ${!wKoszu && nadKompozytorem}
      ${wKoszu ? html`<div class="j-kosz-uwaga"><${Ikona} n="trash" r=${16}/><span>${T("watek.w_koszu_opis")}</span>
          <${Przycisk} maly onClick=${() => akcje.przywroc(id)}>${T("watek.przywroc")}</${Przycisk}></div>`
        : html`<${Kompozytor} key=${id} watek=${id} panel=${panel} koordynator=${koordynator} staly=${!!rozmowca} czat=${!!(watek && watek.czat)}/>`}
    </div>
  </div>`;
}

// pasek nad kompozytorem w rozmowie z rozmówcą: sesja w terminalu, kolejka w skrzynce albo rozmówca niedostępny
// (centrum §6: „nigdy ciche czekanie”; po 2 min jedno powiadomienie przeglądarki z 30-pasek.js)
function BanerRozmowcy({ klucz }) {
  const r = useSklep((s) => s.rozmowcy.find((x) => x.klucz === klucz));
  if (!r || !["terminal", "kolejka", "offline"].includes(r.stan)) return null;
  const tekst = r.stan === "offline" ? T("rozm.baner_offline", { powod: r.powod || T("rozm.offline") })
    : T(r.stan === "terminal" ? "rozm.baner_terminal" : "rozm.baner_kolejka", { n: r.czeka || 0 });
  return html`<div class=${cx("j-baner-rozm", `is-${r.stan}`)} role="status">
    <b><${LiniaStanu} r=${r} podglad=${false}/></b><span>${tekst}</span></div>`;
}

// pasek nad kompozytorem, gdy rozmowa idzie w trybie lekkim, rozmiar modelu lokalnego jest nieznany
// albo włączono ręczny tryb pełny na małym modelu lokalnym
function BanerTrybu({ watek }) {
  const info = useSklep((s) => (s.tryby || {})[watek] || null);
  if (!info || !info.lokalny) return null;
  const pokaz = info.tryb === "lekki" || info.nieznany_rozmiar || !!info.ostrzezenie;
  if (!pokaz) return null;
  const lekki = info.tryb === "lekki";
  const tekst = info.ostrzezenie
    ? (isPL() ? info.ostrzezenie : info.ostrzezenie_en || info.ostrzezenie)
    : (isPL() ? info.powod : info.powod_en || info.powod);
  const cel = lekki ? "pelny" : "lekki";
  const etykieta = lekki ? T("tryb.przelacz_pelny") : T("tryb.przelacz_lekki");
  const przelacz = () => Komendy.wykonaj({ watek, tekst: `/tryb ${cel}` }).catch((e) => akcje._blad(e));
  return html`<div class=${cx("j-baner-rozm j-baner-tryb", lekki ? "is-lekki" : "is-uwaga")} role="status">
    <span>${tekst}</span>
    <span class="j-rozpych"></span>
    <button type="button" class="j-link" onClick=${przelacz}>${etykieta}</button></div>`;
}

// nagłówek rozmowy z rozmówcą: znak agenta ze stanem, nazwa w kroju nagłówków, opis, z prawej sygnał stanu (kwadrat
// i słowo, czerwień = pracuje) i „wspólna rozmowa” z kanałami jednej historii, gdy poza panelem jest terminal
function NaglowekRozmowcy({ klucz }) {
  const r = useSklep((s) => s.rozmowcy.find((x) => x.klucz === klucz));
  // agent z aplikacją z własną stroną (manifest `strona`): z rozmowy wraca się do niej przyciskiem w nagłówku
  const apl = useSklep((s) => (r ? s.aplikacje.find((a) => a.agent === r.cel && a.strona) || null : null));
  if (!r) return null;
  const opis = (!isPL() && r.opis_en) || r.opis, st = stanRozmowcy(r);
  const kanaly = ["panel", r.zaplecze === "omp" && "terminal"].filter(Boolean);
  return html`<${AwatarRozmowcy} r=${r} rozmiar=${32}/>
    <div class="j-gora-rozm"><h1 class="j-gora-t" tabIndex="-1">${nazwaRozmowcy(r)}</h1>
      ${opis && html`<p class="j-gora-opis">${opis}</p>`}</div>
    <span class=${`j-sygn is-${st}`}><i aria-hidden="true"></i>${slowoStanu(r)}</span>
    ${kanaly.length > 1 && html`<span class="j-wspolna" title=${T("rozm.wspolna_opis")}><span class="j-wspolna-t">${T("rozm.wspolna")}</span><small>${kanaly.join(" · ")}</small></span>`}
    ${apl && html`<a class="j-gora-apl" href=${Trasa.zbuduj({ widok: "app", agent: r.cel })} aria-label=${T("rozm.do_aplikacji")}
      style=${{ "--apl": apl.akcent || "var(--j-uwaga)" }}><span aria-hidden="true">${apl.ikona}</span><span class="j-gora-apl-t">${T("rozm.do_aplikacji")}</span></a>`}
    ${r.watek_id && html`<${MenuRozmowcy} watekId=${r.watek_id}/>`}`;
}

// ------------------------------------------------------------------------------------------------- nagłówek wątku
// tytuł do zmiany w miejscu: Enter zapisuje, Esc wraca, pusty tytuł nie przechodzi (serwer też go odrzuca)
// fokusPo: selektor, na który wraca fokus po zapisie albo Esc (wiersz listy, nagłówek wątku)
function EdycjaTytulu({ watek, onKoniec, klasa, fokusPo }) {
  const [t, setT] = useState(watek.tytul || "");
  const ref = useRef(null), klawisz = useRef(false);
  useEffect(() => { if (ref.current) { ref.current.focus(); ref.current.select(); } }, []);
  // fokus wraca tylko po Enter/Esc; klik gdzie indziej zostawia go tam, gdzie właściciel kliknął
  const koniec = () => { if (fokusPo && (klawisz.current || ref.current === document.activeElement)) Fokus.odloz(fokusPo); onKoniec(); };
  const zapisz = async () => {
    const nowy = t.trim().slice(0, 120);
    koniec();
    if (nowy && nowy !== watek.tytul) await akcje.zmienWatek(watek.id, { tytul: nowy });
  };
  return html`<input ref=${ref} class=${cx("j-tytul-pole", klasa)} value=${t} maxLength="120" aria-label=${T("watek.zmien_nazwe")}
    onInput=${(e) => setT(e.target.value)} onBlur=${zapisz}
    onKeyDown=${(e) => {
      if (e.key === "Enter") { e.preventDefault(); klawisz.current = true; e.currentTarget.blur(); }
      if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); setT(watek.tytul || ""); koniec(); }
    }}/>`;
}

// stała rozmowa z rozmówcą (#/o/<klucz>) nie ma menu wątku (nazwy, kosza), więc eksport całej historii i poziom
// szczegółów pracy mają tu własne „Więcej” (30.11: pierwsza osoba spoza nas nie miała jak wysłać nam rozmowy z Jarvem)
function MenuRozmowcy({ watekId }) {
  const [kotwica, setKotwica] = useState(null);
  const szczegoly = useSklep((s) => s.ustawienia.szczegoly);
  const pozycje = [
    { id: "eksport", ikona: "dl", tekst: T("watek.eksportuj"), akcja: () => akcje.eksport(watekId) },
    { id: "szczegoly", ikona: "spark", tekst: T(szczegoly ? "watek.prosty" : "watek.szczegoly"),
      akcja: () => sklep.zmien("ustawienia", { szczegoly: !szczegoly }) }];
  return html`<${Przycisk} rodzaj="cichy" ikona="more" etykieta=${T("watek.menu")} aria-haspopup="menu"
      aria-expanded=${kotwica ? "true" : "false"} onClick=${(e) => setKotwica(e.currentTarget)}/>
    ${kotwica && html`<${Menu} kotwica=${kotwica} etykieta=${T("watek.menu")} pozycje=${pozycje} onZamknij=${() => setKotwica(null)}/>`}`;
}

function MenuWatku({ watek, onZmienNazwe }) {
  const [kotwica, setKotwica] = useState(null);
  const szczegoly = useSklep((s) => s.ustawienia.szczegoly);
  const pozycje = pozycjeMenuWatku(watek, { onZmienNazwe });
  // wąski ekran: koło zębate z nagłówka wątku jest tutaj (mniej ikon w nagłówku telefonu)
  if (window.innerWidth < 1024) {
    pozycje.push({ oddzielnik: true }, { id: "ustawienia", ikona: "gear", tekst: T("pasek.ustawienia"),
      akcja: () => Trasa.idz({ widok: "ustawienia" }) });
  }
  pozycje.splice(watek.usuniety_at ? 0 : 2, 0,
    { id: "szczegoly", ikona: "spark", tekst: T(szczegoly ? "watek.prosty" : "watek.szczegoly"),
      akcja: () => sklep.zmien("ustawienia", { szczegoly: !szczegoly }) },
    { id: "eksport", ikona: "dl", tekst: T("watek.eksportuj"), akcja: () => akcje.eksport(watek.id) });
  return html`<${Przycisk} rodzaj="cichy" ikona="more" etykieta=${T("watek.menu")} aria-haspopup="menu"
      aria-expanded=${kotwica ? "true" : "false"} onClick=${(e) => setKotwica(e.currentTarget)}/>
    ${kotwica && html`<${Menu} kotwica=${kotwica} etykieta=${T("watek.menu")} pozycje=${pozycje} onZamknij=${() => setKotwica(null)}/>`}`;
}

// ------------------------------------------------------------------------------------------------- okno pytań
// praca w toku przy archiwum lub koszu (zatrzymać czy pozwolić skończyć), wysyłka do wielu agentów i trwałe usunięcie
function OknoPytania() {
  const p = useSklep((s) => s.pytanie);
  if (!p) return null;
  const nie = () => p.odpowiedz(null);
  if (p.rodzaj === "praca") {
    const d = p.dane || {};
    const n = (d.przebiegi || []).length + (d.karty || []).length;
    return html`<${Okno} tytul=${T("pytanie.praca_t")} onZamknij=${nie} stopka=${html`
      <${Przycisk} rodzaj="cichy" onClick=${nie}>${T("ui.anuluj")}</${Przycisk}>
      <${Przycisk} onClick=${() => p.odpowiedz("zostaw")}>${T("pytanie.zostaw")}</${Przycisk}>
      <${Przycisk} rodzaj="mocny" data-fokus="" onClick=${() => p.odpowiedz("zatrzymaj")}>${T("pytanie.zatrzymaj")}</${Przycisk}>`}>
      <p class="j-okno-p">${T("pytanie.praca", { n: Math.max(1, n) })}</p></${Okno}>`;
  }
  if (p.rodzaj === "wielu") {
    return html`<${Okno} tytul=${T("pytanie.wielu_t", { n: (p.dane || {}).n || 0 })} onZamknij=${nie} stopka=${html`
      <${Przycisk} rodzaj="cichy" onClick=${nie}>${T("ui.anuluj")}</${Przycisk}>
      <${Przycisk} rodzaj="mocny" data-fokus="" onClick=${() => p.odpowiedz(true)}>${T("kompozytor.wyslij")}</${Przycisk}>`}>
      <p class="j-okno-p">${T("pytanie.wielu_opis")}</p></${Okno}>`;
  }
  return html`<${Okno} tytul=${T("pytanie.usun_t")} onZamknij=${nie} stopka=${html`
    <${Przycisk} rodzaj="cichy" data-fokus="" onClick=${nie}>${T("ui.anuluj")}</${Przycisk}>
    <${Przycisk} rodzaj="niebezpieczny" ikona="trash" onClick=${() => p.odpowiedz(true)}>${T("pytanie.usun")}</${Przycisk}>`}>
    <p class="j-okno-p">${T("pytanie.usun_opis")}</p></${Okno}>`;
}
