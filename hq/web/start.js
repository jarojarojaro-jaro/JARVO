// Start aplikacji Jarvo bez pakietu dashboardu Hermesa (docs/HQ.md 2c „Lekki start”). Build (hqbuild) wstawia nazwy
// zasobów i zapisuje plik jako dist/start.js. Wczytuje go skrypt „jarvo-lekki” z index.html (branding/patch_dashboard.py),
// który zna też adres Reacta z pakietu Hermesa (__JARVO_REACT__) i wyjście awaryjne (__JARVO_PELNY__): każda awaria tutaj
// prowadzi na /jarvo?pelny=1, czyli pełny dashboard.
(function () {
  "use strict";
  const w = window, d = document, el = d.documentElement, pelny = w.__JARVO_PELNY__;
  const baza = (w.__HERMES_BASE_PATH__ || "").replace(/\/+$/, ""), hq = "/api/plugins/jarvo-hq", JEZYK = "hermes-locale";
  const zasoby = baza + (w.__HERMES_AUTH_REQUIRED__ === false ? "/dashboard-plugins/jarvo-hq/dist/zasoby/" : `${hq}/zasoby/`);
  const pamiec = (k) => { try { return JSON.parse(localStorage.getItem(k)); } catch (_) { return null; } };
  let jezyk = "pl";
  try { const j = localStorage.getItem(JEZYK); if (j && /^[a-z]{2}(-[a-z]+)?$/i.test(j)) jezyk = j; } catch (_) { /* zablokowane */ }

  const styl = d.createElement("style");
  styl.id = "jarvo-start";
  styl.textContent = "@@RESET@@";
  d.head.appendChild(styl);
  const link = (rel, plik, jako) => {
    const l = d.createElement("link");
    l.rel = rel;
    if (jako) l.as = jako;
    if (jako === "font") { l.type = "font/woff2"; l.crossOrigin = ""; }
    l.href = zasoby + plik;
    d.head.appendChild(l);
    return l;
  };
  const wczytaj = (e) => new Promise((ok, nie) => {
    e.onload = ok;
    e.onerror = () => nie(new Error(`nie wczytano ${e.href || e.src}`));
  });
  const arkusz = wczytaj(link("stylesheet", "@@CSS@@"));
  arkusz.catch(() => {});
  const rdzen = d.createElement("script");
  rdzen.src = `${zasoby}@@JS@@`;
  const aplikacja = wczytaj(rdzen);
  aplikacja.catch(() => {});
  link("preload", "@@JS@@", "script");
  link("preload", "kroje/geist-latin-wght-normal.woff2", "font");

  // Dane i pakiet widoku z adresu wychodzą od razu, a nie dopiero po wczytaniu i narysowaniu aplikacji. Odpowiedź bierze
  // pierwsze takie samo zapytanie aplikacji (zadanie() w 10-api.js); czego nie weźmie przez 10 s, przepada.
  const PAKIETY = "@@START_PAKIETY@@";
  const widok = (/^#\/([a-z]+)/.exec(location.hash) || [])[1] || "start";
  for (const p of [...(PAKIETY[widok] || []), ...(/^pl/i.test(jezyk) ? [] : PAKIETY.en)]) link("preload", p, /\.css$/.test(p) ? "style" : "script");
  const naglowki = { "X-Jarvo-Request": "1" };
  if (w.__HERMES_SESSION_TOKEN__) naglowki["X-Hermes-Session-Token"] = w.__HERMES_SESSION_TOKEN__;
  let zapytania = {};
  const rozmowa = (id) => {
    if (!/^wp?_[0-9a-f]{21}$/.test(id || "") || zapytania[`${hq}/rozmowy/${id}`]) return;
    pobierz(`${hq}/rozmowy/${id}`);
    pobierz(`${hq}/rozmowy/${id}/os`);
    pobierz(`${hq}/rozmowy/${id}/opcje`);
  };
  // rozmowa: z adresu (#/r/<wątek>), rozmówcy (#/o/<klucz>) albo, na komputerze bez adresu, ostatniego rozmówcy
  let cel = (/^#\/[ro]\/([^/?]+)/.exec(location.hash) || [])[1] || "", watek = cel;
  if (widok !== "r") {
    if (widok === "start" && !matchMedia("(max-width: 639.98px)").matches) cel = pamiec("jarvo.ostatni_rozmowca");
    try { cel = decodeURIComponent(cel || ""); } catch (_) { cel = ""; }
    watek = cel && (pamiec("jarvo.watki_rozmowcow") || {})[cel];
  }
  function pobierz(u) {
    const z = zapytania[u] = fetch(baza + u, { credentials: "include", cache: "no-store", headers: naglowki }).then(async (r) => {
      if (!r.ok) return null;                                  // błąd obsłuży zwykłe zapytanie aplikacji
      const dane = await r.json();
      // Na nowym urządzeniu dopiero /app mówi, który wątek jest rozmową tego rozmówcy
      if (u === `${hq}/app` && widok === "o" && !watek) rozmowa(((dane.rozmowcy || []).find((x) => x.klucz === cel) || {}).watek_id);
      return { dane };
    });
    z.catch(() => {});
  }
  pobierz(`${hq}/app`);
  pobierz(`${hq}/rozmowy?filtr=rozmowy&limit=50`);
  rozmowa(watek);
  if (widok === "start" || widok === "nowa") pobierz(`${hq}/podpowiedzi?miejsce=start`);
  setTimeout(() => { zapytania = {}; }, 10000);
  w.__JARVO_START__ = { wez(u) { const z = zapytania[u]; delete zapytania[u]; return z || null; } };

  (async () => {
    // React z pakietu Hermesa: moduły CommonJS są w nim funkcjami zwracającymi `….exports`
    const pakiet = await import(w.__JARVO_REACT__);
    let React = null, createRoot = null;
    for (const f of Object.values(pakiet)) {
      if (typeof f !== "function" || !/\.exports\b/.test(Function.prototype.toString.call(f))) continue;
      const m = f() || {};
      if (m.createElement && m.useState) React = m;
      if (m.createRoot) createRoot = m.createRoot;
    }
    if (!React || !createRoot) throw new Error("brak Reacta w pakiecie Hermesa");
    // tyle z SDK wtyczek Hermesa, ile bierze aplikacja (00-base.js, 10-api.js)
    const { useState, useEffect, useCallback, useMemo, useRef, useContext, createContext } = React;
    const sluchacze = new Set();
    el.lang = jezyk;
    const setLocale = (j) => {
      jezyk = el.lang = j;
      try { localStorage.setItem(JEZYK, j); } catch (_) { /* zablokowane */ }
      sluchacze.forEach((f) => f(j));
    };
    w.__HERMES_PLUGIN_SDK__ = {
      React, hooks: { useState, useEffect, useCallback, useMemo, useRef, useContext, createContext },
      useI18n() {
        const [locale, ustaw] = useState(jezyk);
        useEffect(() => { sluchacze.add(ustaw); ustaw(jezyk); return () => sluchacze.delete(ustaw); }, []);
        return useMemo(() => ({ locale, setLocale }), [locale]);
      },
      async fetchJSON(url, init) {
        const r = await fetch(baza + url, { credentials: "include", ...init });
        if (!r.ok) throw new Error(`${r.status}: ${await r.text().catch(() => r.statusText)}`);
        return r.json();
      },
    };
    d.head.appendChild(rdzen);
    await Promise.all([arkusz, aplikacja]);
    if (!w.__JARVO_APP__) throw new Error("brak __JARVO_APP__");
    class Oslona extends React.Component {
      constructor(p) { super(p); this.state = { blad: false }; }
      static getDerivedStateFromError() { return { blad: true }; }
      componentDidCatch(e) { pelny(e); }
      render() { return this.state.blad ? null : this.props.children; }
    }
    createRoot(d.getElementById("root")).render(React.createElement(Oslona, null, React.createElement(w.__JARVO_APP__.App)));
  })().catch(pelny);
})();
