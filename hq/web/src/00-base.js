// Jarvo HQ: wspólne podstawy. Pliki src/*.js są sklejane (w kolejności nazw) w jedno IIFE
// przez scripts/build.py, więc stałe z tego pliku są widoczne w następnych.

const SDK = window.__HERMES_PLUGIN_SDK__;
const React = SDK.React;
const { useState, useEffect, useRef, useMemo, useCallback } = SDK.hooks;
const html = htm.bind(React.createElement);

const PLUGIN = "jarvo-hq";

const cx = (...xs) => xs.filter(Boolean).join(" ");

// Język HQ = język dashboardu Hermesa (przełącznik w lewym dolnym rogu). Polski albo angielski:
// każdy inny język dashboardu dostaje angielskie HQ. Bez jawnego wyboru: polski, a nowej osobie wybiera język
// przeglądarka, zanim zobaczy pierwszy ekran (jezykNaStart w 03-trasa.js).
// App ustawia HQ_LANG i HQ_I18N z kontekstu i18n przy każdym renderze (<html lang> zmienia się dopiero po renderze).
let HQ_LANG = null, HQ_I18N = null, HQ_WYBRANY = null;      // HQ_WYBRANY: wybór w tej karcie, gdy localStorage jest zablokowany
function chosenLocale() {
  try { return localStorage.getItem("hermes-locale") || HQ_WYBRANY; } catch (_) { return HQ_WYBRANY; }
}
const isPL = () => {
  const chosen = chosenLocale();
  return !chosen || String(HQ_LANG || chosen).toLowerCase().startsWith("pl");
};
const L = (pl, en) => (isPL() ? pl : en);
// język dashboardu Hermesa (kontekst i18n)
const useHostI18n = (SDK && SDK.useI18n) || (() => null);
// Zmiana języka całego panelu: przez i18n dashboardu, więc klasyczne strony Hermesa mówią tak samo; bez niego
// hermes-locale w localStorage i odświeżenie. Angielski słownik (osobny pakiet) wchodzi wcześniej, więc otwarty widok
// zostaje na miejscu i nie miga drugim językiem.
async function ustawJezyk(j) {
  if (j !== "pl") await Zasoby.wczytaj("en");
  HQ_LANG = HQ_WYBRANY = j;
  if (HQ_I18N && HQ_I18N.setLocale) { HQ_I18N.setLocale(j); return; }
  try {
    localStorage.setItem("hermes-locale", j);
    if (localStorage.getItem("hermes-locale") === j) location.reload();
  } catch (_) { /* bez trwałego zapisu język zostaje w karcie, odświeżenie zgubiłoby wybór */ }
}

// Pakiety na żądanie (docs/HQ.md §2f): build (scripts/hqbuild.py) wstawia mapę {nazwa: {js, css, zalezy}} w miejsce
// znacznika; w pełnym pakiecie (demo, testy) mapy nie ma i wszystko jest już wczytane. Pakiet rejestruje swoje nazwy
// przez W.__pakiet; zależności (np. Oś floty ↔ Aktualizacje) ładują się równolegle, a nazwy z drugiego pakietu dostają
// wartość, gdy ten dojdzie. Wejście pakietu (komponent) bierze się przez Zasoby.wez po Zasoby.daj w pliku pakietu.
// Odczyty współdzielone przez dotknięcie i widok. W pamięci zostaje tylko treść, nigdy decyzja o akcji.
function czytajRaz(pamiec, klucz, pobierz, zachowaj = () => true, limit = 50) {
  const poprzedni = pamiec.get(klucz);
  if (poprzedni?.trwa) return poprzedni.trwa;
  const wpis = { dane: poprzedni?.dane };
  wpis.trwa = pobierz().then((d) => {
    if (zachowaj(d)) { wpis.dane = d; wpis.trwa = null; }
    else if (pamiec.get(klucz) === wpis) pamiec.delete(klucz);
    return d;
  }, (e) => {
    if (pamiec.get(klucz) === wpis) pamiec.delete(klucz);
    throw e;
  });
  pamiec.set(klucz, wpis);
  if (pamiec.size > limit) pamiec.delete(pamiec.keys().next().value);
  return wpis.trwa;
}

