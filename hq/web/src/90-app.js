// Aplikacja Jarvo (wersja 2, docs/HQ.md „Aplikacja”): jeden czat na pierwszym planie, rozmówcy i rozmowy po lewej,
// Ustawienia jako strona (62-ustawienia.js), ekran startu w 38-start.js. Korzeń ma data-jarvo-korzen i leży nad całym
// dashboardem (position: fixed); na <html> stawia data-jarvo-app (powłoka Hermesa znika, reszta strony dostaje inert)
// i po pierwszym widoku data-jarvo-gotowe (zasłona startowa znika). Widoki z trasy (03-trasa.js): start, nowa,
// rozmówca, wątek, sesja, Aktualizacje, Mózg i Ustawienia (trzy ostatnie z pakietów na żądanie).

// ---- paski stanu nad wszystkim (spec §13.12): „Łączę ponownie…” (strumień przerwany od 5 s; pisać można dalej),
// aktualizacja w toku (neutralnie, bez czerwieni), awaria silnika, nieudane wczytanie aplikacji z ponowieniem,
// nowa wersja z „Odśwież” i kilka kart bez zamka
function Pasy() {
  const st = useSklep((s) => s.strumien, plytko);
  const silnik = useSklep((s) => s.silnik);
  const aktualizuje = useSklep((s) => !!(s.aktualizacja && s.aktualizacja.state === "updating"));
  const bladApp = useSklep((s) => s.blad_aplikacji);
  const odswiez = [T("ui.odswiez"), () => location.reload()];
  const pasy = [];
  if (aktualizuje) pasy.push(["aktualizacja", T("pasy.aktualizacja"), null]);
  else if (st.stan === "przerwany") pasy.push(["polaczenie", T("pasy.przerwane"), null]);
  if (silnik === "awaria" && !aktualizuje) pasy.push(["silnik", T("pasy.silnik"), odswiez]);
  if (bladApp) pasy.push(["aplikacja", T("pasy.aplikacja"), [T("ui.ponow"), () => akcje.wczytajAplikacje()]]);
  if (st.nowa_wersja) pasy.push(["wersja", T("pasy.nowa_wersja"), odswiez]);
  if (st.wielokarty) pasy.push(["karty", T("pasy.wielokarty"), null]);
  if (!pasy.length) return null;
  return html`<div class="j-pasy" role="status">${pasy.map(([k, tekst, akcja]) => html`<div key=${k} class=${`j-pas is-${k}`} data-pas=${k}>
    ${(k === "polaczenie" || k === "aktualizacja") && html`<${Spinner}/>`}<span>${tekst}</span>
    ${akcja && html`<button type="button" class="j-link" onClick=${akcja[1]}>${akcja[0]}</button>`}</div>`)}</div>`;
}

// Nowa wersja (hello.wersja ≠ pakiet tej karty, spec §15.3): karta schowana, bez szkicu, bez wiadomości w drodze
// i bez pracy w toku w swoich wątkach odświeża się sama (szkice i tak zostają w localStorage); inaczej zostaje pasek
// „Odśwież”. Sprawdzenie przy zmianie, przy schowaniu karty i co 30 s, z drugim sprawdzeniem po 2 s. Jedno
// samodzielne odświeżenie na wersję serwera (sessionStorage), więc rozjechany pakiet nie zapętli odświeżania.
function kartaBezczynna() {
  if (Trasa.chroniona()) return false;
  const s = sklep.stan();
  if (Object.values(s.wysylane).some((l) => (l || []).length)) return false;
  if (Os.doZatrzymania(Object.values(s.przebiegi)).length) return false;
  const trasa = Trasa.biezaca();
  const sz = s.szkice[Pisanie.kluczPola(trasa.watek, trasa.proba)];
  if (sz && (String(sz.tekst || "").trim() || (sz.pliki || []).length)) return false;
  return ![...document.querySelectorAll("[data-jarvo-korzen] [data-kompozytor]")].some((el) => String(el.value || "").trim());
}

// Aplikacja na telefonie w tle jest zamrożona (żadne „schowana karta” się nie wykona), więc po powrocie do niej przez
// pierwsze 15 s nowa wersja też odświeża się sama (23.11: właściciel na iPhonie dalej widział stary panel po wdrożeniu)
function useNowaWersja() {
  const nowa = useSklep((s) => s.strumien.nowa_wersja);
  useEffect(() => {
    if (!nowa) return undefined;
    let t = 0;
    const wersja = () => String(sklep.stan().wersja || "");
    const juz = () => { try { return sessionStorage.getItem("jarvo.odswiezono_dla") === wersja(); } catch (_) { return true; } };
    const wolno = () => navigator.onLine !== false && (document.visibilityState === "hidden"
      || (performance.now() - widocznaOd < 15000 && !(document.activeElement && document.activeElement.matches && document.activeElement.matches(POLE_PISANIA))));
    const sprobuj = () => {
      clearTimeout(t);
      if (!wolno() || juz() || !kartaBezczynna()) return;
      t = setTimeout(() => {
        if (!wolno() || juz() || !kartaBezczynna()) return;
        try { sessionStorage.setItem("jarvo.odswiezono_dla", wersja()); } catch (_) { return; }
        location.reload();
      }, 2000);
    };
    sprobuj();
    const co = setInterval(sprobuj, 30000);
    document.addEventListener("visibilitychange", sprobuj);
    window.addEventListener("online", sprobuj);
    return () => {
      clearTimeout(t); clearInterval(co);
      document.removeEventListener("visibilitychange", sprobuj);
      window.removeEventListener("online", sprobuj);
    };
  }, [nowa]);
}
let widocznaOd = 0;
document.addEventListener("visibilitychange", () => { if (document.visibilityState === "visible") widocznaOd = performance.now(); });
window.addEventListener("pageshow", () => { widocznaOd = performance.now(); });

