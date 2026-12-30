// Trasy w aplikacji (docs/HQ.md „Aplikacja”): ścieżka dashboardu to dokładnie /jarvo, więc widok niesie hash.
//   #/                     start          #/nowa[/<agent>]           nowa rozmowa (bez agenta: „Do:” ostatni wybór z tego
//                          urządzenia, także „Zwykła rozmowa”; na świeżej instalacji Jarvo); …?proba=1: rozmowa próbna
//   #/o/<rozmówca>         stała rozmowa z rozmówcą (klucz f:<profil> albo s:<wpis>, centrum §4)
//   #/r/<watek>            wątek          #/r/<watek>/m/<pozycja>    wątek przewinięty do pozycji
//   #/mozg                 Mózg Jarva (pakiet „mozg” na żądanie)
//   #/aktualizacje         Aktualizacje: lista spraw (pakiet „raporty”)
//   #/aktualizacje/historia[/<dzień RRRR-MM-DD>][/<rodzaj>]   wszystkie wpisy dnia z kalendarzem (domyślnie najnowszy
//                          dzień), filtr = agent albo jarvo-daily-brief; adres z dniem albo rodzajem działa też bez „historia”
//   #/aktualizacje/<dzień>/brief   poranny brief z tego dnia jako ekrany
//   #/os[/<dzień RRRR-MM-DD>][?q=<fraza>]  Oś floty: zadania floty z dnia (domyślnie dziś), z q szukanie we wszystkich
//                          dniach; pakiet „osfloty”
//   #/ustawienia[/<sekcja>[/<pod>]]   strona Ustawień      …?n=<narzędzie>&p=<ścieżka>   narzędzie na pełny ekran
//                          (edytor z `z=<id zadania>`: podgląd pracy Wideografa na żywo, 45-nazywo.js)
//   #/app/<agent>[/<widok>] aplikacja agenta z manifestu profilu (pakiet „aplikacje”, 66-aplikacje.js)
// parsuj/zbuduj są czyste (testy node); reszta dotyka location i sessionStorage.