const Zasoby = (() => {
  const P = ((m) => (typeof m === "object" ? m : null))("@@PAKIETY@@");
  const W = window.__JARVO_W__ = window.__JARVO_W__ || {};
  const skrypt = document.currentScript;
  const baza = ((skrypt && skrypt.src) || "").replace(/[^/]*$/, "");
  const pliki = {}, uzup = [], gotowe = new Set(), przygotowane = new Set();
  W.__pakiet = (nazwa, eksport, uzupelnij) => {
    Object.assign(W, eksport);
    uzup.push(uzupelnij);
    uzup.forEach((f) => f());
    gotowe.add(nazwa);
  };
  // Skrypt, który przyszedł, ale nie zgłosił pakietu (wywrócił się przy starcie), to błąd: następna próba pobiera go od nowa.
  const plik = (url, css, nazwa) => pliki[url] || (pliki[url] = new Promise((ok, nie) => {
    const el = document.createElement(css ? "link" : "script");
    if (css) { el.rel = "stylesheet"; el.href = url; setTimeout(ok, 3000); } else { el.src = url; el.async = true; }
    el.onload = () => (css || gotowe.has(nazwa) ? ok() : nie(new Error(`pakiet ${nazwa} nie wstał`)));
    el.onerror = () => (css ? ok() : nie(new Error(`nie wczytano ${url}`)));
    (css ? document.head : document.body).appendChild(el);
  }).catch((e) => { delete pliki[url]; throw e; }));
  const zbior = (nazwa) => {
    const z = new Set(), kolejka = [nazwa];
    while (kolejka.length) {
      const n = kolejka.shift();
      if (z.has(n) || !P[n]) continue;
      z.add(n);
      kolejka.push(...(P[n].zalezy || []));
    }
    return [...z];
  };
  // Praca na zapas (pakiety, strony aplikacji, rozmowa) czeka na bezczynność i sekundę bez dotknięcia i klawisza.
  // Uruchamiana w chwili wejścia w rozmowę zabierała jej procesor: na telefonie było widać ją dopiero po 0,7 s.
  let ruch = 0;
  for (const typ of ["pointerdown", "keydown"]) window.addEventListener(typ, () => { ruch = Date.now(); }, { capture: true, passive: true });
  const bezczynnie = window.requestIdleCallback ? (f) => window.requestIdleCallback(f, { timeout: 5000 }) : (f) => setTimeout(f, 50);
  const spokojnie = (f) => {
    const jeszcze = ruch + 1000 - Date.now();
    if (jeszcze > 0) setTimeout(() => spokojnie(f), jeszcze);
    else bezczynnie(() => (ruch + 1000 > Date.now() ? spokojnie(f) : f()));
  };
  const oszczednie = () => !!(navigator.connection && navigator.connection.saveData);
  const naZapas = (f) => {
    if (!oszczednie()) spokojnie(() => { if (!oszczednie()) f(); });
  };
  return {
    spokojnie, oszczednie, naZapas,
    gotowy: (nazwa) => !P || !P[nazwa] || zbior(nazwa).every((n) => gotowe.has(n) || !P[n].js),
    wczytaj(nazwa) {
      if (!P || !P[nazwa]) return Promise.resolve();
      return Promise.all(zbior(nazwa).flatMap((n) => [P[n].js && plik(baza + P[n].js, false, n), P[n].css && plik(baza + P[n].css, true)]
        .filter(Boolean))).then(() => undefined);
    },
    daj: (nazwy) => Object.assign(W, nazwy),
    wez: (nazwa) => W[nazwa],
    // pakiety widoków po kolei w spokojnej chwili (bez oszczędzania danych): pierwsze wejście w widok bez czekania na pakiet
    wTle(nazwy) {
      if (!P || oszczednie()) return;
      const dalej = (i) => i < nazwy.length && naZapas(() => {
        const nazwa = nazwy[i];
        this.wczytaj(nazwa).then(() => {
          const przygotuj = W[`przygotuj_${nazwa}`];
          if (przygotuj) naZapas(() => {
            if (przygotowane.has(nazwa)) return;
            przygotowane.add(nazwa);
            przygotuj();
          });
          dalej(i + 1);
        }, () => dalej(i + 1));
      });
      dalej(0);
    },
  };
})();