// Stan aktualizacji (odznaka „⬆ N”, System): GET /update co minutę (karta schowana: tylko gdy coś trwa), co 5 s
// w trakcie i przy czekaniu na koniec pracy. Po 2 h czekania jedno przypomnienie na przeglądarkę (spec §15.3).
function useStanAktualizacji() {
  const poPracy = useSklep((s) => (s.aktualizacja && s.aktualizacja.po_pracy) || null);
  useEffect(() => {
    let t = 0, zyje = true;
    const krok = () => {
      const a = sklep.stan().aktualizacja || {};
      const szybko = a.state === "updating" || a.pending || !!a.po_pracy;
      t = setTimeout(async () => {
        if (szybko || document.visibilityState !== "hidden") await akcje.wczytajAktualizacje();
        if (zyje) krok();
      }, szybko ? 5000 : 60000);
    };
    krok();
    return () => { zyje = false; clearTimeout(t); };
  }, []);
  useEffect(() => {
    if (!poPracy || Pamiec.wez("jarvo.akt_przypomniano", null) === poPracy) return undefined;
    const t = setTimeout(() => {
      Pamiec.daj("jarvo.akt_przypomniano", poPracy);
      Komunikaty.pokaz(T("akt.wciaz_czeka"), { czas: 12000 });
    }, Math.max(0, (poPracy + 7200 - Date.now() / 1000) * 1000));
    return () => clearTimeout(t);
  }, [poPracy]);
}

// ---- edytor filmów (`?n=edytor&p=<film>`, „Edytuj film” przy pliku): pakiet „edytor” na cały ekran nad widokiem;
// zamknięcie zdejmuje parametry z adresu, skróty aplikacji milkną (edytor ma własne). Z `z=<id zadania>` ten sam pakiet
// pokazuje pracę Wideografa na żywo (EdytorNaZywo, 45-nazywo.js), a jego „Edytuj” podmienia `z` na `p`.
function OknoEdytora({ sciezka, zadanie }) {
  const pakiet = usePakiet("edytor");
  const Edytor = pakiet === "ok" ? Zasoby.wez(zadanie ? "EdytorNaZywo" : "VideoEditor") : null;
  const zamknij = useCallback(() => Trasa.idz({ n: null, p: null }, { scal: true }), []);
  useEffect(() => {
    Skroty.wstrzymaj(true);
    return () => Skroty.wstrzymaj(false);
  }, []);
  if (!Edytor) {
    return html`<div class="j-narzedzie" role="dialog" aria-modal="true" aria-label=${T("plik.edytuj")}>
      <div class="j-narzedzie-g"><${Przycisk} maly ikona="back" onClick=${zamknij}>${T("narzedzie.wroc")}</${Przycisk}><span>${T("plik.edytuj")}</span></div>
      <div class="j-narzedzie-t">${pakiet === "blad" ? html`<p role="status">${T("blad.ogolny")}</p>` : html`<${Spinner}/>`}</div>
    </div>`;
  }
  return html`<div class="thq-root j-edytor"><${FileCtx.Provider} value=${akcje.podglad}>
    <${Edytor} key=${zadanie || sciezka} path=${sciezka} zadanie=${zadanie} onClose=${zamknij}/></${FileCtx.Provider}></div>`;
}

// widoki z własną belką `NaglowekWidoku` (ta sama wysokość i krój co belka rozmowy): pusta belka nad nimi spychała
// ich tytuł 56 px niżej niż u rozmówcy
const WLASNY_NAGLOWEK = new Set(["aktualizacje", "os", "mozg", "ustawienia", "app"]);