const Trasa = (() => {
  const WATEK = /^wp?_[0-9a-f]{21}$/, PROFIL = /^[a-z0-9-]{1,64}$/;
  const SEKCJA = /^[a-z0-9-]{1,32}$/, ROZMOWCA = /^[fs]:[A-Za-z0-9][A-Za-z0-9_-]{0,63}$/;
  const RODZAJ = /^[A-Za-z0-9][A-Za-z0-9_.-]{0,127}$/, DZIEN = /^\d{4}-(0[1-9]|1[0-2])-(0[1-9]|[12]\d|3[01])$/;
  const NARZEDZIA = ["edytor"];
  const KLUCZ_PO_LOGOWANIU = "jarvo.po_logowaniu";
  const dekoduj = (s) => { try { return decodeURIComponent(s); } catch (_) { return ""; } };

  function parsuj(hash) {
    const h = String(hash || "").replace(/^#/, "");
    const i = h.indexOf("?");
    const cz = (i < 0 ? h : h.slice(0, i)).split("/").filter(Boolean).map(dekoduj);
    const q = new URLSearchParams(i < 0 ? "" : h.slice(i + 1));
    let t = { widok: "start" };
    const [a, b, c, d] = cz;
    if (a === "nowa" && !b) t = { widok: "nowa" };
    else if (a === "nowa" && PROFIL.test(b || "")) t = { widok: "nowa", agent: b };
    else if (a === "o" && ROZMOWCA.test(b || "")) t = { widok: "rozmowca", rozmowca: b };
    else if (a === "r" && WATEK.test(b || "")) t = { widok: "watek", watek: b };
    else if (a === "mozg" && !b) {
      t = { widok: "mozg" };                               // źródło, część, grupa i notatka Mózgu (pola 63-mozg.js)
      const mq = ["z", "k", "g", "o"].filter((p) => q.get(p)).map((p) => `${p}=${encodeURIComponent(q.get(p))}`).join("&");
      if (mq) t.mq = mq;
    }
    else if (a === "os" && (!b || (DZIEN.test(b) && !c))) {
      t = b ? { widok: "os", dzien: b } : { widok: "os" };
      if ((q.get("q") || "").trim()) t.q = q.get("q").slice(0, 200);
    } else if (a === "aktualizacje") {
      t = { widok: "aktualizacje" };
      if (b === "historia") t.historia = true;
      // stary adres Przeglądu dnia prowadzi na listę, która go zastąpiła
      const [x, y] = b === "historia" ? [c, d] : b === "przeglad" ? [] : [b, c];
      const [dz, rodz] = DZIEN.test(x || "") ? [x, y] : [null, x];
      if (dz) t.dzien = dz;
      if (RODZAJ.test(rodz || "") && !DZIEN.test(rodz)) t.rodzaj = rodz;
    } else if (a === "ustawienia") {
      t = { widok: "ustawienia" };
      if (SEKCJA.test(b || "")) { t.sekcja = b; if (SEKCJA.test(c || "")) t.pod = c; }
    } else if (a === "app" && PROFIL.test(b || "")) {
      t = { widok: "app", agent: b };
      if (SEKCJA.test(c || "")) t.zakladka = c;
    }
    if (t.widok === "nowa" && q.get("proba") === "1") t.proba = true;
    const n = q.get("n");
    if (NARZEDZIA.includes(n)) {
      t.n = n;
      if (q.get("p")) t.p = q.get("p");
      if (/^t_[0-9a-f]{4,32}$/.test(q.get("z") || "")) t.z = q.get("z");
    }
    return t;
  }

  function zbuduj(t) {
    t = t || {};
    const e = encodeURIComponent;
    let s = "#/";
    if (t.widok === "nowa") s += t.agent ? `nowa/${e(t.agent)}` : "nowa";
    else if (t.widok === "rozmowca" && t.rozmowca) s += `o/${e(t.rozmowca).replace(/%3A/g, ":")}`;
    else if (t.widok === "watek" && t.watek) s += `r/${e(t.watek)}`;
    else if (t.widok === "mozg") return s + "mozg" + (t.mq ? "?" + t.mq : "");
    else if (t.widok === "os") s += "os" + (t.dzien ? `/${e(t.dzien)}` : "");
    else if (t.widok === "aktualizacje") {
      const historia = t.dzien ? t.historia && t.rodzaj === "brief" : t.historia || ["historia", "przeglad"].includes(t.rodzaj);
      s += "aktualizacje" + (historia ? "/historia" : "") + (t.dzien ? `/${e(t.dzien)}` : "") + (t.rodzaj ? `/${e(t.rodzaj)}` : "");
    }
    else if (t.widok === "ustawienia") s += "ustawienia" + (t.sekcja ? `/${e(t.sekcja)}${t.pod ? "/" + e(t.pod) : ""}` : "");
    else if (t.widok === "app" && t.agent) s += `app/${e(t.agent)}` + (t.zakladka ? `/${e(t.zakladka)}` : "");
    const q = t.widok === "os" && t.q ? [`q=${e(t.q)}`] : t.widok === "nowa" && t.proba ? ["proba=1"] : [];
    if (t.n) { q.push(`n=${e(t.n)}`); if (t.p) q.push(`p=${e(t.p)}`); if (t.z) q.push(`z=${e(t.z)}`); }
    return q.length ? `${s}?${q.join("&")}` : s;
  }

  // ---- przeglądarka
  const sluchacze = new Set();
  // Podczas edycji także odczyt Reacta pomiędzy zmianą adresu a hashchange musi widzieć stary widok.
  let ochrona = null;
  const adres = () => ochrona ? ochrona.hash : location.hash;
  const biezaca = () => parsuj(adres());
  function chron(zapytaj) {
    const moja = { hash: location.hash, stan: history.state, zapytaj };
    ochrona = moja;
    const zamykana = (e) => { e.preventDefault(); e.returnValue = true; };
    window.addEventListener("beforeunload", zamykana);
    if (!bezHistorii) document.addEventListener("click", klikOdnosnika);
    return () => {
      if (ochrona === moja) ochrona = null;
      window.removeEventListener("beforeunload", zamykana);
      if (!bezHistorii) document.removeEventListener("click", klikOdnosnika);
    };
  }
  function powiadom() {
    if (ochrona && location.hash !== ochrona.hash) {
      // Wstecz i odnośnik zmieniają adres, zanim przyjdzie zdarzenie. Nie odmontowuj formularza.
      const cel = location.hash, stan = history.state, url = location.pathname + location.search;
      const wstecz = !bezHistorii && ochrona.stan?.mozgPoprz === cel;
      if (wstecz) history.pushState(ochrona.stan, "", url + ochrona.hash);
      else history.replaceState(ochrona.stan, "", url + ochrona.hash);
      ochrona.zapytaj(() => {
        if (wstecz) history.back();
        else { history.replaceState(stan, "", url + cel); powiadom(); }
      });
      return;
    }
    sluchacze.forEach((f) => f());
  }

  // iPhone i iPad: przesunięcie od lewej krawędzi to systemowe „wstecz” Safari, którego strona nie zatrzyma; z wpisami
  // historii w panelu ten sam ruch otwierał pasek i cofał widok naraz (26.11: „double swipe”). Tam przejścia w panelu
  // zastępują wpis zamiast dokładać nowy, więc krawędź otwiera tylko pasek.
  const bezHistorii = typeof navigator !== "undefined" && (/iPad|iPhone|iPod/.test(navigator.userAgent || "")
    || (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1));

  // przejście: obiekt trasy, zmiana częściowa ({...biezaca, ...zmiana}) albo gotowy hash
  function idz(cel, { zastap = false, scal = false } = {}) {
    const hash = typeof cel === "string" ? cel : zbuduj(scal ? { ...biezaca(), ...cel } : cel);
    if (hash === (location.hash || "#/")) return;
    if (ochrona) { ochrona.zapytaj(() => idz(hash, { zastap })); return; }
    if (zastap || bezHistorii) {
      history.replaceState(zastap ? history.state : null, "", location.pathname + location.search + hash);
      powiadom();
    } else location.hash = hash;
  }
  // Na iPhonie zastępujemy wpis. Przy otwartym szkicu nie dodajemy do historii odrzuconego przejścia.
  function klikOdnosnika(e) {
    const a = e.target && e.target.closest && e.target.closest("a[href^='#/']");
    if (!a || e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey
      || (a.target && a.target !== "_self")) return;
    e.preventDefault();
    idz(a.getAttribute("href"));
  }
  if (bezHistorii && typeof document !== "undefined") document.addEventListener("click", klikOdnosnika);

  function sluchaj(f) {
    if (!sluchacze.size) window.addEventListener("hashchange", powiadom);
    sluchacze.add(f);
    return () => { sluchacze.delete(f); if (!sluchacze.size) window.removeEventListener("hashchange", powiadom); };
  }

  // przed przejściem na logowanie (401) i raz po powrocie z niego
  function zapamietaj() {
    try { sessionStorage.setItem(KLUCZ_PO_LOGOWANIU, location.hash || ""); } catch (_) { /* tryb prywatny */ }
  }
  // Hermes przy wczytaniu strony dopisuje ?profile= i gubi hash, więc link prosto do wątku albo Ustawień
  // (/jarvo#/r/…) otwierałby start. Pierwszy widok dokumentu bierze hash z adresu wczytania (Navigation Timing),
  // tylko gdy dokument wczytano na /jarvo; kolejne wejścia na /jarvo w tym samym dokumencie już nie.
  let startDokumentu = true;
  function hashStartu() {
    if (!startDokumentu) return "";
    startDokumentu = false;
    try {
      const n = performance.getEntriesByType("navigation")[0];
      const u = n && new URL(n.name);
      return u && /\/jarvo\/?$/.test(u.pathname) ? u.hash : "";
    } catch (_) { return ""; }
  }
  function przywroc() {
    let h = "";
    try { h = sessionStorage.getItem(KLUCZ_PO_LOGOWANIU) || ""; sessionStorage.removeItem(KLUCZ_PO_LOGOWANIU); } catch (_) { /* jw. */ }
    h = hashStartu() || h;                                // świeży link wygrywa ze starym hashem sprzed logowania
    if (h && h !== "#/" && (!location.hash || location.hash === "#/")) idz(zbuduj(parsuj(h)), { zastap: true });
  }

  return { parsuj, zbuduj, biezaca, idz, sluchaj, zapamietaj, przywroc, bezHistorii, adres, chron, chroniona: () => !!ochrona };
})();

// trasa w komponencie: przerysowanie przy każdej zmianie hasha
function useTrasa() {
  const hash = React.useSyncExternalStore(Trasa.sluchaj, Trasa.adres);
  return useMemo(() => Trasa.parsuj(hash), [hash]);
}

// pierwsze spotkanie (37-poznajmy.js, pakiet „poznajmy”): otwarte, dopóki właściciel nie ma profilu i go nie pominął;
// profil zapisuje się przed pokazem „co umiemy”, więc po odświeżeniu w pokazie otwiera je szkic. Pamięć przeglądarki
// jest wspólna dla adresu, a pod tym samym portem może stanąć inna instalacja (po `jarvo uninstall`, JARVO_ROOT): szkic
// i „Dokończę później” niosą jej identyfikator z GET /app i cudze się nie liczą. „true” to zapis sprzed identyfikatora.
const Instalacja = { id: "" };
const POZNANIE_POMINIETE = "jarvo.poznanie.pominiete.v1";
const POZNANIE_SZKIC = "jarvo.poznanie.szkic.v1";      // odpowiedzi i krok w tej przeglądarce, dopóki spotkanie trwa
const poznaniePominiete = () => { const p = Pamiec.wez(POZNANIE_POMINIETE, false); return p === true || (!!p && p === Instalacja.id); };
function szkicPoznania() {
  const s = Pamiec.wez(POZNANIE_SZKIC, null);
  return s && (s.instalacja || "") === Instalacja.id ? s : null;
}
const poznanieOtwarte = (got) => !!got && !poznaniePominiete() && (!got.profil_wlasciciela || !!(szkicPoznania() || {}).krok);
// Język, który panel ustawia sam: nowej osobie pierwszy język przeglądarki (pl* = polski, każdy inny = angielski), a na
// jej następnym urządzeniu ten z pierwszego spotkania. null = nic do zmiany: wybrany wcześniej albo spotkanie już było.
function jezykNaStart({ gotowosc, wlasciciel }, wybrany, przegladarki) {
  if (wybrany || !gotowosc) return null;
  if (gotowosc.profil_wlasciciela) return wlasciciel && wlasciciel.jezyk === "en" ? "en" : null;
  return poznanieOtwarte(gotowosc) ? (/^pl/i.test(przegladarki[0] || "") ? "pl" : "en") : null;
}
// pierwsze wejście bez adresu (#/): klucz rozmówcy, do którego idzie komputer, albo null (telefon, inny widok niż
// start, otwarte pierwsze spotkanie: nowy właściciel najpierw odpowiada na pytania i podłącza mózg)
function rozmowcaNaStart(got, telefon, widok, lista, ostatni) {
  if (telefon || widok !== "start" || poznanieOtwarte(got) || !lista.length) return null;
  return (lista.find((x) => x.klucz === ostatni) || lista[0]).klucz;
}

// dokąd prowadzi rozmówca (lista rozmówców, dok na telefonie, ⌘1–⌘4): agent z aplikacją z własną stroną (manifest
// `strona`, 66-aplikacje.js AplStrona) otwiera się na niej (#/app/<agent>), jego rozmowa jest pod „Rozmowa” w aplikacji;
// reszta (też aplikacja w rozmowie, bez `strona`) do swojej rozmowy
const trasaRozmowcy = (r, aplikacje) => ((aplikacje || []).some((a) => a.agent === r.cel && a.strona)
  ? { widok: "app", agent: r.cel } : { widok: "rozmowca", rozmowca: r.klucz });
// jedna stała rozmowa ma jeden ekran, z nagłówkiem, paskiem subagentów i dokiem: #/app/<agent> aplikacji bez własnej
// strony i #/r/<watek> z powiadomienia, źródła albo szukania prowadzą na #/o/<rozmówca>; null = trasa zostaje
function rozmowcaZTrasy(trasa, rozmowcy, aplikacje) {
  const r = trasa.widok === "watek" ? rozmowcy.find((x) => x.watek_id === trasa.watek)
    : trasa.widok === "app" && aplikacje.some((a) => a.agent === trasa.agent && !a.strona) ? rozmowcy.find((x) => x.cel === trasa.agent) : null;
  return r ? r.klucz : null;
}
