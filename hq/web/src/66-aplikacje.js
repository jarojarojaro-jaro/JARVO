// Aplikacje agentów (#/app/<agent>, docs/HQ.md „Aplikacje agentów”): widok z manifestu `app/app.json` profilu agenta
// (hq/plugin/aplikacje_agentow.py). Manifest nie niesie kodu: wybiera gotowe komponenty (APL_KOMPONENTY) i mówi, które
// pole danych źródła każdy dostaje; dane to JSON zadeklarowanego polecenia profilu (GET /aplikacje/<agent>/dane/<źródło>).
// Akcja „rozmowa” wysyła tekst (i zdjęcie) jako wiadomość właściciela do rozmowy z agentem tą samą drogą co pole
// „Wiadomość” (akcje.wyslij), akcja „polecenie” prosi panel o zadeklarowany zapis (POST …/akcje/<id>) i odświeża dane.
// Wszystko rysuje React z danych (bez wstawiania HTML, bez kodu z profilu). Pakiet „aplikacje” wczytuje się po wejściu.

Object.assign(SLOWNIK.pl, {
  "apl.rozmowa": "Rozmowa", "apl.odswiez": "Odśwież", "apl.blad": "Nie udało się wczytać aplikacji.", "apl.laduje": "Wczytuję aplikację…",
  "apl.szybki": "Szybki wpis", "apl.z_limitu": "z {n} (limit dnia)",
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
});
Object.assign(SLOWNIK.en, {
  "apl.rozmowa": "Chat", "apl.odswiez": "Refresh", "apl.blad": "Could not load the app.", "apl.laduje": "Loading the app…",
  "apl.szybki": "Quick log", "apl.z_limitu": "of {n} (daily limit)",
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
});

// ------------------------------------------------------------------------------------------------ czyste pomocniki
// (testy node: tests/js/hq_front.test.cjs)

// klient tras aplikacji (aplikacje_agentow.py): manifest bez poleceń, dane źródła, akcja „polecenie”
const aplApi = {
  manifest: (agent) => zadanie("GET", `/aplikacje/${kodujUrl(agent)}`),
  dane: (agent, zrodlo) => zadanie("GET", `/aplikacje/${kodujUrl(agent)}/dane/${kodujUrl(zrodlo)}`),
  akcja: (agent, akcja, tekst) => zadanie("POST", `/aplikacje/${kodujUrl(agent)}/akcje/${kodujUrl(akcja)}`, tekst == null ? {} : { tekst }),
};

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