function Gora({ trasa }) {
  const watek = useSklep((s) => (trasa.watek ? s.watki[trasa.watek] || (s.lista.wg_klucza[`w:${trasa.watek}`] || {}).watek : null));
  const otwarty = useSklep((s) => s.pasek.otwarty);
  const [edycja, setEdycja] = useState(false);
  useEffect(() => setEdycja(false), [trasa.watek]);
  const wWatku = trasa.widok === "watek";
  const tytul = wWatku ? (watek && watek.tytul) || T("watek.bez_tytulu") : "";
  // nagłówek h1 tylko w wątku (na starcie jest h1 powitania); tabIndex -1: tu wraca fokus po zmianie nazwy
  const telefon = useTelefon();
  const start = trasa.widok === "start" || trasa.widok === "nowa";
  // telefon: menu zawsze po lewej (lista rozmówców w wysuwanym pasku), na nowej rozmowie znak Jarva na środku
  return html`<header class=${cx("j-gora", (wWatku || trasa.rozmowca) && "is-watek", trasa.rozmowca && "is-rozmowca", trasa.proba && "is-widok")}>
    <${Przycisk} rodzaj="cichy" ikona="menu" etykieta=${T("pasek.pokaz")} klasa="j-menu-btn"
      aria-expanded=${String(!!otwarty)} aria-controls="jarvo-pasek"
      onClick=${() => sklep.zmien("pasek", (p) => ({ ...p, otwarty: true, zwiniety: false }))}/>
    ${telefon && start && html`<span class="j-gora-marka"><${LogoJarvo} rozmiar=${18}/><span>Jarvo</span></span>`}
    ${trasa.rozmowca && html`<${NaglowekRozmowcy} klucz=${trasa.rozmowca}/>`}
    ${wWatku && watek && edycja ? html`<${EdycjaTytulu} watek=${watek} onKoniec=${() => setEdycja(false)} klasa="j-gora-pole" fokusPo=".j-gora-t"/>`
      : tytul ? html`<h1 class="j-gora-t" tabIndex="-1" onDoubleClick=${() => watek && !watek.usuniety_at && setEdycja(true)}>${tytul}</h1>` : null}
    ${wWatku && watek && watek.usuniety_at && html`<span class="j-tag">${T("watek.w_koszu_tag")}</span>`}
    ${(wWatku ? Os.probna(trasa.watek, watek) : trasa.proba) && html`<span class="j-tag" title=${T("proba.opis")}>${T("proba.tag")}</span>`}
    <span class="j-rozpych"></span>
    ${wWatku && watek && html`<${MenuWatku} watek=${watek} onZmienNazwe=${() => setEdycja(true)}/>`}
  </header>`;
}

// regiony do F6 / Shift+F6: pasek → główna → szuflada
function przejdzRegion(wstecz) {
  const r = [...document.querySelectorAll("[data-jarvo-korzen] [data-region]")].filter((x) => x.offsetParent !== null);
  if (!r.length) return;
  const i = r.findIndex((x) => x.contains(document.activeElement));
  const cel = r[(i + (wstecz ? -1 : 1) + r.length) % r.length];
  (cel.querySelector("[data-fokus]") || cel).focus();
}

function useSkrotyAplikacji() {
  useEffect(() => {
    const doWatku = (krok) => {
      const s = sklep.stan(), t = Trasa.biezaca();
      const ids = s.lista.porzadek.map((k) => s.lista.wg_klucza[k].watek.id);
      if (!ids.length) return;
      const i = ids.indexOf(t.watek);
      const j = i < 0 ? (krok > 0 ? 0 : ids.length - 1) : Math.max(0, Math.min(ids.length - 1, i + krok));
      if (ids[j] === t.watek) return;
      Fokus.odloz("kompozytor");
      Trasa.idz({ widok: "watek", watek: ids[j] });
    };
    const nowa = () => { Fokus.odloz("kompozytor"); Trasa.idz({ widok: "nowa" }); };
    const usun = [
      Skroty.dodaj({ komb: "Mod+Shift+O", opis: "skroty.nowa", akcja: nowa }),
      Skroty.dodaj({ komb: "Mod+Shift+S", opis: "skroty.pasek", akcja: () => sklep.zmien("pasek", (p) => (window.innerWidth < 1024
        ? { ...p, otwarty: !p.otwarty } : { ...p, zwiniety: !p.zwiniety })) }),
      Skroty.dodaj({ komb: "Mod+,", opis: "skroty.ustawienia", akcja: () => Trasa.idz({ widok: "ustawienia" }) }),
      Skroty.dodaj({ komb: "Mod+/", opis: "skroty.pomoc", akcja: () => Trasa.idz({ widok: "ustawienia", sekcja: "system" }) }),
      // rozmówcy w stałej kolejności (centrum D7) i Mózg; działają też przy pisaniu
      ...[1, 2, 3, 4].map((n) => Skroty.dodaj({ komb: `Mod+${n}`, opis: `skroty.rozmowca_${n}`, wPolu: true, akcja: () => {
        const r = sklep.stan().rozmowcy[n - 1];
        if (r) otworzRozmowce(r);
      } })),
      Skroty.dodaj({ komb: "Mod+M", opis: "skroty.mozg", akcja: () => Trasa.idz({ widok: "mozg" }) }),
      Skroty.dodaj({ komb: "Alt+ArrowUp", opis: "skroty.poprzedni", akcja: () => doWatku(-1) }),
      Skroty.dodaj({ komb: "Alt+ArrowDown", opis: "skroty.nastepny", akcja: () => doWatku(1) }),
      Skroty.dodaj({ komb: "F6", opis: "skroty.region", wPolu: true, akcja: () => przejdzRegion(false) }),
      Skroty.dodaj({ komb: "Shift+F6", opis: "skroty.region_wstecz", wPolu: true, akcja: () => przejdzRegion(true) }),
      Skroty.dodaj({ komb: "/", opis: "skroty.pisz", akcja: () => {
        const el = [...document.querySelectorAll("[data-jarvo-korzen] [data-kompozytor]")].find((x) => x.offsetParent)
          || document.querySelector("[data-jarvo-korzen] [data-szukaj]");
        if (el) el.focus();
      } }),
    ];
    return () => usun.forEach((f) => f());
  }, []);
}

