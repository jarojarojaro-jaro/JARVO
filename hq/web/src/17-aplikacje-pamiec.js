// Aplikacje agentów w rdzeniu (docs/HQ.md 2h „Pamięć aplikacji”): klient tras (aplApi, używa go pakiet „aplikacje”),
// pamięć aplikacji z własną stroną (manifest, html strony z wersją, ostatni stan) i wczytanie z wyprzedzeniem po
// starcie panelu, żeby wejście w #/app/<agent> zamontowało ramkę od razu, bez zapytania w ścieżce kliknięcia.

// klient tras aplikacji (aplikacje_agentow.py): manifest bez poleceń, dane źródła, akcja „polecenie”; własna strona
// ({html, wersja} do srcdoc ramki z CSP) i most: stan, wpis jednym zdaniem, cofnięcie ostatniego wpisu
const aplApi = {
  manifest: (agent) => zadanie("GET", `/aplikacje/${kodujUrl(agent)}`),
  dane: (agent, zrodlo) => zadanie("GET", `/aplikacje/${kodujUrl(agent)}/dane/${kodujUrl(zrodlo)}`),
  akcja: (agent, akcja, tekst) => zadanie("POST", `/aplikacje/${kodujUrl(agent)}/akcje/${kodujUrl(akcja)}`, tekst == null ? {} : { tekst }),
  strona: (agent) => zadanie("GET", `/aplikacje/${kodujUrl(agent)}/strona`),
  stan: (agent) => zadanie("GET", `/aplikacje/${kodujUrl(agent)}/most/stan`),
  wpis: (agent, tekst) => zadanie("POST", `/aplikacje/${kodujUrl(agent)}/most/wpis`, { tekst }),
  cofnij: (agent) => zadanie("POST", `/aplikacje/${kodujUrl(agent)}/most/cofnij`, {}),
};

// pamięć na agenta: manifest tylko w karcie, html i stan także w localStorage (`jarvo.apl.strona.<agent>`,
// `jarvo.apl.stan.<agent>`; pełny albo zablokowany = sama pamięć karty). Html z pamięci tylko w wersji podanej przez
// listę aplikacji (`strona_wersja` z GET /app); stan undefined = brak.
const AplPamiec = (() => {
  const m = new Map();
  const kStrony = (a) => `jarvo.apl.strona.${a}`, kStanu = (a) => `jarvo.apl.stan.${a}`;
  const trwale = (k, v) => { Pamiec.daj(k, null); Pamiec.daj(k, v); };   // nieudany zapis nie zostawia starej treści
  const wpis = (a) => {
    if (!m.has(a)) {
      const s = Pamiec.wez(kStrony(a), null), t = Pamiec.wez(kStanu(a), null);
      const ok = s && typeof s.html === "string" && typeof s.wersja === "string";
      m.set(a, { manifest: null, html: ok ? s.html : null, wersja: ok ? s.wersja : null, stan: t && "stan" in t ? t.stan : undefined });
    }
    return m.get(a);
  };
  return {
    manifest: (a) => wpis(a).manifest,
    dajManifest: (a, mm) => { wpis(a).manifest = mm; },
    strona: (a, wersja) => { const w = wpis(a); return wersja && w.wersja === wersja ? w.html : null; },
    dajStrone: (a, html, wersja) => {
      if (typeof html !== "string" || !wersja) return;
      Object.assign(wpis(a), { html, wersja });
      trwale(kStrony(a), { html, wersja });
    },
    stan: (a) => wpis(a).stan,
    dajStan: (a, s) => {
      if (s === undefined) return;
      wpis(a).stan = s;
      trwale(kStanu(a), { stan: s });
    },
  };
})();

// po starcie panelu (akcje.wczytajAplikacje), w bezczynności: pakiet „aplikacje”, a dla każdej aplikacji ze stroną
// manifest, strona (gdy brak w pamięci albo inna wersja) i stan. Raz na agenta i wersję strony: odświeżenie listy
// nie powtarza, nieudane wczytanie spróbuje się przy następnym. Potem, w kolejnej wolnej chwili, ramka idzie do
// stałego gniazda (sklep `apl_ramki`, 66-aplikacje.js AplGniazdo), ale nie w trakcie wizyty w tej aplikacji (ramka
// otwarta z trasy zostaje do wyjścia, sprawdzenie co 2 s). `api`, `bezczynnie`, `naTrasie(agent)`: testy.
const APL_WYPRZEDZONE = new Set();
function aplWyprzedz(lista, { api = aplApi, pamiec = AplPamiec, bezczynnie = null,
  naTrasie = (a) => { const t = Trasa.biezaca(); return t.widok === "app" && t.agent === a; } } = {}) {
  const nowe = (lista || []).filter((a) => a && a.strona && a.strona_wersja && !APL_WYPRZEDZONE.has(`${a.agent}@${a.strona_wersja}`));
  if (!nowe.length) return Promise.resolve();
  nowe.forEach((a) => APL_WYPRZEDZONE.add(`${a.agent}@${a.strona_wersja}`));
  const czekaj = bezczynnie || ((f) => (window.requestIdleCallback ? window.requestIdleCallback(f, { timeout: 2000 }) : setTimeout(f, 300)));
  const wolna = () => new Promise((ok) => czekaj(ok));
  const doGniazda = (agent, wersja) => {
    if (!pamiec.manifest(agent) || !pamiec.strona(agent, wersja) || pamiec.stan(agent) === undefined) return;
    if (!(agent in sklep.stan().apl_ramki) && naTrasie(agent)) setTimeout(() => doGniazda(agent, wersja), 2000);
    else sklep.zmien("apl_ramki", { [agent]: wersja });
  };
  return wolna().then(async () => {
    await Zasoby.wczytaj("aplikacje").catch(() => {});
    for (const { agent, strona_wersja: wersja } of nowe) {
      const nie = () => { APL_WYPRZEDZONE.delete(`${agent}@${wersja}`); };
      await Promise.all([
        api.manifest(agent).then((r) => pamiec.dajManifest(agent, r.manifest), nie),
        pamiec.strona(agent, wersja) ? null : api.strona(agent).then((r) => pamiec.dajStrone(agent, r.html, r.wersja), nie),
        api.stan(agent).then((r) => pamiec.dajStan(agent, r.stan), nie),
      ]);
    }
    await wolna();
    nowe.forEach(({ agent, strona_wersja: wersja }) => doGniazda(agent, wersja));
  });
}
