// Aplikacje agentów (#/app/<agent>, docs/HQ.md „Aplikacje agentów”): widok z manifestu `app/app.json` profilu agenta
// (hq/plugin/aplikacje_agentow.py). Manifest nie niesie kodu: wybiera gotowe komponenty (APL_KOMPONENTY) i mówi, które
// pole danych źródła każdy dostaje; dane to JSON zadeklarowanego polecenia profilu (GET /aplikacje/<agent>/dane/<źródło>).
// Akcja „rozmowa” wysyła tekst (i zdjęcie) jako wiadomość właściciela do rozmowy z agentem tą samą drogą co pole
// „Wiadomość” (akcje.wyslij), akcja „polecenie” prosi panel o zadeklarowany zapis (POST …/akcje/<id>) i odświeża dane.
// Wszystko rysuje React z danych (bez wstawiania HTML, bez kodu z profilu). Pakiet „aplikacje” wczytuje się po wejściu
// albo wcześniej, z wyprzedzeniem dla aplikacji z własną stroną (aplWyprzedz, 17-aplikacje-pamiec.js).

Object.assign(SLOWNIK.pl, {
  "apl.rozmowa": "Rozmowa", "apl.odswiez": "Odśwież", "apl.blad": "Nie udało się wczytać aplikacji.", "apl.laduje": "Wczytuję aplikację…",
  "apl.szybki": "Szybki wpis", "apl.z_limitu": "z {n} (limit dnia)", "apl.zmien": "Zmień",
  "apl.widoki": "Widoki aplikacji", "apl.poziom": "Poziom", "apl.do_poziomu": "do poziomu {p}: {xp}",
  "apl.nastepna_ranga": "{nazwa} od poziomu {p}", "apl.maks": "Najwyższy poziom", "apl.dzis_plus": "+{n} dziś",
  "apl.poz": "poz. {n}", "apl.seria": "Seria",
  "apl.dni": { one: "{n} dzień", few: "{n} dni", many: "{n} dni", other: "{n} dni" },
  "apl.rekord_serii": "rekord {n}", "apl.zamrozenia": "zamrożenia",
  "apl.zagrozona": "Dziś jeszcze bez ruchu: seria czeka na Ciebie.", "apl.seria_dzis": "Dziś zaliczone",
  "apl.tydzien_zamrozenie": "{n} z {cel} aktywnych dni w tym tygodniu daje zamrożenie",
  "apl.st_aktywny": "aktywny", "apl.st_zamrozony": "zamrożony", "apl.st_brak": "bez ruchu", "apl.st_dzis": "dziś, jeszcze bez ruchu",
  "apl.st_pusty": "przed startem", "apl.st_przyszly": "przed Tobą", "apl.dni_tyg": "Pn Wt Śr Cz Pt So Nd",
  "apl.kalendarz": "Kalendarz serii", "apl.dzien": "{data}: {stan}, {xp} XP",
  "apl.zdobyte": "{n} z {z} zdobytych", "apl.zablokowana": "zablokowana", "apl.zdobyta": "zdobyta {data}",
  "apl.brakuje": "brakuje {n} {j}", "apl.masz": "Masz {n} {j}", "apl.komplet": "Komplet: wszystkie progi zdobyte",
  "apl.nastepny_prog": "Następny próg: {nazwa}", "apl.nowy": "nowy",
  "apl.misje_ile": "{n}/{z} gotowe", "apl.nagroda": "+{n} {j}", "apl.wykonane": "wykonane", "apl.zrobione": "zrobione",
  "apl.zero": "Dziś jeszcze bez punktów. Dodaj pierwszy wpis.", "apl.pusto": "Jeszcze nic tu nie ma.",
  "apl.zapisz": "Zapisz", "apl.wyslij": "Wyślij", "apl.wyslij_rozmowa": "Wyślij do rozmowy",
  "apl.zapisano": { one: "Zapisane: {n} wpis.", few: "Zapisane: {n} wpisy.", many: "Zapisane: {n} wpisów.", other: "Zapisane: {n} wpisu." },
  "apl.nierozpoznane": "Nie rozpoznałem: {tekst}", "apl.nic": "Nic nie rozpoznałem. Wyślij to do rozmowy, agent wpisze sam.",
  "apl.wyslane": "Wysłane. Odpowiedź przyjdzie w rozmowie.", "apl.otworz_rozmowe": "Otwórz rozmowę",
  "apl.blad_wysylki": "Nie udało się wysłać. Spróbuj jeszcze raz.",
  "apl.zdjecie": "Dodaj zdjęcie", "apl.zdjecie_zmien": "Zmień zdjęcie", "apl.zdjecie_brak": "Najpierw dodaj zdjęcie.",
  "apl.zly_obraz": "To nie jest zdjęcie (PNG, JPEG, WebP albo GIF).",
  "apl.do_rozmowy": "do rozmowy", "apl.od_razu": "zapis od razu",
  "apl.swieto_awans": "Awans!", "apl.swieto_odznaka": "Nowa odznaka", "apl.swieto_rekord": "Nowy rekord",
  "apl.dalej": "Dalej", "apl.super": "Super!", "apl.swieta": "Świętujemy", "apl.najlepszy": "najlepszy", "apl.teraz": "teraz",
  "apl.zapisane": "zapisane, limit XP", "apl.cofniete": "Nie zapisałem „{co}”: {blad} Cofnięte.", "apl.do_postepu": "Pokaż postęp",
  "apl.karta": "Karta wyniku", "apl.awans": "Awans!", "apl.nowa_odznaka": "Nowa odznaka", "apl.rekord": "Rekord",
  "apl.misje": "Misje", "apl.wyzwanie": "Wyzwanie tygodnia", "apl.sufit": "sufit dnia", "apl.dzis": "Dziś",
  "apl.seria_dni": "{n} dni serii", "apl.zagrozona_krotko": "dziś jeszcze bez ruchu",
  "apl.ramka": "Aplikacja {nazwa}", "apl.ramka_wyszla": "Strona aplikacji próbowała przejść pod inny adres, więc ją zatrzymałem.",
  "apl.wczytaj_ponownie": "Wczytaj ponownie", "apl.most_nieznane": "Nieznane polecenie mostu: {typ}.",
  "apl.most_tekst": "Wpisz tekst (do {n} znaków).", "apl.most_za_szybko": "Za szybko. Poczekaj chwilę i wyślij jeszcze raz.",
  "apl.zdjecie_domyslne": "Zdjęcie ekranu urządzenia: odczytaj ekran i zapisz.",
});
Object.assign(SLOWNIK.en, {
  "apl.rozmowa": "Chat", "apl.odswiez": "Refresh", "apl.blad": "Could not load the app.", "apl.laduje": "Loading the app…",
  "apl.szybki": "Quick log", "apl.z_limitu": "of {n} (daily limit)", "apl.zmien": "Change",
  "apl.widoki": "App views", "apl.poziom": "Level", "apl.do_poziomu": "to level {p}: {xp}",
  "apl.nastepna_ranga": "{nazwa} from level {p}", "apl.maks": "Top level", "apl.dzis_plus": "+{n} today",
  "apl.poz": "lvl {n}", "apl.seria": "Streak",
  "apl.dni": { one: "{n} day", other: "{n} days" },
  "apl.rekord_serii": "best {n}", "apl.zamrozenia": "freezes",
  "apl.zagrozona": "No activity yet today: your streak is waiting.", "apl.seria_dzis": "Done today",
  "apl.tydzien_zamrozenie": "{n} of {cel} active days this week earns a freeze",
  "apl.st_aktywny": "active", "apl.st_zamrozony": "frozen", "apl.st_brak": "no activity", "apl.st_dzis": "today, no activity yet",
  "apl.st_pusty": "before the start", "apl.st_przyszly": "ahead of you", "apl.dni_tyg": "Mo Tu We Th Fr Sa Su",
  "apl.kalendarz": "Streak calendar", "apl.dzien": "{data}: {stan}, {xp} XP",
  "apl.zdobyte": "{n} of {z} earned", "apl.zablokowana": "locked", "apl.zdobyta": "earned {data}",
  "apl.brakuje": "{n} {j} to go", "apl.masz": "You have {n} {j}", "apl.komplet": "Complete: every tier earned",
  "apl.nastepny_prog": "Next tier: {nazwa}", "apl.nowy": "new",
  "apl.misje_ile": "{n}/{z} done", "apl.nagroda": "+{n} {j}", "apl.wykonane": "done", "apl.zrobione": "done",
  "apl.zero": "No points yet today. Add your first entry.", "apl.pusto": "Nothing here yet.",
  "apl.zapisz": "Save", "apl.wyslij": "Send", "apl.wyslij_rozmowa": "Send to the chat",
  "apl.zapisano": { one: "Saved: {n} entry.", other: "Saved: {n} entries." },
  "apl.nierozpoznane": "Not recognised: {tekst}", "apl.nic": "Nothing recognised. Send it to the chat and the agent will log it.",
  "apl.wyslane": "Sent. The answer will come in the chat.", "apl.otworz_rozmowe": "Open chat",
  "apl.blad_wysylki": "Could not send. Try again.",
  "apl.zdjecie": "Add a photo", "apl.zdjecie_zmien": "Change photo", "apl.zdjecie_brak": "Add a photo first.",
  "apl.zly_obraz": "This is not a photo (PNG, JPEG, WebP or GIF).",
  "apl.do_rozmowy": "to the chat", "apl.od_razu": "saved right away",
  "apl.swieto_awans": "Level up!", "apl.swieto_odznaka": "New badge", "apl.swieto_rekord": "New record",
  "apl.dalej": "Next", "apl.super": "Nice!", "apl.swieta": "Celebration", "apl.najlepszy": "best", "apl.teraz": "now",
  "apl.zapisane": "saved, XP limit", "apl.cofniete": "Could not save “{co}”: {blad} Undone.", "apl.do_postepu": "Show progress",
  "apl.karta": "Score card", "apl.awans": "Level up!", "apl.nowa_odznaka": "New badge", "apl.rekord": "Record",
  "apl.misje": "Quests", "apl.wyzwanie": "Weekly challenge", "apl.sufit": "daily cap", "apl.dzis": "Today",
  "apl.seria_dni": "{n}-day streak", "apl.zagrozona_krotko": "no activity yet today",
  "apl.ramka": "{nazwa} app", "apl.ramka_wyszla": "The app page tried to navigate to another address, so I stopped it.",
  "apl.wczytaj_ponownie": "Reload", "apl.most_nieznane": "Unknown bridge command: {typ}.",
  "apl.most_tekst": "Enter the text (up to {n} characters).", "apl.most_za_szybko": "Too fast. Wait a moment and send again.",
  "apl.zdjecie_domyslne": "Photo of the device screen: read it and log it.",
});

// ------------------------------------------------------------------------------------------------ czyste pomocniki
// (testy node: tests/js/hq_front.test.cjs)

// wartość spod ścieżki „<źródło>.<klucz>.<klucz>” z danych {źródło: JSON}
function aplWez(dane, sciezka) {
  let x = dane;
  for (const k of String(sciezka || "").split(".")) {
    if (x == null || typeof x !== "object" || !Object.prototype.hasOwnProperty.call(x, k)) return undefined;
    x = x[k];
  }
  return x;
}

// tekst z manifestu w bieżącym języku: pole `<klucz>_en` po angielsku, gdy jest
const aplTekst = (o, k) => (o ? (!isPL() && o[`${k}_en`]) || o[k] || "" : "");

// liczba po polsku albo po angielsku (do jednego miejsca po przecinku)
function aplLiczba(x) {
  const n = Number(x);
  if (!Number.isFinite(n)) return String(x == null ? "" : x);
  return new Intl.NumberFormat(isPL() ? "pl-PL" : "en-GB", { maximumFractionDigits: 1 }).format(n);
}