// telefon i wąski ekran: pasek rozmów wysuwa się ruchem palca w prawo z każdego miejsca (23.11 właściciel: „chcę sobie
// swipnąć na dashboard, jak jestem w czacie”) i chowa ruchem w lewo; pasek idzie za palcem, puszczenie po 30%
// szerokości albo szybki ruch kończy gest. Pionowe przewijanie, pola tekstu, tabele, kod i Mózg (własne
// przeciąganie) zostają bez zmian.
const BEZ_GESTU = "input, textarea, select, pre, .j-md-tab, .j-mozg, .j-wys, .j-menu, .j-okno, [data-bez-gestu]";
function useGestPaska(wlaczony, otwarty) {
  useEffect(() => {
    if (!wlaczony) return undefined;
    let g = null, el = null;
    const pasekEl = () => el.querySelector(".j-pasek"), zaslona = () => el.querySelector(".j-zaslona-paska");
    // nasłuch na dokumencie: układ (.j-uklad) montuje się później niż aplikacja (ekran poznania, wczytywanie)
    const start = (e) => {
      const t = e.touches[0];
      el = e.target.closest && e.target.closest(".j-uklad");
      g = el && e.touches.length === 1 && !e.target.closest(BEZ_GESTU) ? { x: t.clientX, y: t.clientY, t: performance.now(), dx: 0, ruch: null } : null;
    };
    const ruch = (e) => {
      if (!g) return;
      const t = e.touches[0];
      g.dx = t.clientX - g.x;
      const dy = t.clientY - g.y;
      if (g.ruch === null) {
        if (Math.abs(g.dx) < 10 && Math.abs(dy) < 10) return;
        g.ruch = Math.abs(g.dx) > Math.abs(dy) * 1.3 && (otwarty ? g.dx < 0 : g.dx > 0);
        if (!g.ruch) { g = null; return; }
        g.p = pasekEl(); g.w = g.p.offsetWidth;
        g.p.style.transition = "none"; g.p.style.visibility = "visible";
      }
      if (e.cancelable) e.preventDefault();         // gest paska, nie „wstecz” przeglądarki ani przewijanie w bok
      const x = otwarty ? Math.min(0, g.dx) : Math.min(0, g.dx - g.w);
      g.p.style.transform = `translateX(${x}px)`;
      const z = zaslona();
      if (z) { z.style.display = "block"; z.style.pointerEvents = "none"; z.style.opacity = String(1 + x / g.w); }
    };
    const koniec = () => {
      if (!g || !g.ruch) { g = null; return; }
      const v = Math.abs(g.dx) / Math.max(1, performance.now() - g.t);
      const otworz = (Math.abs(g.dx) > g.w * 0.3 || v > 0.5) !== otwarty;
      const { p } = g, z = zaslona();
      g = null;
      // dokończenie ruchu z miejsca, gdzie palec puścił; potem styl wraca do klas (is-wysuniety)
      p.style.transition = "transform .24s var(--j-serwo)";
      p.style.transform = otworz ? "translateX(0)" : "translateX(-102%)";
      if (z) { z.style.transition = "opacity .24s"; z.style.opacity = otworz ? "1" : "0"; }
      if (otworz !== otwarty) sklep.zmien("pasek", { otwarty: otworz, zwiniety: false });
      setTimeout(() => {
        p.style.transition = p.style.transform = p.style.visibility = "";
        if (z) z.style.display = z.style.opacity = z.style.transition = z.style.pointerEvents = "";
      }, 260);
    };
    const d = document;
    d.addEventListener("touchstart", start, { passive: true });
    d.addEventListener("touchmove", ruch, { passive: false });
    d.addEventListener("touchend", koniec);
    d.addEventListener("touchcancel", koniec);
    return () => {
      d.removeEventListener("touchstart", start); d.removeEventListener("touchmove", ruch);
      d.removeEventListener("touchend", koniec); d.removeEventListener("touchcancel", koniec);
    };
  }, [wlaczony, otwarty]);
}

// pierwsze spotkanie (37-poznajmy.js, pakiet „poznajmy”): otwarte, dopóki właściciel nie ma profilu i go nie pominął
// (poznanieOtwarte i rozmowcaNaStart: 03-trasa.js)

// Angielski słownik to osobny pakiet „en” (polski jest w rdzeniu): przy angielskim dashboardzie aplikacja czeka na
// niego pod zasłoną startową, żeby nie mignąć polskimi tekstami.
function AppJarvo() {
  const i18n = useHostI18n();
  HQ_LANG = (i18n && i18n.locale) || null;
  HQ_I18N = i18n;
  const jezyk = usePakiet(isPL() ? null : "en");
  return jezyk === "laduje" ? null : html`<${AplikacjaJarvo}/>`;
}