// wynik zapisu z polecenia (konwencja: {wpisy: [...], nierozpoznane: [...]}); inny kształt = jeden zapis bez uwag
function aplWynik(w) {
  if (!w || typeof w !== "object" || !Array.isArray(w.wpisy)) return { n: 1, nierozpoznane: [], nic: false };
  const nier = (Array.isArray(w.nierozpoznane) ? w.nierozpoznane : []).map(String).filter(Boolean);
  return { n: w.wpisy.length, nierozpoznane: nier, nic: !w.wpisy.length };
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
      <p class="j-apl-xp"><b>${aplLiczba(d.xp)}</b><span> / ${aplLiczba(d.xp_do)} XP</span>
        ${!maks && html`<em>${T("apl.do_poziomu", { p: d.poziom + 1, xp: `${aplLiczba(d.do_nastepnego != null ? d.do_nastepnego : d.xp_do - d.xp)} XP` })}</em>`}</p>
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
    <ul>${d.map((x) => html`<li key=${x.id}><button type="button" class=${cx("j-apl-odz", `is-t${x.tier || 0}`)}
        aria-label=${`${x.nazwa}, ${x.tier ? x.tier_nazwa : T("apl.zablokowana")}`} onClick=${() => setOtwarta(x.id)}>
      <span class="j-apl-odz-i" aria-hidden="true">${x.ikona}${!x.tier && html`<i class="j-apl-odz-klodka">🔒</i>`}</span>
      <span class="j-apl-odz-n">${x.nazwa}</span>
      <span class="j-apl-odz-tiery" aria-hidden="true">${(x.tiery || []).map((t, i) => html`<i key=${i} class=${cx(i < x.tier && "is-jest")}></i>`)}</span>
      ${x.nastepny_prog != null && html`<${AplPasek} procent=${x.procent}/>`}
    </button></li>`)}</ul>
    ${o && html`<${Okno} tytul=${o.nazwa} klasa="j-apl-okno" onZamknij=${() => setOtwarta(null)}>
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
    </${Okno}>`}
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
    try {
      if (a.rodzaj === "rozmowa") { await doRozmowy(aplWiadomosc(a, tekst), obraz ? [obraz] : []); return; }
      const r = await aplApi.akcja(ctx.agent, id, a.pole || a.szablon ? tekst : null);
      const w = aplWynik(r && r.wynik);
      ctx.wczytaj(r && r.odswiez, { poAkcji: true });
      if (w.nic || w.nierozpoznane.length) {
        setInfo({ tekst: w.nic ? T("apl.nic") : `${T("apl.zapisano", { n: w.n })} ${T("apl.nierozpoznane", { tekst: w.nierozpoznane.join(", ") })}`,
          zapas: a.zapas === "rozmowa" ? (w.nic ? tekst : w.nierozpoznane.join(", ")) : null, blad: w.nic });
        return;
      }
      Komunikaty.pokaz(T("apl.zapisano", { n: w.n }));
      setTekst(stale ? "" : a.szablon || "");
      setInfo(null);
      if (onKoniec) onKoniec();
    } catch (err) {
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

const APL_WIDZIANE = (agent) => `jarvo.apl.swieta.${agent}`;

function AplikacjaAgenta({ agent, zakladka }) {
  const [m, setM] = useState(null);
  const [blad, setBlad] = useState(null);
  const [proba, setProba] = useState(0);
  const [dane, setDane] = useState({});
  const [bledy, setBledy] = useState({});
  const [laduje, setLaduje] = useState(false);
  const [przyrost, setPrzyrost] = useState(null);     // {n, id}: „+25 XP” nad postacią po zapisie
  const [swieta, setSwieta] = useState([]);
  const [szybki, setSzybki] = useState(false);      // szybki wpis pod kciukiem (przycisk „+” z każdego widoku)
  const [przewiniete, setPrzewiniete] = useState(false);   // telefon: pas bohatera zwinięty po przewinięciu
  const mRef = useRef(null), daneRef = useRef({});
  const rozmowca = useSklep((s) => s.rozmowcy.find((r) => r.cel === agent) || null);
  const klucz = rozmowca && rozmowca.klucz;

  const wczytaj = useCallback(async (zrodla, { poAkcji = false } = {}) => {
    const mm = mRef.current;
    if (!mm) return;
    const ids = (zrodla && zrodla.length ? zrodla : Object.keys(mm.zrodla)).filter((z) => mm.zrodla[z]);
    setLaduje(true);
    const przed = mm.przyrost ? aplWez(daneRef.current, mm.przyrost.dane) : undefined;
    const wyniki = await Promise.all(ids.map((z) => aplApi.dane(agent, z).then((r) => [z, r.dane, null], (e) => [z, undefined, e])));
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

  useEffect(() => {
    let zyje = true;
    aplApi.manifest(agent).then((r) => {
      if (!zyje) return;
      mRef.current = r.manifest;
      setM(r.manifest);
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
    return Strumien.naZdarzenie("rozmowca.stan", (d) => { if (d.klucz === klucz && d.stan === "wolny") wczytaj(null, { poAkcji: true }); });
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
    agent, m, dane, bledy, wczytaj, doRozmowy, jednostka: (m && m.przyrost && m.przyrost.jednostka) || "XP",
    // rekord z ostatnich 3 dni dostaje znacznik „nowy”
    swieze: (iso) => !!iso && (Date.parse(`${dzisIso}T12:00:00`) - Date.parse(`${iso}T12:00:00`)) / 864e5 < 3,
  }), [agent, m, dane, bledy, wczytaj, doRozmowy, dzisIso]);

  const nazwa = m ? aplTekst(m, "nazwa") : nazwaAgenta(agent);
  const doRozmowcy = klucz ? Trasa.zbuduj({ widok: "rozmowca", rozmowca: klucz }) : Trasa.zbuduj({ widok: "nowa", agent });
  const naglowek = html`<${NaglowekWidoku} tytul=${html`<span class="j-apl-tytul">${m && html`<span class="j-apl-tytul-i" aria-hidden="true">${m.ikona}</span>`}${nazwa}</span>`}
      opis=${m ? aplTekst(m, "opis") : ""}>
    <${Przycisk} rodzaj="cichy" ikona="repeat" etykieta=${T("apl.odswiez")} disabled=${!m || laduje} onClick=${() => wczytaj()}/>
    <a class="j-apl-do-rozmowy" href=${doRozmowcy}><${Ikona} n="msg" r=${16}/><span>${T("apl.rozmowa")}</span></a>
  </${NaglowekWidoku}>`;
  if (blad) {
    return html`${naglowek}<${Pusto} ikona="alert" tytul=${blad.status === 404 ? blad.tekst() : T("apl.blad")}>
      ${blad.status !== 404 && html`<button type="button" class="j-link" onClick=${() => { setBlad(null); setProba((p) => p + 1); }}>${T("ui.ponow")}</button>`}</${Pusto}>`;
  }
  if (!m) return html`${naglowek}<p class="j-pasek-pusto" role="status"><${Spinner}/> ${T("apl.laduje")}</p>`;
  const widok = m.widoki.find((w) => w.id === zakladka) || m.widoki[0];
  const zakonczSwieto = () => {
    const z = swieta[0];
    if (z) Pamiec.daj(APL_WIDZIANE(agent), [...Pamiec.wez(APL_WIDZIANE(agent), []), z.klucz].slice(-300));
    setSwieta((q) => q.slice(1));
  };
  const styl = { "--apl": m.akcent || "var(--j-uwaga)", "--apl-2": m.akcent_2 || m.akcent || "var(--j-uwaga)" };
  // wszystkie akcje z sekcji „akcje” (kolejność z manifestu): przycisk „+” pokazuje je w każdym widoku bez nich
  const szybkie = [...new Set(m.widoki.flatMap((w) => w.sekcje.filter((s) => s.typ === "akcje").flatMap((s) => s.akcje || [])))];
  const zAkcjami = widok.sekcje.some((s) => s.typ === "akcje");
  return html`${naglowek}
    <div class="j-apl" style=${styl} aria-busy=${laduje ? "true" : "false"} onScroll=${(e) => {
      const t = e.currentTarget.scrollTop;                 // z zapasem między progami: zwinięcie nie drga przy granicy
      if (t > 120 && !przewiniete) setPrzewiniete(true); else if (t < 24 && przewiniete) setPrzewiniete(false);
    }}>
      ${(m.naglowek || []).length > 0 && html`<div class=${cx("j-apl-bohater", (widok.id !== m.widoki[0].id || przewiniete) && "is-zwiniety")}>
        ${m.naglowek.map((s, i) => {
          const K = APL_KOMPONENTY[s.typ];
          const d = aplWez(dane, s.dane);
          return K && d !== undefined ? html`<div key=${i} class=${`j-apl-boh-${s.typ}`}><${K} d=${d} ctx=${ctx} kompakt=${true}/></div>` : null;
        })}
        ${przyrost && html`<span class="j-apl-przyrost" key=${przyrost.id} role="status">+${aplLiczba(przyrost.n)} ${ctx.jednostka}</span>`}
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

Zasoby.daj({ AplikacjaAgenta });