// procent postępu 0–100 (cel 0 albo brak = 0)
const aplProcent = (w, c) => (Number(c) > 0 ? Math.max(0, Math.min(100, (100 * Number(w || 0)) / Number(c))) : 0);

// data RRRR-MM-DD jako „3 gru” / „3 Dec”
function aplData(iso) {
  const d = new Date(`${iso}T12:00:00`);
  return Number.isNaN(d.getTime()) ? String(iso || "") : d.toLocaleDateString(isPL() ? "pl-PL" : "en-GB", { day: "numeric", month: "short" });
}

// święta (awans, odznaka, rekord) jeszcze nie pokazane na tym urządzeniu; najwyżej 5 naraz
function aplNoweSwieta(lista, widziane) {
  const byly = new Set(widziane || []);
  return (Array.isArray(lista) ? lista : []).filter((z) => z && z.klucz && !byly.has(z.klucz)).slice(0, 5);
}

// przyrost liczby po akcji (XP): dodatni, zaokrąglony do 0,1; inaczej 0
function aplPrzyrost(przed, po) {
  const a = Number(przed), b = Number(po);
  return Number.isFinite(a) && Number.isFinite(b) && b > a ? Math.round((b - a) * 10) / 10 : 0;
}

// dni kalendarza serii po 7 (tygodnie od poniedziałku)
function aplTygodnie(dni) {
  const out = [];
  (dni || []).forEach((d, i) => { if (i % 7 === 0) out.push([]); out[out.length - 1].push(d); });
  return out;
}

// treść wiadomości akcji „rozmowa”: wpisany tekst, a bez niego szablon z manifestu
const aplWiadomosc = (akcja, tekst) => String(tekst || "").trim() || String((akcja && akcja.szablon) || "").trim();

// dokąd idzie wpis do rozmowy: stały wątek rozmówcy agenta (ta sama rozmowa co w pasku), a bez niego nowa rozmowa
// z agentem jako adresatem jednej wiadomości (jak „Do:” w kompozytorze)
function aplCelWpisu(rozmowcy, agent) {
  const r = (rozmowcy || []).find((x) => x.cel === agent && x.watek_id);
  return r ? { watek: r.watek_id, klucz: r.klucz, adresaci: null } : { watek: null, klucz: null, adresaci: [agent] };
}

// wpis „rozmowa”: wiadomość właściciela do rozmowy z agentem przez `wyslij` (akcje.wyslij, ta sama droga co pole
// „Wiadomość”: POST /rozmowy/<wątek>/wiadomosci); cel wpisu albo null, gdy wysyłka się nie udała
async function aplDoRozmowy({ rozmowcy, agent, tekst, obrazy, wyslij }) {
  const cel = aplCelWpisu(rozmowcy, agent);
  const id = await wyslij({ watek: cel.watek, tekst, obrazy: obrazy || [], adresaci: cel.adresaci, koordynator: cel.watek ? agent : "jarvo" });
  return id ? cel : null;
}

// ------------------------------------------------------------------------------------------------ most strony
// Własna strona aplikacji (manifest `strona` + `most`, docs/HQ.md 2h) w ramce sandbox="allow-scripts" (nieprzezroczyste
// źródło: bez ciasteczek, sesji i tras panelu, CSP bez sieci). Ramka wysyła parent.postMessage({jarvoApp: 1, id, typ,
// ...}, "*"), panel przyjmuje tylko wiadomości z contentWindow tej ramki i odpowiada do niej {jarvoApp: 1, id, ok: true,
// dane} albo {jarvoApp: 1, id, ok: false, blad}; stan wypycha sam: {jarvoApp: 1, typ: "stan", dane: {stan}}. Ze stanem
// w pamięci (AplPamiec) „gotowa” odpowiada nim od razu, a świeży stan z serwera idzie potem jako {stan, cichy: true},
// tylko gdy różni się od podanego (strona podmienia liczby bez animacji i świętowania).
const APL_ROZMOWA_MAKS = 2000;
const APL_KOLEJKI = new Map();
// zapisy jednego agenta po kolei (kolejne czeka na koniec poprzedniego, także nieudanego); serwer ma do tego zamek
function aplWKolejce(agent, fn) {
  const wynik = (APL_KOLEJKI.get(agent) || Promise.resolve()).then(fn, fn);
  const ogon = wynik.catch(() => {});
  APL_KOLEJKI.set(agent, ogon);
  ogon.then(() => { if (APL_KOLEJKI.get(agent) === ogon) APL_KOLEJKI.delete(agent); });
  return wynik;
}

// `okno()`: contentWindow ramki; `api`: aplApi; `doRozmowy(tekst, obrazy)` → true/false (akcje.wyslij); `zdjecie()` →
// obraz {nazwa, dane} albo null (wybór anulowany); `otworzRozmowe()`; `jezyk()`; `pamiec`: AplPamiec (stan z pamięci
// i zapis każdego stanu, który przechodzi przez most); `widoczna()`: ramka na ekranie (ukryta w gnieździe nic nie
// robi w tle: stan po turze agenta idzie tylko do pamięci, do ramki przy `pokaz`); `teraz()`: zegar (testy)
function aplMost({ okno, agent, m, api, doRozmowy, zdjecie, otworzRozmowe, jezyk, pamiec = null, widoczna = () => true,
  teraz = () => Date.now() }) {
  const most = (m && m.most) || {};
  let gotowa = false, zamkniety = false, ostatniaRozmowa = -Infinity, zapisy = 0, trwa = 0, poGotowej = false, wRamce = null;
  const wyslij = (msg) => { const w = okno(); if (w && !zamkniety) w.postMessage({ jarvoApp: 1, ...msg }, "*"); };
  const dla = (s) => { wRamce = JSON.stringify(s); return s; };          // stan podany ramce (do porównań)
  const tekst = (d, maks) => {
    const t = typeof d.tekst === "string" ? d.tekst.trim() : "";
    if (!t || t.length > maks) throw new Error(T("apl.most_tekst", { n: maks }));
    return t;
  };
  const zapamietaj = (r) => { if (pamiec && r && typeof r === "object") pamiec.dajStan(agent, r.stan); return r; };
  const stan = async () => zapamietaj(await api.stan(agent)).stan;
  // w bezczynności: strona rysuje liczby bez wyścigu o CPU z zapytaniem i jego odpowiedzią
  const pozniej = (f) => (typeof requestIdleCallback === "function" ? requestIdleCallback(() => f(), { timeout: 1000 }) : setTimeout(f, 0));
  const cichy = (s) => { if (JSON.stringify(s) !== wRamce) wyslij({ typ: "stan", dane: { stan: dla(s), cichy: true } }); };
  // świeży stan z serwera po stanie z pamięci: do ramki (i do pamięci) tylko inny i tylko wtedy, gdy w tym czasie
  // żaden zapis nie szedł (stan sprzed wpisu nie nadpisze wpisu)
  const cicho = async () => {
    const nr = zapisy;
    try {
      const r = await api.stan(agent);
      if (zamkniety || trwa || nr !== zapisy) return;
      zapamietaj(r);
      cichy(r.stan);
    } catch (_) { /* zostaje stan z pamięci, następna okazja: wypchnięcie */ }
  };
  const zapis = (fn) => {
    zapisy += 1; trwa += 1;
    return aplWKolejce(agent, async () => {
      const r = zapamietaj(await fn());
      if (r && typeof r === "object" && r.stan !== undefined) dla(r.stan);
      return r;
    }).finally(() => { trwa -= 1; zapisy += 1; });
  };
  const polecenia = {
    gotowa: async () => {
      const p = pamiec ? pamiec.stan(agent) : undefined;
      if (p !== undefined) { gotowa = true; poGotowej = widoczna(); return { stan: dla(p), jezyk: jezyk() }; }
      const s = await stan(); gotowa = true; return { stan: dla(s), jezyk: jezyk() };
    },
    stan: async () => ({ stan: dla(await stan()) }),
    wpis: (d) => { const t = tekst(d, 300); return zapis(() => api.wpis(agent, t)); },
    cofnij: () => zapis(async () => ({ stan: (await api.cofnij(agent)).stan })),
    rozmowa: async (d) => {
      const t = tekst(d, APL_ROZMOWA_MAKS);
      if (teraz() - ostatniaRozmowa < 1500) throw new Error(T("apl.most_za_szybko"));   // pętla strony nie zaleje rozmowy
      ostatniaRozmowa = teraz();
      if (!(await doRozmowy(t, []))) throw new Error(T("apl.blad_wysylki"));
      return {};
    },
    zdjecie: async () => {
      const obraz = await zdjecie();
      if (!obraz) return { wyslane: false };
      const t = (!isPL() && most.zdjecie_en) || most.zdjecie || T("apl.zdjecie_domyslne");
      if (!(await doRozmowy(t, [obraz]))) throw new Error(T("apl.blad_wysylki"));
      return { wyslane: true };
    },
    // odpowiedź idzie do ramki przed przejściem (przejście chowa albo odmontowuje ramkę)
    "otworz-rozmowe": async () => { setTimeout(otworzRozmowe, 0); return {}; },
  };
  // true = wiadomość mostu tej ramki (obsłużona albo odrzucona z odpowiedzią); false = cudza, bez odpowiedzi
  const obsluz = async (e) => {
    const w = okno(), d = e && e.data;
    if (zamkniety || !w || e.source !== w || !d || typeof d !== "object" || d.jarvoApp !== 1 || !Number.isFinite(d.id)) return false;
    const fn = typeof d.typ === "string" && Object.prototype.hasOwnProperty.call(polecenia, d.typ) ? polecenia[d.typ] : null;
    if (!fn) { wyslij({ id: d.id, ok: false, blad: T("apl.most_nieznane", { typ: String(d.typ).slice(0, 40) }) }); return true; }
    try {
      wyslij({ id: d.id, ok: true, dane: await fn(d) });
    } catch (err) {
      wyslij({ id: d.id, ok: false, blad: err && err.tekst ? err.tekst() : (err && err.message) || T("blad.ogolny") });
    }
    // świeży stan dopiero po odpowiedzi na „gotowa” z pamięci (ukryta ramka dostaje go przy pokazaniu)
    if (d.typ === "gotowa" && poGotowej) { poGotowej = false; pozniej(cicho); }
    return true;
  };
  // świeży stan (koniec tury agenta, powrót na kartę, odświeżanie źródła), dopiero po „gotowa”: widocznej ramce
  // zwykłym „stan”, ukrytej tylko do pamięci
  const wypchnij = async () => {
    if (!gotowa || zamkniety) return;
    try {
      const s = await stan();
      if (widoczna()) wyslij({ typ: "stan", dane: { stan: dla(s) } });
    } catch (_) { /* następna okazja */ }
  };
  // odświeżanie co `odswiez_s` i po powrocie na kartę: tylko widoczna ramka
  const tik = () => (widoczna() ? wypchnij() : undefined);
  // pokazanie ukrytej ramki: stan z pamięci od razu (gdy inny niż w ramce), świeży z serwera w bezczynności, oba cicho
  const pokaz = () => {
    if (!gotowa || zamkniety) return;
    const p = pamiec ? pamiec.stan(agent) : undefined;
    if (p !== undefined) cichy(p);
    pozniej(cicho);
  };
  return { obsluz, wypchnij, tik, pokaz, zamknij: () => { zamkniety = true; } };
}