// Activity zachowuje DOM ostatnich rozmów, a odpina efekty (strumień, zegary, obserwatory,
// skróty). Aktywna jest pierwsza również dla skrótów i fokusu kompozytora. Zwykłe wątki
// i aplikacje osadzone w rozmowie mają własny cykl otwierania.
function Rozmowy({ klucz }) {
  const poprzednie = useRef([]);
  // Manifest może przyjść już po otwarciu linku lub gdy rozmowa jest schowana.
  const osadzone = useSklep((s) => s.aplikacje.some((a) => !a.strona)
    ? s.rozmowcy.filter((r) => s.aplikacje.some((a) => !a.strona && a.agent === r.cel)).map((r) => r.klucz)
    : null, plytko);
  const osadzona = osadzone?.includes(klucz);
  const aktywna = osadzona ? null : klucz;
  const lista = osadzone ? poprzednie.current.filter((k) => !osadzone.includes(k)) : poprzednie.current;
  const zapas = useSklep((s) => s.rozmowa_zapas);
  poprzednie.current = aktywna && lista[0] !== aktywna ? [aktywna, ...lista.filter((k) => k !== aktywna).slice(0, 4)]
    : !lista.length && zapas && !osadzone?.includes(zapas) ? [zapas] : lista;
  if (!React.Activity) return klucz && html`<${WidokRozmowcy} klucz=${klucz}/>`;
  return html`${osadzona && html`<${WidokRozmowcy} klucz=${klucz}/>`}
    ${poprzednie.current.map((k) => html`<${React.Activity} key=${k} mode=${k === aktywna ? "visible" : "hidden"}>
      <${OslonaWidoku} klucz=${k === aktywna ? k : null}><${WidokRozmowcy} klucz=${k}/></${OslonaWidoku}>
    </${React.Activity}>`)}`;
}

// rozmowa z rozmówcą (#/o/<klucz>): jego stały wątek; przed GET /app spinner, nieznany klucz = komunikat. Ze sklepu
// tylko id wątku: zmiana stanu rozmówcy (pracuje, wolny, kolejka; w turze omp kilka razy na sekundę) nie składa od
// nowa całego wątku, nagłówek i pasek czytają stan same
function WidokRozmowcy({ klucz }) {
  const watekId = useSklep((s) => { const r = s.rozmowcy.find((x) => x.klucz === klucz); return r ? r.watek_id || "" : null; });
  // agent z aplikacją w rozmowie (app/app.json bez własnej strony): jego rozmowa JEST aplikacją (66-aplikacje.js, pakiet
  // „aplikacje”); aplikacja z własną stroną ma osobny ekran #/app/<agent>, a rozmowa zostaje zwykłą rozmową
  const apl = useSklep((s) => { const r = s.rozmowcy.find((x) => x.klucz === klucz); return r && s.aplikacje.some((a) => a.agent === r.cel && !a.strona) ? r.cel : null; });
  const wczytane = useSklep((s) => s.gotowosc !== null || s.wersja !== null);
  if (watekId === null) {
    return wczytane ? html`<${Pusto} ikona="alert" tytul=${T("rozm.brak")}><a class="j-link" href="#/">${T("watek.do_startu")}</a></${Pusto}>`
      : html`<p class="j-pasek-pusto"><${Spinner}/></p>`;
  }
  if (apl) {
    return html`<${Leniwy} pakiet="aplikacje" nazwa="AplikacjaAgenta" key=${klucz} agent=${apl} watekId=${watekId} rozmowca=${klucz}
      zastepczy=${html`<${Watek} key=${watekId} id=${watekId || undefined} rozmowca=${klucz}/>`}/>`;
  }
  return html`<${ZReaktorem} watekId=${watekId} rozmowca=${klucz} zawsze=${klucz === "s:gpu"}/>`;
}

// wątek z REACTOREM serwera GPU z prawej (pakiet „reaktor”, 42-reaktor.js): u Kernela (s:gpu) zawsze, w każdej innej
// rozmowie (rozmówcy #/o/ i każdej z „Inne rozmowy” #/r/), gdy jej model jest z Local AI (sklep `lokalne` z licznika
// stopki, 33-stopka.js). Ta sama obwódka zawsze, więc zmiana modelu nie składa wątku od nowa
function ZReaktorem({ watekId, rozmowca, zawsze }) {
  const lokalny = useSklep((s) => (s.lokalne && s.lokalne[watekId]) || "");
  return html`<div class="j-z-reaktorem"><${Watek} key=${watekId} id=${watekId || undefined} rozmowca=${rozmowca}/>
    ${(zawsze || lokalny) && html`<${Leniwy} pakiet="reaktor" nazwa="ReaktorBok" model=${lokalny} watek=${watekId}/>`}</div>`;
}

// Odpowiedzi ze startu strony (hq/web/start.js) powstały, zanim karta zaczęła słuchać strumienia, a o zmianie z tej
// przerwy (agent skończył, nowa rozmowa) nie przyjdzie już żadna ramka: „pracuje” zostałoby w pasku do odświeżenia
// strony. Są więc wstępne, a pierwsze potwierdzenie strumienia pyta raz od nowa. Dopiero po pierwszych odpowiedziach,
// żeby spóźniona stara nie przykryła świeżej.
function useDaneStartu(wstepne) {
  const slucha = useSklep((s) => s.strumien.stan === "ok");
  useEffect(() => {
    if (!slucha || !wstepne.current) return;
    const [aplikacja, lista, nr] = wstepne.current;
    wstepne.current = null;
    aplikacja.then(() => akcje.wczytajAplikacje());
    lista.then(() => { if (akcje._lista === nr) akcje.wczytajListe(); });
  }, [slucha]);
}