// Pakiet na żądanie w komponencie: "ok" | "laduje" | "blad"; null = nic nie trzeba. Zmiana `proba` wczytuje jeszcze raz.
// Stan pamięta, którego pakietu dotyczy: po zmianie `nazwa` wynik poprzedniego się nie liczy.
function usePakiet(nazwa, proba = 0) {
  const naStart = () => ({ nazwa, stan: !nazwa || Zasoby.gotowy(nazwa) ? "ok" : "laduje" });
  const [s, ustawStan] = useState(naStart);
  useEffect(() => {
    const ustaw = (stan) => ustawStan((p) => (p.nazwa === nazwa && p.stan === stan ? p : { nazwa, stan }));
    if (!nazwa || Zasoby.gotowy(nazwa)) { ustaw("ok"); return undefined; }
    let zywy = true;
    ustaw("laduje");
    Zasoby.wczytaj(nazwa).then(() => zywy && ustaw("ok"), () => zywy && ustaw("blad"));
    return () => { zywy = false; };
  }, [nazwa, proba]);
  return (s.nazwa === nazwa ? s : naStart()).stan;
}

// Komponent z pakietu na żądanie: rysuje `zastepczy`, dopóki pakiet się wczytuje (albo gdy się nie wczytał, bo reszta
// widoku działa bez niego). `ekran` = pakiet jest całym widokiem, więc błąd musi mieć wyjście: „Spróbuj ponownie”
// i „Odśwież”. Plik, który przyszedł, ale nie dał komponentu (wywrócił się przy starcie), to taki sam błąd.
function Leniwy({ pakiet, nazwa, zastepczy = null, ekran = false, ...p }) {
  const [proba, ustawProbe] = useState(0);
  const stan = usePakiet(pakiet, proba);
  const C = stan === "ok" ? Zasoby.wez(nazwa) : null;
  if (C) return html`<${C} ...${p}/>`;
  if (!ekran || stan === "laduje") return zastepczy;
  return html`<div class="j-pusto" role="alert" data-blad-widoku="">
    <${Ikona} n="alert" r=${22}/><p class="j-pusto-t">${T("blad.widok")}</p>
    <p><button type="button" class="j-link" onClick=${() => ustawProbe((n) => n + 1)}>${T("ui.ponow")}</button> · <button type="button" class="j-link" onClick=${() => location.reload()}>${T("ui.odswiez")}</button></p>
  </div>`;
}

function bytes(n) {
  if (n == null) return "";
  if (n < 1024) return `${n} B`;
  if (n < 1048576) return `${(n / 1024).toFixed(0)} KB`;
  return `${(n / 1048576).toFixed(1)} MB`;
}

// Rodzaj pliku po rozszerzeniu (jak KIND_BY_EXT w hq_core.py).
const KIND_BY_EXT = {
  png: "image", jpg: "image", jpeg: "image", webp: "image", avif: "image", gif: "image", svg: "image",
  mp4: "video", webm: "video", mov: "video", mp3: "audio", wav: "audio", m4a: "audio", aac: "audio", ogg: "audio", flac: "audio", opus: "audio", pdf: "pdf", md: "text", txt: "text", csv: "text", json: "text", srt: "text",
  html: "html", htm: "html", zip: "archive", docx: "doc", xlsx: "doc", pptx: "doc",
};
const kindOf = (path) => KIND_BY_EXT[String(path).split(".").pop().toLowerCase()] || "other";
// nazwa: ostatni człon ścieżki (Sciezki.nazwa: przy korzeniu z literą dysku także po „\”)
const fileFromPath = (path) => ({ path, name: Sciezki.nazwa(path), rel: Sciezki.nazwa(path), kind: kindOf(path) });

// Otwieranie plików floty z dowolnego miejsca (czat, karta): App podaje funkcję przez kontekst.
const FileCtx = React.createContext(null);