// wynik zapisu z polecenia (konwencja: {wpisy: [...], nierozpoznane: [...]}); inny kształt = jeden zapis bez uwag
function aplWynik(w) {
  if (!w || typeof w !== "object" || !Array.isArray(w.wpisy)) return { n: 1, nierozpoznane: [], nic: false };
  const nier = (Array.isArray(w.nierozpoznane) ? w.nierozpoznane : []).map(String).filter(Boolean);
  return { n: w.wpisy.length, nierozpoznane: nier, nic: !w.wpisy.length };
}

// stan po szybkim wpisie bez czekania na zapis: źródło z manifestu `podglad` („<źródło>.<klucz>”) niesie
// {szablon: {klucz źródła: nowa wartość}}; nowe dane albo null (brak podglądu dla tego tekstu)
function aplPodglad(dane, sciezka, tekst) {
  if (!sciezka) return null;
  const zr = String(sciezka).split(".")[0];
  const p = aplWez(dane, sciezka);
  const z = p && typeof p === "object" ? p[String(tekst || "").trim()] : null;
  if (!z || typeof z !== "object" || !dane[zr] || typeof dane[zr] !== "object") return null;
  return { ...dane, [zr]: { ...dane[zr], ...z } };
}

// karta wyniku gry w odpowiedzi agenta (manifest "odpowiedzi": "karta-wyniku", format `gra.py wynik` profilu
// Workout): linie od „🎮 <dzień>: +N XP” do pierwszej linii spoza formatu (agent może dopisać zdanie przed i po);
// {przed, karta, po} albo null, gdy treść nie ma karty (wtedy zwykła wiadomość)
const APL_EMOJI = /\p{Extended_Pictographic}/u;
const aplNum = (s) => {
  const t = String(s == null ? "" : s).replace(/\s/g, "").replace(",", ".");
  return t && Number.isFinite(Number(t)) ? Number(t) : null;
};
function aplLiniaKarty(l, k) {
  let r;
  if ((r = /^⭐\s*Poziom\s+(\d+)\s+(.*?)\s*([▰▱]+)\s*(\d[\d\s]*(?:,\d+)?)\s*XP(?:\s*·\s*do poziomu\s+\d+:\s*(\d[\d\s]*)\s*XP)?(.*)$/u.exec(l))) {
    const pelne = (r[3].match(/▰/g) || []).length;
    k.poziom = { n: Number(r[1]), ranga: r[2], procent: (100 * pelne) / r[3].length, xp: aplNum(r[4]), do: aplNum(r[5]), awans: /AWANS/i.test(r[6]) };
  } else if ((r = /^🔥\s*Seria\s+(\d+)\s+\S+(.*)$/u.exec(l))) {
    const rek = /rekord\s+(\d+)/.exec(r[2]), zam = /zamrożenia\s+(\d+)/.exec(r[2]);
    k.seria = { n: Number(r[1]), zagrozona: /zagrożona/.test(r[2]), rekord: rek ? Number(rek[1]) : null, zamrozenia: zam ? Number(zam[1]) : null };
  } else if ((r = /^🏅\s*Nowa odznaka:\s*(.+)$/u.exec(l))) k.nowe.push({ rodzaj: "odznaka", tekst: r[1] });
  else if ((r = /^🏆\s*Rekord:\s*(.+)$/u.exec(l))) k.nowe.push({ rodzaj: "rekord", tekst: r[1] });
  else if ((r = /^📋\s*Misje:\s*(.+)$/u.exec(l))) {
    k.misje = r[1].split(/\s+·\s+/).map((x) => {
      const m = /^(✅|⬜|☑️|✔️)?\s*(.+?)(?:\s*\((\d[\d,.]*)\/(\d[\d,.]*)\))?$/u.exec(x.trim());
      return { zrobione: !!m[1] && m[1] !== "⬜", opis: m[2], postep: aplNum(m[3]), cel: aplNum(m[4]) };
    });
  } else if ((r = /^🗓️?\s*Wyzwanie tygodnia:\s*(.+?)\s*(✅)?$/u.exec(l))) k.wyzwanie = { opis: r[1], wykonane: !!r[2] };
  else if ((r = /^🍽️?\s*(.+)$/u.exec(l))) k.jedzenie = r[1];
  else if ((r = /^⛔\s*(.+)$/u.exec(l))) k.limity.push(r[1]);
  else if ((r = /^(\S+)\s+([^:]+?):\s*\+(\d[\d\s]*(?:,\d+)?)(.*)$/u.exec(l)) && APL_EMOJI.test(r[1])) {
    k.pozycje.push({ ikona: r[1], opis: r[2], xp: aplNum(r[3]), uwaga: r[4].replace(/^[\s(]+|[\s)]+$/g, "").replace(/\)\s*\(/g, " · ") });
  } else {
    const atr = l.split(/\s+·\s+/).map((x) => /^(\S+)\s+(\p{L}+)\s+(\d+)(?:\s*\(\+(\d[\d,]*)(\s*⬆️?)?\))?$/u.exec(x.trim()));
    if (atr.length < 3 || atr.some((x) => !x || !APL_EMOJI.test(x[1]))) return false;
    k.atrybuty = atr.map((x) => ({ ikona: x[1], nazwa: x[2], poziom: Number(x[3]), plus: aplNum(x[4]), awans: !!x[5] }));
  }
  return true;
}
function aplKartaWyniku(tekst) {
  const linie = String(tekst || "").split("\n");
  const czysta = (l) => l.replace(/^\s*(?:[-*]\s+)?/, "").replace(/\*\*|__/g, "").trim();
  const start = linie.findIndex((l) => /^🎮\s*(.*?):\s*\+(\d[\d\s]*(?:,\d+)?)\s*XP/u.test(czysta(l)));
  if (start < 0) return null;
  const g = /^🎮\s*(.*?):\s*\+(\d[\d\s]*(?:,\d+)?)\s*XP(.*)$/u.exec(czysta(linie[start]));
  const k = { data: g[1], xp: aplNum(g[2]), sufit: /sufit/.test(g[3]), pozycje: [], limity: [], nowe: [], misje: null,
    poziom: null, seria: null, atrybuty: null, wyzwanie: null, jedzenie: null };
  let koniec = start + 1, rozpoznane = 0;
  for (let i = start + 1; i < linie.length; i++) {
    const l = czysta(linie[i]);
    if (!l || /^```/.test(l)) continue;
    if (!aplLiniaKarty(l, k)) break;
    rozpoznane += 1;
    koniec = i + 1;
  }
  if (!rozpoznane) return null;
  const bezPlotu = (xs, odKonca) => {               // płot ``` wokół karty znika razem z nią
    const out = xs.slice();
    const idx = () => (odKonca ? out.length - 1 : 0);
    while (out.length && !out[idx()].trim()) out.splice(idx(), 1);
    if (out.length && /^\s*```/.test(out[idx()])) out.splice(idx(), 1);
    return out.join("\n").trim();
  };
  return { przed: bezPlotu(linie.slice(0, start), true), karta: k, po: bezPlotu(linie.slice(koniec), false) };
}

// ------------------------------------------------------------------------------------------------ komponenty
// Każdy dostaje `d` (dane spod ścieżki z manifestu) i `ctx` ({agent, m, wczytaj, …}); brak danych = pusty stan.

function AplPasek({ procent, klasa }) {
  return html`<div class=${cx("j-apl-pasek", klasa)} role="presentation"><i style=${{ width: `${Math.max(0, Math.min(100, procent || 0))}%` }}></i></div>`;
}

function AplPoziom({ d, kompakt }) {
  if (!d) return null;
  const maks = d.xp_do === d.xp_od;
  return html`<div class=${cx("j-apl-poziom", kompakt && "is-kompakt")}>
    <div class="j-apl-godlo" aria-label=${`${T("apl.poziom")} ${d.poziom}`}><small>${T("apl.poziom")}</small><b>${d.poziom}</b></div>
    <div class="j-apl-poziom-t">
      <p class="j-apl-ranga">${d.ranga}</p>
      <${AplPasek} procent=${d.procent} klasa="is-xp"/>
      <p class="j-apl-xp"><b>${aplLiczba(d.xp)}</b><span><span class="j-apl-xp-do">/ ${aplLiczba(d.xp_do)}</span>${" XP"}</span>
        ${!maks && html`<em>${T("apl.do_poziomu", { p: d.poziom + 1, xp: `${aplLiczba(d.do_nastepnego != null ? d.do_nastepnego : d.xp_do - d.xp)} XP` })}</em>`}
        ${kompakt && d.dzis != null && html`<span class="j-apl-xp-dzis">${T("apl.dzis_plus", { n: aplLiczba(d.dzis) })}</span>`}</p>
      ${!kompakt && (d.nastepna_ranga ? html`<p class="j-apl-opis">${T("apl.nastepna_ranga", { nazwa: d.nastepna_ranga.nazwa, p: d.nastepna_ranga.poziom })}</p>`
        : html`<p class="j-apl-opis">${T("apl.maks")}</p>`)}
    </div></div>`;
}

function AplLiczby({ d }) {
  if (!Array.isArray(d) || !d.length) return html`<p class="j-apl-pusto">${T("apl.pusto")}</p>`;
  return html`<ul class="j-apl-liczby">${d.map((x, i) => html`<li key=${i} class=${cx(x.ton && `is-${x.ton}`)}>
    <span class="j-apl-emo" aria-hidden="true">${x.ikona}</span><b>${x.wartosc}</b><small>${x.etykieta}</small></li>`)}</ul>`;
}

function AplAtrybuty({ d }) {
  if (!Array.isArray(d) || !d.length) return html`<p class="j-apl-pusto">${T("apl.pusto")}</p>`;
  return html`<ul class="j-apl-atr">${d.map((a) => html`<li key=${a.id || a.nazwa}>
    <span class="j-apl-emo" aria-hidden="true">${a.ikona}</span>
    <span class="j-apl-atr-n">${a.nazwa}</span><b class="j-apl-atr-p">${T("apl.poz", { n: a.poziom })}</b>
    ${a.dzis > 0 && html`<span class="j-apl-chip is-plus">${T("apl.dzis_plus", { n: aplLiczba(a.dzis) })}</span>`}
    <${AplPasek} procent=${a.procent}/></li>`)}</ul>`;
}

function AplRozbicie({ d, ctx }) {
  if (!d) return null;
  const j = d.jednostka || ctx.jednostka;
  return html`<div class="j-apl-rozb">
    <p class="j-apl-suma"><b>+${aplLiczba(d.suma || 0)}</b> ${j}</p>
    ${(d.pozycje || []).length ? html`<ul>${d.pozycje.map((p, i) => html`<li key=${i}>
        <span class="j-apl-emo" aria-hidden="true">${p.ikona}</span><span class="j-apl-rozb-o">${p.opis}</span>
        ${p.uwaga && html`<span class="j-apl-chip">${p.uwaga}</span>`}<b>+${aplLiczba(p.wartosc)}${p.przed_limitem != null
          && html`<small class="j-apl-rozb-limit">${T("apl.z_limitu", { n: aplLiczba(p.przed_limitem) })}</small>`}</b></li>`)}</ul>`
      : html`<p class="j-apl-pusto">${T("apl.zero")}</p>`}
    ${(d.uwagi || []).map((u, i) => html`<p key=${i} class="j-apl-uwaga"><span aria-hidden="true">⛔</span> ${u}</p>`)}
  </div>`;
}

function AplMisje({ d, ctx }) {
  if (!Array.isArray(d) || !d.length) return html`<p class="j-apl-pusto">${T("apl.pusto")}</p>`;
  const zrobione = d.filter((x) => x.zrobione).length;
  return html`<div class="j-apl-misje"><p class="j-apl-licznik">${T("apl.misje_ile", { n: zrobione, z: d.length })}</p>
    <ul>${d.map((x, i) => html`<li key=${i} class=${cx(x.zrobione && "is-zrobione")}>
      <span class="j-apl-misja-z" aria-hidden="true">${x.zrobione ? "✓" : x.ikona}</span>
      <div class="j-apl-misja-t"><p>${x.opis}</p><${AplPasek} procent=${aplProcent(x.postep, x.cel)}/>
        <small>${aplLiczba(x.postep)} / ${aplLiczba(x.cel)}${x.zrobione ? ` · ${T("apl.zrobione")}` : ""}</small></div>
      ${x.nagroda && html`<span class="j-apl-chip is-nagroda">${T("apl.nagroda", { n: x.nagroda, j: ctx.jednostka })}</span>`}
    </li>`)}</ul></div>`;
}

function AplBilans({ d }) {
  if (!Array.isArray(d) || !d.length) return html`<p class="j-apl-pusto">${T("apl.pusto")}</p>`;
  return html`<ul class="j-apl-bilans">${d.map((x, i) => {
    const p = aplProcent(x.wartosc, x.cel);
    return html`<li key=${i} class=${cx(x.cel && x.wartosc > x.cel * 1.1 && "is-ponad")}>
      <span class="j-apl-bilans-n">${x.etykieta}</span>
      <span class="j-apl-bilans-w"><b>${aplLiczba(x.wartosc)}</b>${x.cel ? ` / ${aplLiczba(x.cel)}` : ""} ${x.jednostka || ""}</span>
      <${AplPasek} procent=${x.cel ? p : 0}/></li>`;
  })}</ul>`;
}

function AplPlomien({ dlugosc, zagrozona }) {
  return html`<div class=${cx("j-apl-plomien", zagrozona && "is-zagrozona", !dlugosc && "is-zgasly")} aria-hidden="true">
    <i class="j-apl-plomien-blask"></i><span class="j-apl-plomien-o">🔥</span></div>`;
}

function AplSeria({ d, kompakt }) {
  const [wybrany, setWybrany] = useState(null);
  if (!d) return null;
  const naglowek = html`<div class="j-apl-seria-g">
    <${AplPlomien} dlugosc=${d.dlugosc} zagrozona=${d.zagrozona}/>
    <div><p class="j-apl-seria-n"><b>${d.dlugosc}</b> <span>${T("apl.dni", { n: d.dlugosc }).replace(/^\S+\s/, "")}</span></p>
      <p class="j-apl-opis">${T("apl.rekord_serii", { n: d.rekord })} · <span class="j-apl-lod" title=${T("apl.zamrozenia")}>${"❄️".repeat(d.zamrozenia || 0)}<span class="j-apl-lod-pusty">${"❄️".repeat(Math.max(0, (d.zamrozenia_maks || 0) - (d.zamrozenia || 0)))}</span></span>
        <span class="j-sr">${T("apl.zamrozenia")}: ${d.zamrozenia}/${d.zamrozenia_maks}</span></p></div></div>`;
  if (kompakt) return html`<div class="j-apl-seria is-kompakt">${naglowek}</div>`;
  const tygodnie = aplTygodnie(d.dni);
  const dni = T("apl.dni_tyg").split(" ");
  return html`<div class="j-apl-seria">
    ${naglowek}
    <p class=${cx("j-apl-seria-stan", d.zagrozona ? "is-zagrozona" : d.aktywny_dzis && "is-ok")}>${d.zagrozona ? T("apl.zagrozona") : d.aktywny_dzis ? `✓ ${T("apl.seria_dzis")}` : ""}</p>
    ${d.tydzien_w_celu > 0 && html`<div class="j-apl-seria-tydz"><p>${T("apl.tydzien_zamrozenie", { n: d.aktywne_w_tygodniu, cel: d.tydzien_w_celu })}</p>
      <${AplPasek} procent=${aplProcent(d.aktywne_w_tygodniu, d.tydzien_w_celu)} klasa="is-lod"/></div>`}
    <div class="j-apl-kal" role="group" aria-label=${T("apl.kalendarz")}>
      ${dni.map((x) => html`<span key=${x} class="j-apl-kal-dt" aria-hidden="true">${x}</span>`)}
      ${tygodnie.map((t) => t.map((x) => html`<button type="button" key=${x.data} class=${cx("j-apl-kal-d", `is-${x.stan}`, wybrany === x.data && "is-wybrany")}
          style=${x.stan === "aktywny" ? { "--moc": Math.min(1, 0.35 + (x.xp || 0) / 220) } : undefined}
          aria-label=${T("apl.dzien", { data: aplData(x.data), stan: T(`apl.st_${x.stan}`), xp: x.xp || 0 })} aria-pressed=${wybrany === x.data ? "true" : "false"}
          disabled=${x.stan === "przyszly"} onClick=${() => setWybrany(wybrany === x.data ? null : x.data)}>
        <span aria-hidden="true">${x.stan === "zamrozony" ? "❄" : Number(x.data.slice(8))}</span></button>`))}
    </div>
    <p class="j-apl-kal-info" role="status">${(() => {
      const x = wybrany && (d.dni || []).find((y) => y.data === wybrany);
      return x ? T("apl.dzien", { data: aplData(x.data), stan: T(`apl.st_${x.stan}`), xp: x.xp || 0 }) : "";
    })()}</p>
  </div>`;
}

function AplOdznaki({ d }) {
  const [otwarta, setOtwarta] = useState(null);
  if (!Array.isArray(d) || !d.length) return html`<p class="j-apl-pusto">${T("apl.pusto")}</p>`;
  const zdobyte = d.filter((o) => o.tier > 0).length;
  const o = otwarta && d.find((x) => x.id === otwarta);
  return html`<div class="j-apl-odznaki"><p class="j-apl-licznik">${T("apl.zdobyte", { n: zdobyte, z: d.length })}</p>
    <ul>${d.map((x) => html`<${React.Fragment} key=${x.id}><li><button type="button" class=${cx("j-apl-odz", `is-t${x.tier || 0}`, otwarta === x.id && "is-otwarta")}
        aria-expanded=${otwarta === x.id ? "true" : "false"} aria-label=${`${x.nazwa}, ${x.tier ? x.tier_nazwa : T("apl.zablokowana")}`}
        onClick=${() => setOtwarta(otwarta === x.id ? null : x.id)}>
      <span class="j-apl-odz-i" aria-hidden="true">${x.ikona}${!x.tier && html`<i class="j-apl-odz-klodka">🔒</i>`}</span>
      <span class="j-apl-odz-n">${x.nazwa}</span>
      <span class="j-apl-odz-tiery" aria-hidden="true">${(x.tiery || []).map((t, i) => html`<i key=${i} class=${cx(i < x.tier && "is-jest")}></i>`)}</span>
      ${x.nastepny_prog != null && html`<${AplPasek} procent=${x.procent}/>`}
    </button></li>
    ${o && o.id === x.id && html`<li class="j-apl-odz-roz" role="region" aria-label=${o.nazwa}>
      <div class="j-apl-odz-roz-g"><b>${o.nazwa}</b><${Przycisk} rodzaj="cichy" maly ikona="x" etykieta=${T("ui.zamknij")} onClick=${() => setOtwarta(null)}/></div>
      <div class=${cx("j-apl-odz-szcz", `is-t${o.tier || 0}`)}>
        <span class="j-apl-odz-i is-duza" aria-hidden="true">${o.ikona}</span>
        <div><p class="j-apl-odz-tier">${o.tier ? o.tier_nazwa : T("apl.zablokowana")}</p><p class="j-apl-opis">${o.opis}</p>
          <p class="j-apl-odz-masz">${T("apl.masz", { n: aplLiczba(o.wartosc), j: o.jednostka || "" })}</p></div>
      </div>
      <ol class="j-apl-progi">${(o.tiery || []).map((t, i) => html`<li key=${i} class=${cx(i < o.tier && "is-jest", i === o.tier && "is-nastepny")}>
        <span aria-hidden="true">${t.ikona}</span><b>${t.nazwa}</b><span>${aplLiczba(t.prog)} ${o.jednostka || ""}</span>
        <em>${t.data ? T("apl.zdobyta", { data: aplData(t.data) }) : i === o.tier ? T("apl.brakuje", { n: aplLiczba(Math.max(0, t.prog - o.wartosc)), j: o.jednostka || "" }) : ""}</em></li>`)}</ol>
      ${o.nastepny_prog != null ? html`<div class="j-apl-odz-dalej"><p>${T("apl.nastepny_prog", { nazwa: (o.tiery[o.tier] || {}).nazwa || "" })}</p>
          <${AplPasek} procent=${o.procent}/><small>${aplLiczba(o.wartosc)} / ${aplLiczba(o.nastepny_prog)} ${o.jednostka || ""}</small></div>`
        : html`<p class="j-apl-odz-komplet">🥇 ${T("apl.komplet")}</p>`}
    </li>`}</${React.Fragment}>`)}</ul>
  </div>`;
}

function AplRekordy({ d, ctx }) {
  if (!Array.isArray(d) || !d.length) return html`<p class="j-apl-pusto">${T("apl.pusto")}</p>`;
  return html`<ul class="j-apl-rekordy">${d.map((r, i) => html`<li key=${r.id || i} class=${cx(ctx.swieze(r.data) && "is-nowy")}>
    <span class="j-apl-emo" aria-hidden="true">${r.ikona}</span>
    <span class="j-apl-rek-n">${r.nazwa}${ctx.swieze(r.data) && html` <span class="j-apl-chip is-nowy">${T("apl.nowy")}</span>`}</span>
    <b class="j-apl-rek-w">${r.wartosc}</b><small>${aplData(r.data)}</small></li>`)}</ul>`;
}

function AplWyzwanie({ d, ctx }) {
  if (!d) return html`<p class="j-apl-pusto">${T("apl.pusto")}</p>`;
  return html`<div class=${cx("j-apl-wyzw", d.wykonane && "is-wykonane")}>
    <span class="j-apl-emo is-duza" aria-hidden="true">${d.ikona || "🎯"}</span>
    <div class="j-apl-wyzw-t"><p>${d.opis}</p><${AplPasek} procent=${aplProcent(d.postep, d.cel)}/>
      <small>${aplLiczba(d.postep)} / ${aplLiczba(d.cel)}</small></div>
    ${d.wykonane ? html`<span class="j-apl-pieczec">${T("apl.wykonane")}</span>`
      : d.nagroda && html`<span class="j-apl-chip is-nagroda">${T("apl.nagroda", { n: d.nagroda, j: ctx.jednostka })}</span>`}
  </div>`;
}

function AplWykres({ d }) {
  const s = (d && d.slupki) || [];
  if (!s.length) return html`<p class="j-apl-pusto">${T("apl.pusto")}</p>`;
  const maks = Math.max(1, ...s.map((x) => Number(x.wartosc) || 0));
  return html`<div class="j-apl-wykres" role="img" aria-label=${s.map((x) => `${x.etykieta}: ${x.wartosc} ${d.jednostka || ""}`).join(", ")}>
    ${s.map((x, i) => html`<div key=${i} class=${cx("j-apl-slupek", x.wyroznij && "is-teraz", Number(x.wartosc) === maks && "is-maks")}>
      <b>${aplLiczba(x.wartosc)}</b><span class="j-apl-slupek-k"><i style=${{ height: `${Math.max(2, (100 * (Number(x.wartosc) || 0)) / maks)}%` }}></i></span>
      <small>${x.wyroznij ? T("apl.teraz") : x.etykieta}</small></div>`)}
  </div>`;
}

// odpowiedź agenta z kartą wyniku (aplKartaWyniku): zdanie przed i po zostaje zwykłym tekstem, karta w środku
function AplOdpowiedz({ k: { przed, karta: k, po }, pomin }) {
  const plus = (x) => `+${aplLiczba(x)}`;
  return html`<div class="j-apl-odp">
    ${przed && html`<${TrescMd} tekst=${przed} pomin=${pomin} klasa="j-msg-t"/>`}
    <section class="j-apl-wynik" aria-label=${T("apl.karta")}>
      <header class="j-apl-wynik-g">
        <span class="j-apl-wynik-d">${/^\d{4}-\d\d-\d\d$/.test(k.data) ? aplData(k.data) : k.data}</span>
        <b class="j-apl-wynik-xp">${plus(k.xp)} <small>XP</small></b>
        ${k.sufit && html`<span class="j-apl-chip">${T("apl.sufit")}</span>`}
      </header>
      ${k.pozycje.length > 0 && html`<ul class="j-apl-wynik-poz">${k.pozycje.map((p, i) => html`<li key=${i}>
        <span class="j-apl-emo" aria-hidden="true">${p.ikona}</span><span class="j-apl-wynik-o">${p.opis}${p.uwaga && html`<small>${p.uwaga}</small>`}</span>
        <b>${plus(p.xp)}</b></li>`)}</ul>`}
      ${k.limity.map((u, i) => html`<p key=${i} class="j-apl-uwaga"><span aria-hidden="true">⛔</span> ${u}</p>`)}
      ${k.nowe.length > 0 && html`<ul class="j-apl-wynik-nowe">${k.nowe.map((x, i) => html`<li key=${i} class=${`is-${x.rodzaj}`}>
        <span class="j-apl-emo" aria-hidden="true">${x.rodzaj === "odznaka" ? "🏅" : "🏆"}</span>
        <span><small>${T(x.rodzaj === "odznaka" ? "apl.nowa_odznaka" : "apl.rekord")}</small><b>${x.tekst}</b></span></li>`)}</ul>`}
      ${(k.poziom || k.seria) && html`<div class="j-apl-wynik-stan">
        ${k.poziom && html`<div class="j-apl-wynik-lvl">
          <span class="j-apl-wynik-godlo" aria-label=${`${T("apl.poziom")} ${k.poziom.n}`}>${k.poziom.n}</span>
          <div><p><b>${k.poziom.ranga}</b>${k.poziom.awans && html` <span class="j-apl-chip is-nagroda">${T("apl.awans")}</span>`}</p>
            <${AplPasek} procent=${k.poziom.procent} klasa="is-xp"/>
            <small>${aplLiczba(k.poziom.xp)} XP${k.poziom.do != null ? ` · ${T("apl.do_poziomu", { p: k.poziom.n + 1, xp: `${aplLiczba(k.poziom.do)} XP` })}` : ""}</small></div></div>`}
        ${k.seria && html`<div class=${cx("j-apl-wynik-seria", k.seria.zagrozona && "is-zagrozona")}>
          <span aria-hidden="true">🔥</span><b>${k.seria.n}</b><small>${T("apl.dni", { n: k.seria.n }).replace(/^\S+\s/, "")}</small>
          ${k.seria.zagrozona && html`<em>${T("apl.zagrozona_krotko")}</em>`}</div>`}
      </div>`}
      ${k.atrybuty && html`<ul class="j-apl-wynik-atr">${k.atrybuty.map((a, i) => html`<li key=${i} class=${cx(a.plus && "is-plus", a.awans && "is-awans")}>
        <span aria-hidden="true">${a.ikona}</span>${a.nazwa} <b>${a.poziom}</b>${a.plus ? html`<small>${plus(a.plus)}${a.awans ? " ⬆" : ""}</small>` : null}</li>`)}</ul>`}
      ${k.misje && html`<div class="j-apl-wynik-misje"><p class="j-et">${T("apl.misje")}</p><ul>${k.misje.map((x, i) => html`<li key=${i} class=${cx(x.zrobione && "is-zrobione")}>
        <span class="j-apl-wynik-ok" aria-hidden="true">${x.zrobione ? "✓" : ""}</span><span>${x.opis}</span>
        ${!x.zrobione && x.cel ? html`<small>${aplLiczba(x.postep)}/${aplLiczba(x.cel)}</small>` : null}</li>`)}</ul></div>`}
      ${(k.wyzwanie || k.jedzenie) && html`<div class="j-apl-wynik-stopka">
        ${k.wyzwanie && html`<p><span aria-hidden="true">🗓️</span> ${k.wyzwanie.opis}${k.wyzwanie.wykonane ? " ✓" : ""}</p>`}
        ${k.jedzenie && html`<p><span aria-hidden="true">🍽️</span> ${k.jedzenie}</p>`}</div>`}
    </section>
    ${po && html`<${TrescMd} tekst=${po} pomin=${pomin} klasa="j-msg-t"/>`}
  </div>`;
}

// szybkie wpisy: akcja z samym polem (bez szablonu) to pole jednego zdania na wierzchu; reszta to przyciski, które
// otwierają pole z szablonem (i wybór zdjęcia); „polecenie” zapisuje od razu, „rozmowa” idzie do rozmowy z agentem
function AplAkcje({ s, ctx }) {
  const ids = (s.akcje || []).filter((id) => ctx.m.akcje[id]);
  const [otwarta, setOtwarta] = useState(null);
  const zdanie = ids.filter((id) => { const a = ctx.m.akcje[id]; return a.pole && !a.szablon && !a.zdjecie; });
  const przyciski = ids.filter((id) => !zdanie.includes(id));
  return html`<div class="j-apl-akcje">
    ${zdanie.map((id) => html`<${AplWpis} key=${id} id=${id} ctx=${ctx} stale=${true}/>`)}
    <div class="j-apl-akcje-p">${przyciski.map((id) => {
      const a = ctx.m.akcje[id];
      return html`<button type="button" key=${id} class=${cx("j-apl-akcja", otwarta === id && "is-otwarta")} aria-expanded=${otwarta === id ? "true" : "false"}
          onClick=${() => setOtwarta(otwarta === id ? null : id)}>
        <span class="j-apl-emo" aria-hidden="true">${a.ikona || "＋"}</span><span>${aplTekst(a, "etykieta")}</span>
        <small>${a.rodzaj === "rozmowa" ? T("apl.do_rozmowy") : T("apl.od_razu")}</small></button>`;
    })}</div>
    ${otwarta && html`<${AplWpis} key=${otwarta} id=${otwarta} ctx=${ctx} onKoniec=${() => setOtwarta(null)}/>`}
  </div>`;
}

function AplWpis({ id, ctx, stale, onKoniec }) {
  const a = ctx.m.akcje[id];
  const [tekst, setTekst] = useState(a.szablon || "");
  const [obraz, setObraz] = useState(null);
  const [trwa, setTrwa] = useState(false);
  const [info, setInfo] = useState(null);           // {tekst, blad, zapas}
  const pole = useRef(null), wybor = useRef(null);
  useEffect(() => { if (!stale && pole.current) { pole.current.focus(); const n = pole.current.value.length; pole.current.setSelectionRange(n, n); } }, []);
  const zdjecie = async (f) => {
    if (!f) return;
    if (!ZAL_OBRAZ.test(f.type || "")) { setInfo({ blad: true, tekst: T("apl.zly_obraz") }); return; }
    try { setObraz({ nazwa: f.name || "zdjecie", dane: await imageDataUrl(f) }); setInfo(null); } catch (_) { setInfo({ blad: true, tekst: T("apl.zly_obraz") }); }
  };
  const doRozmowy = async (t, obrazy) => {
    const ok = await ctx.doRozmowy(t, obrazy || []);
    if (ok) { setTekst(stale ? "" : a.szablon || ""); setObraz(null); setInfo(null); if (onKoniec) onKoniec(); }
    else setInfo({ blad: true, tekst: T("apl.blad_wysylki") });
  };
  const wyslij = async (e) => {
    if (e) e.preventDefault();
    if (trwa) return;
    if (a.zdjecie && !obraz) { setInfo({ blad: true, tekst: T("apl.zdjecie_brak") }); return; }
    setTrwa(true);
    let cofnij = null;
    try {
      if (a.rodzaj === "rozmowa") { await doRozmowy(aplWiadomosc(a, tekst), obraz ? [obraz] : []); return; }
      cofnij = ctx.optymistycznie(tekst, a.ikona);
      const r = await aplApi.akcja(ctx.agent, id, a.pole || a.szablon ? tekst : null);
      const w = aplWynik(r && r.wynik);
      ctx.koniecZapisu(cofnij);
      ctx.wczytaj(r && r.odswiez, { poAkcji: !cofnij, gotowe: r && r.dane });
      if (w.nic || w.nierozpoznane.length) {
        setInfo({ tekst: w.nic ? T("apl.nic") : `${T("apl.zapisano", { n: w.n })} ${T("apl.nierozpoznane", { tekst: w.nierozpoznane.join(", ") })}`,
          zapas: a.zapas === "rozmowa" ? (w.nic ? tekst : w.nierozpoznane.join(", ")) : null, blad: w.nic });
        return;
      }
      if (!cofnij) Komunikaty.pokaz(T("apl.zapisano", { n: w.n }));
      setTekst(stale ? "" : a.szablon || "");
      setInfo(null);
      if (onKoniec) onKoniec();
    } catch (err) {
      if (cofnij) { ctx.koniecZapisu(cofnij); cofnij(); }
      setInfo({ blad: true, tekst: err && err.tekst ? err.tekst() : T("blad.ogolny"), zapas: a.zapas === "rozmowa" ? tekst : null });
    } finally { setTrwa(false); }
  };
  const podpowiedz = aplTekst(a, "podpowiedz");
  return html`<form class=${cx("j-apl-wpis", stale && "is-stale")} onSubmit=${wyslij}>
    <label class="j-apl-wpis-g"><span class="j-apl-emo" aria-hidden="true">${a.ikona}</span><span>${aplTekst(a, "etykieta")}</span>
      <small>${a.rodzaj === "rozmowa" ? T("apl.do_rozmowy") : T("apl.od_razu")}</small></label>
    ${a.zdjecie && html`<div class="j-apl-zdj">
      ${obraz && html`<img src=${obraz.dane} alt=""/>`}
      <button type="button" class="j-apl-zdj-b" onClick=${() => wybor.current && wybor.current.click()}>📷 ${obraz ? T("apl.zdjecie_zmien") : T("apl.zdjecie")}</button>
      <input type="file" accept="image/png,image/jpeg,image/webp,image/gif" capture="environment" hidden ref=${wybor}
        onChange=${(e) => { zdjecie(e.target.files && e.target.files[0]); e.target.value = ""; }}/></div>`}
    <div class="j-apl-wpis-r">
      ${(a.pole || !a.zdjecie) && html`<input ref=${pole} class="j-apl-pole" value=${tekst} maxLength="300" enterkeyhint="send"
        placeholder=${podpowiedz} aria-label=${aplTekst(a, "etykieta")} onInput=${(e) => setTekst(e.target.value)}
        onKeyDown=${(e) => { if (e.key === "Escape" && onKoniec) { e.preventDefault(); e.stopPropagation(); onKoniec(); } }}/>`}
      <button type="submit" class="j-apl-wyslij" disabled=${trwa || (!aplWiadomosc(a, tekst) && !obraz)}>
        ${trwa ? html`<${Spinner}/>` : a.rodzaj === "rozmowa" ? T("apl.wyslij") : T("apl.zapisz")}</button>
    </div>
    ${podpowiedz && a.pole && !stale && html`<p class="j-apl-wpis-podp">${podpowiedz}</p>`}
    ${info && html`<div class=${cx("j-apl-wpis-info", info.blad && "is-blad")} role=${info.blad ? "alert" : "status"}>
      <span>${info.tekst}</span>
      ${info.zapas && html`<button type="button" class="j-link" onClick=${() => doRozmowy(info.zapas)}>${T("apl.wyslij_rozmowa")}</button>`}</div>`}
  </form>`;
}

const APL_KOMPONENTY = {
  poziom: AplPoziom, liczby: AplLiczby, atrybuty: AplAtrybuty, rozbicie: AplRozbicie, misje: AplMisje, bilans: AplBilans,
  seria: AplSeria, odznaki: AplOdznaki, rekordy: AplRekordy, wyzwanie: AplWyzwanie, wykres: AplWykres,
};

function AplSekcja({ s, ctx, i }) {
  const tytul = aplTekst(s, "tytul");
  const tresc = s.typ === "akcje" ? html`<${AplAkcje} s=${s} ctx=${ctx}/>` : (() => {
    const K = APL_KOMPONENTY[s.typ];
    const zrodlo = String(s.dane || "").split(".")[0];
    if (!K) return null;
    if (ctx.dane[zrodlo] === undefined) {
      return ctx.bledy[zrodlo] ? html`<p class="j-apl-pusto is-blad" role="alert">${ctx.bledy[zrodlo]}</p>`
        : html`<p class="j-apl-pusto"><${Spinner}/></p>`;
    }
    return html`<${K} d=${aplWez(ctx.dane, s.dane)} ctx=${ctx}/>`;
  })();
  return html`<section class=${cx("j-apl-sek", `is-${s.typ}`, s.szeroka && "is-szeroka")} style=${{ "--i": i }}>
    ${tytul && html`<h2 class="j-et">${tytul}</h2>`}${tresc}</section>`;
}

// święto: awans, nowa odznaka albo rekord na pełnym ekranie, jedno po drugim; „Dalej” zapisuje je jako widziane
function AplSwieto({ lista, onDalej, styl }) {
  const ref = useRef(null);
  const z = lista[0];
  useWarstwa(true, onDalej, ref);
  React.useLayoutEffect(() => { const el = ref.current; Bezwladnosc.okno(el, true); return () => Bezwladnosc.okno(el, false); }, []);
  useEffect(() => { const b = ref.current && ref.current.querySelector("button"); if (b) b.focus(); }, [z && z.klucz]);
  const naglowek = T(z.rodzaj === "awans" ? "apl.swieto_awans" : z.rodzaj === "odznaka" ? "apl.swieto_odznaka" : "apl.swieto_rekord");
  return html`<div class="j-apl-swieto" role="dialog" aria-modal="true" aria-label=${T("apl.swieta")} ref=${ref} tabIndex="-1" onClick=${onDalej} style=${styl}>
    <div class=${cx("j-apl-swieto-k", `is-${z.rodzaj}`, z.tier && `is-t${z.tier}`)} key=${z.klucz} onClick=${(e) => e.stopPropagation()}>
      <i class="j-apl-promienie" aria-hidden="true"></i>
      <span class="j-apl-konfetti" aria-hidden="true">${Array.from({ length: 18 }, (_, i) => html`<i key=${i} style=${{ "--x": `${(i * 37) % 100}%`, "--d": `${(i % 6) * 0.12}s`, "--r": `${(i * 53) % 360}deg` }}></i>`)}</span>
      <p class="j-apl-swieto-n">${naglowek}</p>
      <span class="j-apl-swieto-i" aria-hidden="true">${z.ikona}</span>
      <p class="j-apl-swieto-t">${z.tytul}</p><p class="j-apl-swieto-o">${z.opis}</p>
      <button type="button" class="j-apl-wyslij" onClick=${onDalej}>${lista.length > 1 ? `${T("apl.dalej")} (${lista.length - 1})` : T("apl.super")}</button>
    </div></div>`;
}

const wRozmowieFn = (watekId) => watekId !== undefined;

// szybkie wpisy nad polem wiadomości (aplikacja w rozmowie): jeden dotyk. Akcja „polecenie” z szablonem (np.
// „sauna 15 min”) zmienia grę od razu z podglądu źródła (manifest `podglad`), zapisuje w tle i przy błędzie cofa
// zmianę z komunikatem; bez podglądu czeka na zapis i pokazuje komunikat z „Zmień” (szablon do pola wiadomości).
// „rozmowa” ze zdjęciem otwiera wybór zdjęcia i wysyła je od razu, bez zdjęcia wstawia szablon do pola wiadomości.
function AplSzybkie({ ids, ctx, watekId }) {
  const [trwa, setTrwa] = useState(null);
  const wybor = useRef(null), doZdjecia = useRef(null);
  const doPola = (tekst) => akcje.doKompozytora(watekId, { tekst, fokus: true });
  const klik = async (id) => {
    const a = ctx.m.akcje[id];
    if (a.rodzaj === "rozmowa") {
      if (a.zdjecie) { doZdjecia.current = id; if (wybor.current) wybor.current.click(); return; }
      doPola(a.szablon || "");
      return;
    }
    if (!a.szablon) { doPola(""); return; }
    const cofnij = ctx.optymistycznie(a.szablon, a.ikona);
    if (!cofnij) setTrwa(id);
    try {
      const r = await aplApi.akcja(ctx.agent, id, a.szablon);
      const w = aplWynik(r && r.wynik);
      ctx.koniecZapisu(cofnij);
      ctx.wczytaj(r && r.odswiez, { poAkcji: !cofnij, gotowe: r && r.dane });
      if (w.nic || !cofnij) {
        Komunikaty.pokaz(w.nic ? T("apl.nic") : `${T("apl.zapisano", { n: w.n })} ${a.szablon}`,
          { etykieta: T("apl.zmien"), akcja: () => doPola(a.szablon) });
      }
    } catch (e) {
      if (cofnij) { ctx.koniecZapisu(cofnij); cofnij(); }
      Komunikaty.pokaz(T("apl.cofniete", { co: a.szablon, blad: e && e.tekst ? e.tekst() : T("blad.ogolny") }), { rodzaj: "blad" });
    } finally { setTrwa(null); }
  };
  const zdjecie = async (f) => {
    const a = ctx.m.akcje[doZdjecia.current];
    if (!f || !a) return;
    if (!ZAL_OBRAZ.test(f.type || "")) { Komunikaty.pokaz(T("apl.zly_obraz"), { rodzaj: "blad" }); return; }
    setTrwa(doZdjecia.current);
    try {
      const ok = await ctx.doRozmowy(aplWiadomosc(a, ""), [{ nazwa: f.name || "zdjecie", dane: await imageDataUrl(f) }]);
      if (!ok) Komunikaty.pokaz(T("apl.blad_wysylki"), { rodzaj: "blad" });
    } catch (_) { Komunikaty.pokaz(T("apl.zly_obraz"), { rodzaj: "blad" }); } finally { setTrwa(null); }
  };
  return html`<div class="j-aplr-szybkie" role="group" aria-label=${T("apl.szybki")}>
    ${ids.map((id) => {
      const a = ctx.m.akcje[id], et = aplTekst(a, "etykieta");
      return html`<button type="button" key=${id} class="j-aplr-chip" disabled=${trwa === id} aria-label=${et}
          title=${a.rodzaj === "rozmowa" ? T("apl.do_rozmowy") : `${a.szablon || ""} · ${T("apl.od_razu")}`} onClick=${() => klik(id)}>
        ${trwa === id ? html`<${Spinner}/>` : html`<span class="j-aplr-chip-i" aria-hidden="true">${a.ikona}</span>`}<span>${et}</span></button>`;
    })}
    <input type="file" accept="image/png,image/jpeg,image/webp,image/gif" hidden ref=${wybor} tabIndex="-1" aria-hidden="true"
      onChange=${(e) => { zdjecie(e.target.files && e.target.files[0]); e.target.value = ""; }}/>
  </div>`;
}

// wersja strony agenta z listy aplikacji (GET /app); null = brak (stary serwer albo zła strona)
const aplWersja = (agent) => (sklep.stan().aplikacje.find((a) => a.agent === agent) || {}).strona_wersja || null;

// Własna strona aplikacji na cały ekran (#/app/<agent> agenta z `strona` w manifeście): ramka srcdoc z treścią
// app/<strona> i CSP z serwera, sandbox="allow-scripts" bez allow-same-origin, most aplMost. Telefon: bez belki panelu
// (wyjście przez dok z przyciskiem menu albo gest paska z pasa nad lewą krawędzią ramki), przewija się tylko ramka;
// i przejściem do rozmowy. Drugie załadowanie ramki = strona przeszła pod inny adres: most milknie, ramka znika.
// W gnieździe (AplGniazdo) ramka żyje stale: `widoczna` = trasa #/app/<agent>, ukryta leży pod spodem w pełnym
// rozmiarze bez odświeżania; `wersja` = wersja strony z listy, nowa podmienia ramkę dopiero w ukryciu.
function AplStrona({ agent, m, widoczna = true, wersja = null }) {
  const telefon = useTelefon();
  // treść strony do srcdoc (z CSP z serwera): z pamięci od razu, gdy ma wersję z listy aplikacji
  const wersjaKodu = useRef(wersja || aplWersja(agent));
  const [kod, setKod] = useState(() => AplPamiec.strona(agent, wersjaKodu.current));
  const [blad, setBlad] = useState(null);
  const [wyszla, setWyszla] = useState(false);
  const [proba, setProba] = useState(0);
  const [nr, setNr] = useState(0);                   // podmiana strony na nową wersję (nowa ramka)
  const ramka = useRef(null), wybor = useRef(null), naObraz = useRef(null), most = useRef(null), ladowania = useRef(0);
  const widocznaRef = useRef(widoczna), bylaWidoczna = useRef(widoczna);
  widocznaRef.current = widoczna;
  const klucz = useSklep((s) => (s.rozmowcy.find((r) => r.cel === agent) || {}).klucz || null);

  useEffect(() => {
    if (proba === 0 && kod) return undefined;
    let zyje = true;
    setKod(null);
    aplApi.strona(agent).then((r) => {
      AplPamiec.dajStrone(agent, r.html, r.wersja);
      if (!zyje) return;
      wersjaKodu.current = r.wersja || null;
      setKod(r.html);
    }, (e) => zyje && setBlad(e));
    return () => { zyje = false; };
  }, [agent, proba]);
  // nowa wersja strony: podmiana tylko ukrytej ramki (otwarta zostaje do wyjścia)
  useEffect(() => {
    if (widoczna || !wersja || wersja === wersjaKodu.current) return;
    const z = AplPamiec.strona(agent, wersja);
    if (!z) return;
    wersjaKodu.current = wersja;
    ladowania.current = 0;
    setBlad(null); setWyszla(false); setKod(z); setNr((n) => n + 1);
  }, [widoczna, wersja]);
  // pokazanie ukrytej ramki: stan, który przyszedł w ukryciu, i świeży z serwera (cicho, tylko inny)
  useEffect(() => {
    if (widoczna && !bylaWidoczna.current && most.current) most.current.pokaz();
    bylaWidoczna.current = widoczna;
  }, [widoczna]);

  // wybór zdjęcia dla polecenia „zdjecie”: obraz albo null (anulowany wybór, zły plik)
  const oddaj = (v) => { const f = naObraz.current; naObraz.current = null; if (f) f(v); };
  useEffect(() => {
    const el = wybor.current, anuluj = () => oddaj(null);
    if (el) el.addEventListener("cancel", anuluj);
    return () => { if (el) el.removeEventListener("cancel", anuluj); oddaj(null); };
  }, [kod]);
  const plik = async (f) => {
    if (!f) { oddaj(null); return; }
    if (!ZAL_OBRAZ.test(f.type || "")) { Komunikaty.pokaz(T("apl.zly_obraz"), { rodzaj: "blad" }); oddaj(null); return; }
    try { oddaj({ nazwa: f.name || "zdjecie", dane: await imageDataUrl(f) }); } catch (_) { oddaj(null); }
  };

  useEffect(() => {
    if (!kod) return undefined;
    const b = aplMost({
      okno: () => ramka.current && ramka.current.contentWindow, agent, m, api: aplApi, pamiec: AplPamiec, jezyk: () => (isPL() ? "pl" : "en"),
      widoczna: () => widocznaRef.current,
      doRozmowy: async (tekst, obrazy) => !!(await aplDoRozmowy({ rozmowcy: sklep.stan().rozmowcy, agent, tekst, obrazy, wyslij: akcje.wyslij })),
      zdjecie: () => new Promise((ok) => {
        oddaj(null);
        naObraz.current = ok;
        if (wybor.current) wybor.current.click(); else oddaj(null);
      }),
      otworzRozmowe: () => {
        const k = (sklep.stan().rozmowcy.find((r) => r.cel === agent) || {}).klucz;
        Trasa.idz(k ? { widok: "rozmowca", rozmowca: k } : { widok: "nowa", agent });
      },
    });
    most.current = b;
    const sluchaj = (e) => { b.obsluz(e); };
    const naKarte = () => { if (document.visibilityState === "visible") b.tik(); };
    window.addEventListener("message", sluchaj);
    document.addEventListener("visibilitychange", naKarte);
    const zr = m.zrodla[m.most.stan];
    const co = zr && zr.odswiez_s > 0 ? setInterval(() => { if (document.visibilityState !== "hidden") b.tik(); }, zr.odswiez_s * 1000) : 0;
    return () => {
      b.zamknij();
      most.current = null;
      window.removeEventListener("message", sluchaj);
      document.removeEventListener("visibilitychange", naKarte);
      clearInterval(co);
    };
  }, [kod, agent]);
  // koniec tury agenta (np. wpisał posiłek albo trening ze zdjęcia): świeży stan do ramki (ukrytej: do pamięci)
  useEffect(() => {
    if (!klucz) return undefined;
    return Strumien.naZdarzenie("rozmowca.stan", (d) => { if (d.klucz === klucz && (d.stan === "wolny" || d.stan === "w_tle") && most.current) most.current.wypchnij(); });
  }, [klucz]);

  const zaladowana = () => {
    ladowania.current += 1;
    if (ladowania.current > 1) { if (most.current) most.current.zamknij(); setWyszla(true); }
  };
  const nazwa = aplTekst(m, "nazwa");
  const styl = { "--apl": m.akcent || "var(--j-uwaga)", "--apl-2": m.akcent_2 || m.akcent || "var(--j-uwaga)" };
  const doRozmowcy = klucz ? Trasa.zbuduj({ widok: "rozmowca", rozmowca: klucz }) : Trasa.zbuduj({ widok: "nowa", agent });
  const ponow = html`<button type="button" class="j-link" onClick=${() => { ladowania.current = 0; setBlad(null); setWyszla(false); setProba((p) => p + 1); }}>
    ${T("apl.wczytaj_ponownie")}</button>`;
  let tresc;
  if (blad) tresc = html`<${Pusto} ikona="alert" tytul=${blad.status === 404 ? blad.tekst() : T("apl.blad")}>${blad.status !== 404 && ponow}</${Pusto}>`;
  else if (wyszla) tresc = html`<${Pusto} ikona="alert" tytul=${T("apl.ramka_wyszla")}>${ponow}</${Pusto}>`;
  else if (!kod) tresc = html`<p class="j-pasek-pusto" role="status"><${Spinner}/> ${T("apl.laduje")}</p>`;
  else {
    tresc = html`<iframe key=${`${proba}.${nr}`} ref=${ramka} class="j-apls-f" title=${T("apl.ramka", { nazwa })} sandbox="allow-scripts"
      referrerPolicy="no-referrer" srcDoc=${kod} onLoad=${zaladowana}></iframe>`;
  }
  return html`<div class=${cx("j-apls", !widoczna && "is-ukryta")} style=${styl} aria-hidden=${widoczna ? undefined : "true"}>
    ${!telefon && html`<${NaglowekWidoku} tytul=${html`<span class="j-apl-tytul"><span class="j-apl-tytul-i" aria-hidden="true">${m.ikona}</span>${nazwa}</span>`}
        opis=${aplTekst(m, "opis")}>
      <a class="j-apl-do-rozmowy" href=${doRozmowcy}><${Ikona} n="msg" r=${16}/><span>${T("apl.rozmowa")}</span></a>
    </${NaglowekWidoku}>`}
    <div class="j-apls-r">${tresc}${telefon && kod && html`<div class="j-apls-krawedz" aria-hidden="true"></div>`}</div>
    <input type="file" accept="image/png,image/jpeg,image/webp,image/gif" hidden ref=${wybor} tabIndex="-1" aria-hidden="true"
      onChange=${(e) => { const f = e.target.files && e.target.files[0]; e.target.value = ""; plik(f); }}/>
  </div>`;
}

// Stałe gniazdo ramek w <main> panelu (90-app.js), poza widokiem trasy: aplikacje ze stroną wczytane z wyprzedzeniem
// (sklep `apl_ramki` {agent: wersja strony}, aplWyprzedz) mają ramkę zamontowaną raz; wejście na #/app/<agent>
// tylko ją pokazuje (`widoczna` = agent z trasy), wyjście chowa, bez ponownego parsowania strony.
function AplGniazdo({ widoczna }) {
  const ramki = useSklep((s) => s.apl_ramki, plytko);
  return Object.entries(ramki).map(([agent, wersja]) => {
    const m = AplPamiec.manifest(agent);
    return m && m.strona ? html`<${AplStrona} key=${agent} agent=${agent} m=${m} wersja=${wersja} widoczna=${widoczna === agent}/>` : null;
  });
}

const APL_WIDZIANE = (agent) => `jarvo.apl.swieta.${agent}`;

// `watekId` (i `rozmowca`): aplikacja w rozmowie z agentem (#/o/<rozmówca>, domyślnie dla agenta z aplikacją): jedna
// przewijana oś (panel gry nad rozmową na telefonie, obok na komputerze), pasek stanu stałej wysokości, szybkie wpisy
// nad polem wiadomości. Bez `watekId`: sama aplikacja z zakładkami (#/app/<agent> agenta bez stałej rozmowy).
function AplikacjaAgenta({ agent, zakladka, watekId, rozmowca: kluczRozmowcy }) {
  const telefon = useWaskiEkran();                  // < 1024 px: panel gry w osi rozmowy, szerzej obok niej
  // manifest aplikacji z własną stroną z pamięci (wczytany z wyprzedzeniem): ramka bez czekania na zapytanie
  const [m, setM] = useState(() => AplPamiec.manifest(agent));
  const [blad, setBlad] = useState(null);
  const [proba, setProba] = useState(0);
  const [dane, setDane] = useState({});
  const [bledy, setBledy] = useState({});
  const [laduje, setLaduje] = useState(false);
  const [przyrost, setPrzyrost] = useState(null);     // {n, id, ikona}: „+25 XP” pod paskiem stanu po wpisie
  const [swieta, setSwieta] = useState([]);
  const [szybki, setSzybki] = useState(false);      // szybki wpis pod kciukiem (przycisk „+” z każdego widoku)
  const [przewiniete, setPrzewiniete] = useState(false);   // telefon: pas bohatera zwinięty po przewinięciu
  const mRef = useRef(m), daneRef = useRef({}), oczekuje = useRef(0), korzen = useRef(null);
  const rozmowca = useSklep((s) => s.rozmowcy.find((r) => r.cel === agent) || null);
  const klucz = rozmowca && rozmowca.klucz;

  const wczytaj = useCallback(async (zrodla, { poAkcji = false, gotowe = null } = {}) => {
    const mm = mRef.current;
    if (!mm || mm.strona) return;                 // własna strona bierze stan sama, przez most (AplStrona)
    const ids = (zrodla && zrodla.length ? zrodla : Object.keys(mm.zrodla)).filter((z) => mm.zrodla[z]);
    setLaduje(true);
    const przed = mm.przyrost ? aplWez(daneRef.current, mm.przyrost.dane) : undefined;
    // nowy stan z odpowiedzi zapisu (POST …/akcje zwraca `dane`) bez drugiego zapytania; reszta z GET …/dane
    const wyniki = await Promise.all(ids.map((z) => (gotowe && gotowe[z] !== undefined ? Promise.resolve([z, gotowe[z], null])
      : aplApi.dane(agent, z).then((r) => [z, r.dane, null], (e) => [z, undefined, e]))));
    const nowe = { ...daneRef.current }, bl = {};
    for (const [z, d, e] of wyniki) { if (e) bl[z] = e.tekst ? e.tekst() : String(e); else nowe[z] = d; }
    daneRef.current = nowe;
    setDane(nowe);
    setBledy((b) => ({ ...b, ...Object.fromEntries(ids.map((z) => [z, bl[z] || null])) }));
    setLaduje(false);
    if (poAkcji && mm.przyrost) {
      const n = aplPrzyrost(przed, aplWez(nowe, mm.przyrost.dane));
      if (n > 0) setPrzyrost({ n, id: Date.now() });
    }
    if (mm.swieta) {
      const nowo = aplNoweSwieta(aplWez(nowe, mm.swieta), Pamiec.wez(APL_WIDZIANE(agent), []));
      if (nowo.length) setSwieta((q) => q.concat(nowo.filter((z) => !q.some((x) => x.klucz === z.klucz))));
    }
  }, [agent]);

  // natychmiastowa zmiana po szybkim wpisie (manifest `podglad`): nowy stan od razu, zapis w tle; zwraca cofnięcie
  // albo null (brak podglądu dla tekstu albo trwa już inny zapis: podgląd liczony przed nim by go zgubił)
  const optymistycznie = useCallback((tekst, ikona) => {
    const mm = mRef.current;
    if (!mm || !mm.podglad || oczekuje.current > 0) return null;
    const przed = daneRef.current;
    const nowe = aplPodglad(przed, mm.podglad, tekst);
    if (!nowe) return null;
    oczekuje.current += 1;
    daneRef.current = nowe;
    setDane(nowe);
    const n = mm.przyrost ? aplPrzyrost(aplWez(przed, mm.przyrost.dane), aplWez(nowe, mm.przyrost.dane)) : 0;
    setPrzyrost({ n, id: Date.now(), ikona });
    return () => {
      if (daneRef.current === nowe) { daneRef.current = przed; setDane(przed); } else wczytaj();
      setPrzyrost(null);
    };
  }, [wczytaj]);
  const koniecZapisu = useCallback((cofnij) => { if (cofnij) oczekuje.current = Math.max(0, oczekuje.current - 1); }, []);
  // odpowiedź agenta w formacie z manifestu („odpowiedzi”) jako karta w rozmowie, inna zostaje zwykłym tekstem
  const karta = useMemo(() => (m && m.odpowiedzi === "karta-wyniku" ? (tekst, pomin) => {
    const k = aplKartaWyniku(tekst);
    return k ? html`<${AplOdpowiedz} k=${k} pomin=${pomin}/>` : null;
  } : null), [m]);

  useEffect(() => {
    let zyje = true;
    const wezManifest = () => aplApi.manifest(agent).then((r) => { if (r.manifest.strona) AplPamiec.dajManifest(agent, r.manifest); return r.manifest; });
    // manifest z pamięci już rysuje ramkę: nowy tylko do pamięci (na następne otwarcie), z dala od ścieżki wejścia
    if (proba === 0 && mRef.current) {
      const t = setTimeout(() => wezManifest().catch(() => {}), 5000);
      return () => clearTimeout(t);
    }
    wezManifest().then((mm) => {
      if (!zyje) return;
      mRef.current = mm;
      setM(mm);
      wczytaj();
    }, (e) => zyje && setBlad(e));
    return () => { zyje = false; };
  }, [agent, proba]);

  // odświeżanie źródeł co `odswiez_s` (karta widoczna) i po skończonej turze agenta (np. wpisał posiłek z rozmowy)
  useEffect(() => {
    if (!m) return undefined;
    const czasy = Object.entries(m.zrodla).filter(([, z]) => z.odswiez_s > 0)
      .map(([id, z]) => setInterval(() => { if (document.visibilityState !== "hidden") wczytaj([id]); }, z.odswiez_s * 1000));
    return () => czasy.forEach(clearInterval);
  }, [m]);
  useEffect(() => {
    if (!klucz) return undefined;
    return Strumien.naZdarzenie("rozmowca.stan", (d) => { if (d.klucz === klucz && (d.stan === "wolny" || d.stan === "w_tle")) wczytaj(null, { poAkcji: true }); });
  }, [klucz, wczytaj]);
  useEffect(() => {
    if (!przyrost) return undefined;
    const t = setTimeout(() => setPrzyrost(null), 2600);
    return () => clearTimeout(t);
  }, [przyrost]);

  const doRozmowy = useCallback(async (tekst, obrazy) => {
    const cel = await aplDoRozmowy({ rozmowcy: sklep.stan().rozmowcy, agent, tekst, obrazy, wyslij: akcje.wyslij });
    if (!cel) return false;
    if (cel.watek) {
      Komunikaty.pokaz(T("apl.wyslane"), { etykieta: T("apl.otworz_rozmowe"),
        akcja: () => Trasa.idz(cel.klucz ? { widok: "rozmowca", rozmowca: cel.klucz } : { widok: "watek", watek: cel.watek }) });
    }
    return true;
  }, [agent]);

  const dzisIso = (() => { const d = new Date(); return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`; })();
  const ctx = useMemo(() => ({
    agent, m, dane, bledy, wczytaj, doRozmowy, optymistycznie, koniecZapisu, jednostka: (m && m.przyrost && m.przyrost.jednostka) || "XP",
    // rekord z ostatnich 3 dni dostaje znacznik „nowy”
    swieze: (iso) => !!iso && (Date.parse(`${dzisIso}T12:00:00`) - Date.parse(`${iso}T12:00:00`)) / 864e5 < 3,
  }), [agent, m, dane, bledy, wczytaj, doRozmowy, optymistycznie, koniecZapisu, dzisIso]);

  const nazwa = m ? aplTekst(m, "nazwa") : nazwaAgenta(agent);
  const doRozmowcy = klucz ? Trasa.zbuduj({ widok: "rozmowca", rozmowca: klucz }) : Trasa.zbuduj({ widok: "nowa", agent });
  const naglowek = html`<${NaglowekWidoku} tytul=${html`<span class="j-apl-tytul">${m && html`<span class="j-apl-tytul-i" aria-hidden="true">${m.ikona}</span>`}${nazwa}</span>`}
      opis=${m ? aplTekst(m, "opis") : ""}>
    <${Przycisk} rodzaj="cichy" ikona="repeat" etykieta=${T("apl.odswiez")} disabled=${!m || laduje} onClick=${() => wczytaj()}/>
    <a class="j-apl-do-rozmowy" href=${doRozmowcy}><${Ikona} n="msg" r=${16}/><span>${T("apl.rozmowa")}</span></a>
  </${NaglowekWidoku}>`;
  if (blad && !wRozmowieFn(watekId)) {
    return html`${naglowek}<${Pusto} ikona="alert" tytul=${blad.status === 404 ? blad.tekst() : T("apl.blad")}>
      ${blad.status !== 404 && html`<button type="button" class="j-link" onClick=${() => { setBlad(null); setProba((p) => p + 1); }}>${T("ui.ponow")}</button>`}</${Pusto}>`;
  }
  const wRozmowie = wRozmowieFn(watekId);
  if (wRozmowie && (blad || !m || m.strona)) return html`<${Watek} key=${watekId} id=${watekId || undefined} rozmowca=${kluczRozmowcy}/>`;
  if (!m) return html`${naglowek}<p class="j-pasek-pusto" role="status"><${Spinner}/> ${T("apl.laduje")}</p>`;
  if (m.strona) return html`<${AplStrona} agent=${agent} m=${m}/>`;
  const widok = m.widoki.find((w) => w.id === zakladka) || m.widoki[0];
  const zakonczSwieto = () => {
    const z = swieta[0];
    // po ostatnim z kolejki widziane są wszystkie bieżące (ponad 5 naraz nie wyskoczą później w trakcie pracy)
    const lista = swieta.length === 1 ? aplWez(daneRef.current, m.swieta) : null;
    const reszta = Array.isArray(lista) ? lista.map((x) => x && x.klucz).filter(Boolean) : [];
    if (z) Pamiec.daj(APL_WIDZIANE(agent), [...new Set([...Pamiec.wez(APL_WIDZIANE(agent), []), z.klucz, ...reszta])].slice(-300));
    setSwieta((q) => q.slice(1));
  };
  const styl = { "--apl": m.akcent || "var(--j-uwaga)", "--apl-2": m.akcent_2 || m.akcent || "var(--j-uwaga)" };
  // wszystkie akcje z sekcji „akcje” (kolejność z manifestu): przycisk „+” pokazuje je w każdym widoku bez nich
  const szybkie = [...new Set(m.widoki.flatMap((w) => w.sekcje.filter((s) => s.typ === "akcje").flatMap((s) => s.akcje || [])))];
  const zAkcjami = widok.sekcje.some((s) => s.typ === "akcje");
  const plus = przyrost && html`<span class="j-apl-przyrost" key=${przyrost.id} role="status">${przyrost.ikona && html`<span aria-hidden="true">${przyrost.ikona}</span>`}
    ${przyrost.n > 0 ? `+${aplLiczba(przyrost.n)} ${ctx.jednostka}` : T("apl.zapisane")}</span>`;
  const naglowekSekcje = () => m.naglowek.map((s, i) => {
    const K = APL_KOMPONENTY[s.typ];
    const d = aplWez(dane, s.dane);
    return K && d !== undefined ? html`<div key=${i} class=${`j-apl-boh-${s.typ}`}><${K} d=${d} ctx=${ctx} kompakt=${true}/></div>` : null;
  });
  if (wRozmowie) {
    const sekcje = (m.uklad || m.widoki.flatMap((w) => w.sekcje)).filter((s) => s.typ !== "akcje");
    const panelGry = html`<div class="j-aplr-gra" aria-label=${aplTekst(m, "nazwa")} role="region">
      ${sekcje.map((s, i) => html`<${AplSekcja} key=${i} s=${s} ctx=${ctx} i=${i}/>`)}</div>`;
    const ids = (m.szybkie || szybkie).filter((id) => m.akcje[id]);
    // telefon: dotknięcie paska stanu przewija oś do panelu gry (jak dotknięcie paska u góry ekranu w iOS)
    const doGory = () => {
      const s = korzen.current && korzen.current.querySelector(".j-watek-s");
      // daleko (długa rozmowa) od razu, blisko płynnie: wielosekundowy przejazd przez historię męczy wzrok
      if (s) s.scrollTo({ top: 0, behavior: s.scrollTop > 3 * s.clientHeight ? "auto" : Ruch.zachowanie() });
    };
    return html`<div class="j-aplr" style=${styl} aria-busy=${laduje ? "true" : "false"} ref=${korzen}>
      ${(m.naglowek || []).length > 0 && html`<div class="j-apl-bohater is-zwiniety j-aplr-stan">
        ${telefon ? html`<button type="button" class="j-aplr-stan-b" aria-label=${T("apl.do_postepu")} onClick=${doGory}>${naglowekSekcje()}</button>`
          : naglowekSekcje()}
        ${plus}</div>`}
      <div class="j-aplr-t">
        <${Watek} key=${watekId} id=${watekId || undefined} rozmowca=${kluczRozmowcy} przed=${telefon ? panelGry : null} karta=${karta}
          nadKompozytorem=${ids.length > 0 && html`<${AplSzybkie} ids=${ids} ctx=${ctx} watekId=${watekId}/>`}/>
        ${!telefon && html`<aside class="j-aplr-bok">${panelGry}</aside>`}
      </div>
    </div>
    ${swieta.length > 0 && html`<${AplSwieto} lista=${swieta} onDalej=${zakonczSwieto} styl=${styl}/>`}`;
  }
  return html`${naglowek}
    <div class="j-apl" style=${styl} aria-busy=${laduje ? "true" : "false"} onScroll=${(e) => {
      const t = e.currentTarget.scrollTop;                 // z zapasem między progami: zwinięcie nie drga przy granicy
      if (t > 120 && !przewiniete) setPrzewiniete(true); else if (t < 24 && przewiniete) setPrzewiniete(false);
    }}>
      ${(m.naglowek || []).length > 0 && html`<div class=${cx("j-apl-bohater", (widok.id !== m.widoki[0].id || przewiniete) && "is-zwiniety")}>
        ${naglowekSekcje()}${plus}
      </div>`}
      <nav class="j-apl-zakladki" role="tablist" aria-label=${T("apl.widoki")}
          ref=${(el) => { const a = el && el.querySelector(".is-aktywna"); if (a && el.scrollWidth > el.clientWidth) el.scrollLeft = a.offsetLeft - (el.clientWidth - a.offsetWidth) / 2; }}>${m.widoki.map((w) => html`<button type="button" key=${w.id}
          role="tab" aria-selected=${w.id === widok.id ? "true" : "false"} class=${cx(w.id === widok.id && "is-aktywna")}
          onClick=${() => Trasa.idz({ widok: "app", agent, zakladka: w.id }, { zastap: true })}>
        ${w.ikona && html`<span aria-hidden="true">${w.ikona}</span>`}<span>${aplTekst(w, "tytul")}</span></button>`)}</nav>
      <div class="j-apl-siatka" role="tabpanel" key=${widok.id} aria-label=${aplTekst(widok, "tytul")}>
        ${widok.sekcje.map((s, i) => html`<${AplSekcja} key=${i} s=${s} ctx=${ctx} i=${i}/>`)}
      </div>
    </div>
    ${szybkie.length > 0 && !zAkcjami && !szybki && html`<button type="button" class="j-apl-fab" style=${styl} aria-label=${T("apl.szybki")}
      onClick=${() => setSzybki(true)}><span aria-hidden="true">+</span></button>`}
    ${szybki && html`<div class="j-apl-arkusz" style=${styl} role="dialog" aria-label=${T("apl.szybki")}
        onKeyDown=${(e) => { if (e.key === "Escape") { e.stopPropagation(); setSzybki(false); } }}>
      <div class="j-apl-arkusz-g"><span>${T("apl.szybki")}</span>
        <${Przycisk} rodzaj="cichy" ikona="x" etykieta=${T("ui.zamknij")} onClick=${() => setSzybki(false)}/></div>
      <${AplAkcje} s=${{ akcje: szybkie }} ctx=${ctx}/></div>`}
    ${swieta.length > 0 && html`<${AplSwieto} lista=${swieta} onDalej=${zakonczSwieto} styl=${styl}/>`}`;
}

Zasoby.daj({ AplikacjaAgenta, AplGniazdo });