function AplikacjaJarvo() {
  const trasa = useTrasa();
  const motyw = useMotyw(useSklep((s) => s.ustawienia.motyw));
  const paleta = useSklep((s) => s.ustawienia.paleta) || "jarvo";
  const pasek = useSklep((s) => s.pasek, plytko);
  const oknoAkt = useSklep((s) => s.okno_aktualizacji);
  const got = useSklep((s) => s.gotowosc);
  const poznanie = useSklep((s) => s.poznanie);
  const korzen = useRef(null), uklad = useRef(null);
  useWidokTelefonu();
  useSkrotyAplikacji();
  useNowaWersja();
  useStanAktualizacji();
  usePowiadomieniaRozmowcow();
  const telefon = useTelefon();
  const saRozmowcy = useSklep((s) => s.rozmowcy.length > 0);
  const rozmowcaTrasy = useSklep((s) => rozmowcaZTrasy(trasa, s.rozmowcy, s.aplikacje));
  useEffect(() => { if (rozmowcaTrasy) Trasa.idz({ widok: "rozmowca", rozmowca: rozmowcaTrasy }, { zastap: true, scal: true }); }, [rozmowcaTrasy]);
  // aplikacja z ramką w stałym gnieździe (AplGniazdo): trasa #/app/<agent> tylko pokazuje tę ramkę
  const ramki = useSklep((s) => s.apl_ramki);
  const ramkaApl = trasa.widok === "app" && ramki[trasa.agent] ? trasa.agent : null;

  const wstepne = useRef(null);
  React.useLayoutEffect(() => {
    const d = document.documentElement;
    d.setAttribute("data-jarvo-app", "");
    d.setAttribute("data-jarvo-gotowe", "");
    if (window.performance && performance.mark) performance.mark("jarvo:gotowe");
    Trasa.przywroc();
    Strumien.start();
    const start = [akcje.wczytajAplikacje(), akcje.wczytajListe()];
    if (window.__JARVO_START__) wstepne.current = [...start, akcje._lista];
    const haki = [
      // reset (przerwa dłuższa niż pierścień serwera, np. zablokowany telefon): lista i stan rozmówców od nowa, bo
      // `rozmowca.stan` przychodzi tylko przy zmianie (7.12: Kernel i Jarvo „pracuje” po końcu tury w czasie przerwy)
      Strumien.naZdarzenie("reset", () => { akcje.wczytajListe(); akcje.wczytajAplikacje(); }),
      Strumien.naZdarzenie("agenci.zmiana", () => akcje.wczytajAplikacje()),
      Strumien.naZdarzenie("watek.zmiana", (d) => akcje.poZmianie(d.watek)),
    ];
    return () => {
      haki.forEach((f) => f());
      Strumien.stop();
      ["data-jarvo-app", "data-jarvo-gotowe", "data-jarvo-wstepnie"].forEach((a) => d.removeAttribute(a));
    };
  }, []);

  useDaneStartu(wstepne);

  // zasłona startowa schodzi, gdy wiadomo, co pokazać (gotowość wczytana: pierwsze spotkanie na całym ekranie albo
  // układ z paskiem), najpóźniej po 2,5 s; bez tego nowa instalacja mignęłaby paskiem rozmów przed pytaniami. Bez
  // wybranego języka nie rysuje jeszcze nic (`bezJezyka`): dopiero gotowość mówi, czy to nowa osoba, której język wybiera
  // przeglądarka; po błędzie wczytania albo 8 s rysuje się tak jak zawsze
  const znanyStart = got !== null;
  const bladStartu = useSklep((s) => !!s.blad_aplikacji);
  const [bezJezyka, setBezJezyka] = useState(() => !chosenLocale());
  useEffect(() => {
    const d = document.documentElement;
    const t = setTimeout(() => { d.removeAttribute("data-jarvo-wstepnie"); setBezJezyka(false); }, znanyStart ? 200 : bezJezyka && !bladStartu ? 8000 : 2500);
    return () => clearTimeout(t);
  }, [znanyStart, bladStartu]);
  // Dopiero po pierwszym malowaniu i gotowości panelu. Dotknięcie odsuwa kolejną porcję pracy.
  useEffect(() => {
    if (!znanyStart) return undefined;
    const t = requestAnimationFrame(() => Zasoby.wTle(["plik", "krok", "ustawienia", "podagenci", "raporty", "osfloty", "stopka", "mozg", "kluczomp", "poznajmy"]));
    return () => cancelAnimationFrame(t);
  }, [znanyStart]);
  const naZapas = telefon && saRozmowcy && !!got && !poznanieOtwarte(got);
  useEffect(() => {
    if (naZapas && !Zasoby.oszczednie()) Zasoby.spokojnie(() => { if (!Trasa.biezaca().rozmowca) akcje.rozmowaNaZapas().catch(() => {}); });
  }, [naZapas]);
  // mózg podłączony poza pierwszym spotkaniem (Ustawienia › Połączenia, druga karta): profil jest, pierwszej sesji
  // jeszcze nie było, więc zaczyna się sama (raz na instalację pilnuje serwer)
  const polaczony = !!(got && got.model && got.model.polaczony);
  const bylPolaczony = useRef(null);
  useEffect(() => {
    if (!got) return;
    const przed = bylPolaczony.current;
    bylPolaczony.current = polaczony;
    if (przed === false && polaczony && got.profil_wlasciciela && got.pierwsza_sesja === "" && !poznanie) {
      akcje.zacznijPierwszaSesje().catch(() => {});
    }
  }, [polaczony, !!got]);

  // przejście w inne miejsce zamyka wysunięty pasek (telefon); ostatni wątek i rozmówca zostają w pamięci przeglądarki
  useEffect(() => {
    if (sklep.stan().pasek.otwarty) sklep.zmien("pasek", { otwarty: false });
    if (trasa.watek && !trasa.watek.startsWith("wp_")) Pamiec.daj("jarvo.ostatni_watek", trasa.watek);   // próba nie zostawia śladu
    if (trasa.rozmowca) Pamiec.daj("jarvo.ostatni_rozmowca", trasa.rozmowca);
  }, [trasa.widok, trasa.watek, trasa.rozmowca, trasa.proba, trasa.agent]);

  // pierwsze wejście bez adresu (#/) na komputerze: ostatni rozmówca, domyślnie pierwszy (centrum §3.3); telefon
  // zaczyna od nowej rozmowy (23.11 właściciel: „jak się otworzy, to powinien być nowy chat”), rozmówcy są w pasku.
  // Czeka na gotowość z GET /app: bez profilu właściciela zostaje pierwsze spotkanie (rozmowcaNaStart)
  const startowy = useRef(!location.hash || location.hash === "#/" || location.hash === "#");
  const wczytane = useSklep((s) => s.gotowosc !== null || s.wersja !== null);
  useEffect(() => {
    if (!saRozmowcy || !wczytane || !startowy.current) return;
    startowy.current = false;
    const klucz = rozmowcaNaStart(sklep.stan().gotowosc, telefon, Trasa.biezaca().widok, sklep.stan().rozmowcy,
      Pamiec.wez("jarvo.ostatni_rozmowca", null));
    if (klucz) Trasa.idz({ widok: "rozmowca", rozmowca: klucz }, { zastap: true });
  }, [saRozmowcy, wczytane]);

  // gotowość (karta na starcie): świeża po wyjściu z Ustawień (model mógł zostać połączony) i co 10 s, dopóki brama
  // nie odpowiada
  const brama = useSklep((s) => (s.gotowosc && s.gotowosc.brama) || null);
  const wUstawieniach = trasa.widok === "ustawienia";
  const bylyUstawienia = useRef(false);
  useEffect(() => {
    if (bylyUstawienia.current && !wUstawieniach) akcje.wczytajAplikacje();
    bylyUstawienia.current = wUstawieniach;
  }, [wUstawieniach]);
  useEffect(() => {
    if (!brama || brama === "ok") return undefined;
    const t = setInterval(() => akcje.wczytajAplikacje(), 10000);
    return () => clearInterval(t);
  }, [brama]);

  // wysunięty pasek na telefonie jest warstwą: treść obok nieaktywna, Esc zamyka, fokus wraca do przycisku menu
  const waski = useWaskiEkran();
  const pasekWarstwa = waski && pasek.otwarty;
  React.useLayoutEffect(() => { Bezwladnosc.pasek(pasekWarstwa); }, [pasekWarstwa]);
  useGestPaska(waski, pasek.otwarty);
  // <main> powłoki Hermesa nad aplikacją: bez roli, żeby czytnik nie widział dwóch głównych obszarów
  React.useLayoutEffect(() => {
    const m = korzen.current && korzen.current.parentElement && korzen.current.parentElement.closest("main");
    if (!m || m.hasAttribute("role")) return undefined;
    m.setAttribute("role", "none");
    return () => m.removeAttribute("role");
  }, []);
  // Hermes na każdy „selectstart” zmienia --selection-bg na <html>, co liczy na nowo styl całej strony (~30 ms, przy
  // 4× wolniejszym CPU ~250 ms przyciecia); aplikacja ma własny kolor zaznaczenia, więc zdarzenie zostaje w niej
  React.useLayoutEffect(() => {
    const el = korzen.current, stop = (e) => e.stopPropagation();
    if (el) el.addEventListener("selectstart", stop);
    return () => el && el.removeEventListener("selectstart", stop);
  }, []);

  if (bezJezyka && !znanyStart && !bladStartu) return html`<div class="jarvo-app" data-jarvo-korzen="" data-motyw=${motyw} data-paleta=${paleta} ref=${korzen}></div>`;
  // pierwsze spotkanie na całym ekranie: same pytania, bez paska rozmów i górnej belki; samo z siebie tylko na starcie,
  // bo #/nowa to jawne otwarcie rozmowy (Ustawienia › „Rozmawiaj z tym modelem”, „Nowa rozmowa”)
  if (!["watek", "ustawienia", "rozmowca", "aktualizacje", "os", "app"].includes(trasa.widok) && (poznanie === "trwa" || poznanie === "mozg" || (trasa.widok !== "nowa" && poznanieOtwarte(got)))) {
    return html`<div class="jarvo-app" data-jarvo-korzen="" data-motyw=${motyw} data-paleta=${paleta} lang=${isPL() ? "pl" : "en"} ref=${korzen}>
      <main class="j-poz-ekran" data-region="glowna" tabIndex="-1" aria-label=${T("poz.etykieta")}>
        <${EkranPoznania} key=${poznanie === "mozg" ? "mozg" : "poz"} poczatek=${poznanie === "mozg" ? "mozg" : "witaj"}
          koniec=${() => sklep.ustaw({ poznanie: null })}/>
      </main>
      <${Pasy}/>
      <${Toasty}/>
    </div>`;
  }
  const zastepczy = html`<p class="j-pasek-pusto"><${Spinner}/></p>`;
  let widok;
  if (trasa.widok === "watek") widok = html`<${ZReaktorem} key=${trasa.watek} watekId=${trasa.watek}/>`;
  else if (trasa.widok === "rozmowca") widok = null;
  else if (trasa.widok === "mozg") widok = html`<${Leniwy} pakiet="mozg" nazwa="MozgWidok" key="mozg" ekran=${true} zastepczy=${zastepczy}/>`;
  else if (trasa.widok === "aktualizacje") widok = html`<${Leniwy} pakiet="raporty" nazwa="Aktualizacje" key="raporty" ekran=${true} trasa=${trasa} zastepczy=${zastepczy}/>`;
  else if (trasa.widok === "os") widok = html`<${Leniwy} pakiet="osfloty" nazwa="OsFloty" key="osfloty" ekran=${true} trasa=${trasa} zastepczy=${zastepczy}/>`;
  else if (trasa.widok === "ustawienia") widok = html`<${Leniwy} pakiet="ustawienia" nazwa="Ustawienia" key="ustawienia" ekran=${true} trasa=${trasa} zastepczy=${zastepczy}/>`;
  // aplikacja agenta z manifestu jego profilu (aplikacje_agentow.py): pakiet „aplikacje” po wejściu; aplikacja z własną
  // stroną wczytaną z wyprzedzeniem (aplWyprzedz, 17-aplikacje-pamiec.js) ma ramkę w stałym gnieździe niżej, a trasa
  // tylko ją pokazuje
  else if (trasa.widok === "app") widok = ramkaApl ? null : html`<${Leniwy} pakiet="aplikacje" nazwa="AplikacjaAgenta" key=${trasa.agent}
    agent=${trasa.agent} zakladka=${trasa.zakladka || null} ekran=${true} zastepczy=${zastepczy}/>`;
  else widok = html`<${EkranStartu} key=${trasa.agent || "start"} agent=${trasa.widok === "nowa" ? trasa.agent : null} proba=${!!trasa.proba}/>`;
  return html`<div class="jarvo-app" data-jarvo-korzen="" data-motyw=${motyw} data-paleta=${paleta} lang=${isPL() ? "pl" : "en"} ref=${korzen}>
    <div class=${cx("j-uklad", pasek.zwiniety && "is-zwiniety", pasek.otwarty && "is-wysuniety")} ref=${uklad}>
      <${Pasek} trasa=${trasa} warstwa=${pasekWarstwa}/>
      <div class="j-zaslona-paska" onClick=${() => sklep.zmien("pasek", { otwarty: false })}></div>
      <main class=${cx("j-glowna", `is-${trasa.widok}`)} data-region="glowna" tabIndex="-1" aria-label=${T("glowna.etykieta")}>
        ${!WLASNY_NAGLOWEK.has(trasa.widok) && html`<${Gora} trasa=${trasa}/>`}
        <${OslonaWidoku} klucz=${Trasa.zbuduj(trasa)}>${widok}<${Rozmowy} klucz=${trasa.rozmowca || null}/></${OslonaWidoku}>
        ${Object.keys(ramki).length > 0 && html`<${OslonaWidoku} klucz="apl-gniazdo"><${Leniwy} pakiet="aplikacje" nazwa="AplGniazdo" widoczna=${ramkaApl}/></${OslonaWidoku}>`}
        ${telefon && (trasa.widok === "rozmowca" || trasa.widok === "app") && html`<${DokRozmowcow} trasa=${trasa}/>`}
      </main>
    </div>
    ${trasa.n === "edytor" && (trasa.p || trasa.z) && html`<${OknoEdytora} sciezka=${trasa.p} zadanie=${trasa.z}/>`}
    <${PodgladPliku}/>
    <${NaZywoOkno}/>
    <${OknoPytania}/>
    ${oknoAkt && html`<${Leniwy} pakiet="ustawienia" nazwa="OknoAktualizacji"/>`}
    <${Pasy}/>
    <${Toasty}/>
  </div>`;
}

// Bez lekkiego startu i tylko dla linku do konkretnej rozmowy: pytanie o modele
// startuje przed pierwszym renderem, a stopka współdzieli żądanie przez opcjeWatku.
if (!window.__JARVO_START__ && window.location?.hash) {
  const id = Trasa.biezaca().watek;
  if (id) Zasoby.wczytaj("stopka").then(() => Zasoby.wez("opcjeWatku")(id)).catch(() => {});
}

// Zakładkę /jarvo rejestruje loader (dist/index.js ze scripts/hqbuild.py): wczytuje ten pakiet dopiero na /jarvo
// i owija App w osłonę błędów. Aplikacja sama chowa powłokę Hermesa i zdejmuje zasłonę startową.
window.__JARVO_APP__ = { App: AppJarvo };
