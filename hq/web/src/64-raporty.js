// Aktualizacje (docs/HQ.md „Aktualizacje”), najpierw pod telefon. Dwa poziomy:
// - Przegląd dnia (#/aktualizacje, domyślny; 7.12 właściciel: „nie wiadomo na co wpierw zwrócić uwagę, ma być po
//   kolei”): karty dzisiejszego dnia jedna naraz, z paskiem postępu „2 z 6”. Karta = agent (raporty jego rutyn z dnia
//   scalone, poranny brief na wierzchu swojej karty, reszta od najnowszego); kolejność kart z zaplecza (raporty.py
//   karty_dnia): poranny brief, decyzje i pytania agentów, problemy, raporty. „Odpowiedz” otwiera pole odpowiedzi pod
//   kartą (wysyłka do rozmowy z rozmówcą profilu z cytatem raportu, karta idzie jako gotowa), „Pomiń” i „Gotowe”
//   oznaczają raporty karty na serwerze (POST /raporty/przeglad, telefon i komputer widzą to samo; toast „Cofnij”).
//   Po ostatniej: „Na dziś wszystko”. Rutyny kontrolne bez problemu i pytania (patrol, świeżość wiedzy, nowe wersje)
//   stoją w zwiniętym „Stan systemu” na dole. Licznik przy „Aktualizacje” w pasku = karty do przejrzenia.
// - Historia (#/aktualizacje/historia[/<dzień>][/<rodzaj>]): raporty rutyn dzień po dniu. Góra dnia: rodzaje rutyn
//   w jednym rzędzie przewijanym w bok (filtr) i trzy liczniki („Czeka na Ciebie”, „Problemy”, „Raporty”; dotknięcie
//   filtruje dzień po stanie). Raport pokazuje streszczenie z zaplecza (sedno, punkty, stan, decyzje, pytania):
//   zwinięty to kolor i nazwa rutyny, godzina, znaczek stanu, sedno dużym tekstem, punkty „etykieta: wartość”, a przy
//   stanie „decyzja” pytania do odpowiedzi; „Całość” rozwija pełną treść w miejscu. Kilka raportów tej samej rutyny
//   w dniu: widać najnowszy, reszta pod „+N wcześniejszych”; raporty z decyzją i problemem idą na górę dnia. Szeroko
//   (≥ 1024 px): lista zwiniętych raportów po lewej, pełna treść wybranego po prawej. Kalendarz miesiąca pod
//   przyciskiem z datą; ‹ › i strzałki ←/→ skaczą po dniach z raportami (serwer podaje sąsiednie), bez dnia w adresie
//   widok otwiera ostatni dzień z raportami. „Odpowiedz” otwiera rozmowę z rozmówcą profilu rutyny (Jarvo: temat
//   JARVO) z cytatem raportu w polu wiadomości. Dzień obejrzany bez filtra przesuwa znacznik przeczytanych (flaga
//   „nowy”). Nowy raport (zdarzenie `raporty.nowe`) i oznaczenie karty (`raporty.licznik` z `przeglad`) odświeżają widok.
// Dane: GET /raporty, /raporty/kalendarz, /raporty/przeglad. Pakiet `raporty` (ten plik) ładuje się dopiero po wejściu
// w widok; style w bloku „@@pakiet raporty” style.css.

// Teksty widoku w obu językach idą z pakietem (28.11: poza rdzeniem, budżet gzip); w rdzeniu (04-i18n.js) zostaje nazwa
// w pasku („rap.tytul”), licznik kart („rap.do_przejrzenia”) i znacznik rutyny na osi rozmowy („rap.rutyna”)
Object.assign(SLOWNIK.pl, {
  "rap.filtr": "Rodzaj raportu", "rap.wszystkie": "Wszystkie", "rap.nowy": "nowy", "rap.blad": "rutyna się nie udała",
  "rap.odpowiedz": "Odpowiedz", "rap.odpowiedz_tip": "Otwiera rozmowę z: {kto}, z cytatem tego raportu w polu wiadomości",
  "rap.calosc": "Całość", "rap.zwin": "Zwiń",
  "rap.pusto": "Jeszcze nie ma raportów. Pierwszy przyjdzie z najbliższą rutyną.",
  "rap.dzien_pusto": "Tego dnia nie było raportów.", "rap.dzien_pusto_rodzaj": "Tego dnia nie było raportów tego rodzaju.",
  "rap.najnowsze": "Najnowsze", "rap.najnowsze_tip": "Ostatni dzień z raportami",
  "rap.poprzedni": "Poprzedni dzień z raportami (←)", "rap.nastepny": "Następny dzień z raportami (→)",
  "rap.kalendarz": "Kalendarz",
  "rap.w_dniu": { one: "{n} raport", few: "{n} raporty", many: "{n} raportów", other: "{n} raportu" },
  "rap.cytat": "Odpowiadam na",
  "rap.liczniki": "Stan dnia", "rap.czeka": "Czeka na Ciebie", "rap.problemy": "Problemy", "rap.raporty": "Raporty",
  "rap.stan_problem": "Problem", "rap.stan_ok": "OK", "rap.pytania": "Pytania do odpowiedzi",
  "rap.decyzje": { one: "{n} decyzja", few: "{n} decyzje", many: "{n} decyzji", other: "{n} decyzji" },
  "rap.wczesniejsze": { one: "+{n} wcześniejszy", few: "+{n} wcześniejsze", many: "+{n} wcześniejszych", other: "+{n} wcześniejszego" },
  "rap.wczesniejsze_zwin": "Zwiń wcześniejsze", "rap.filtr_pusto": "Tego dnia nic w tym stanie.",
  "rap.nowe": { one: "{n} nowy raport", few: "{n} nowe raporty", many: "{n} nowych raportów", other: "{n} nowego raportu" },
  "rap.przeglad": "Przegląd dnia", "rap.historia": "Historia", "rap.historia_tip": "Raporty dzień po dniu, z kalendarzem",
  "rap.postep": "{i} z {n}", "rap.postep_tip": "Karta {i} z {n} na dziś",
  "rap.pomin": "Pomiń", "rap.gotowe": "Gotowe", "rap.cofnij": "Cofnij",
  "rap.pominieta": "Pominięte, karta jest w Historii.", "rap.zrobiona": "Gotowe.",
  "rap.odp_pole": "Twoja odpowiedź do: {kto}", "rap.odp_wyslij": "Wyślij", "rap.odp_anuluj": "Anuluj",
  "rap.odp_skrot": "Ctrl+Enter wysyła", "rap.wyslano": "Wysłano do: {kto}", "rap.otworz": "Otwórz rozmowę",
  "rap.odp_blad": "Nie udało się wysłać odpowiedzi. Tekst został w polu.",
  "rap.koniec": "Na dziś wszystko", "rap.koniec_opis": { one: "Przejrzana {n} karta.", few: "Przejrzane {n} karty.", many: "Przejrzanych {n} kart.", other: "Przejrzane {n} karty." },
  "rap.dzis_pusto": "Dziś jeszcze nie ma raportów. Pierwszy przyjdzie z najbliższą rutyną.",
  "rap.do_historii": "Zobacz Historię",
  "rap.system": "Stan systemu", "rap.system_opis": { one: "{n} kontrola bez uwag", few: "{n} kontrole bez uwag", many: "{n} kontroli bez uwag", other: "{n} kontroli bez uwag" },
  "rap.w_karcie": { one: "{n} raport", few: "{n} raporty", many: "{n} raportów", other: "{n} raportu" },
});
Object.assign(SLOWNIK.en, {
  "rap.filtr": "Report type", "rap.wszystkie": "All", "rap.nowy": "new", "rap.blad": "routine failed",
  "rap.odpowiedz": "Reply", "rap.odpowiedz_tip": "Opens the conversation with {kto}, with this report quoted in the message box",
  "rap.calosc": "Full report", "rap.zwin": "Collapse",
  "rap.pusto": "No reports yet. The first one arrives with the next routine.",
  "rap.dzien_pusto": "No reports on this day.", "rap.dzien_pusto_rodzaj": "No reports of this type on this day.",
  "rap.najnowsze": "Latest", "rap.najnowsze_tip": "Last day with reports",
  "rap.poprzedni": "Previous day with reports (←)", "rap.nastepny": "Next day with reports (→)",
  "rap.kalendarz": "Calendar",
  "rap.w_dniu": { one: "{n} report", other: "{n} reports" },
  "rap.cytat": "Replying to",
  "rap.liczniki": "Day status", "rap.czeka": "Waiting for you", "rap.problemy": "Problems", "rap.raporty": "Reports",
  "rap.stan_problem": "Problem", "rap.stan_ok": "OK", "rap.pytania": "Questions to answer",
  "rap.decyzje": { one: "{n} decision", other: "{n} decisions" },
  "rap.wczesniejsze": { one: "+{n} earlier", other: "+{n} earlier" },
  "rap.wczesniejsze_zwin": "Hide earlier", "rap.filtr_pusto": "Nothing in this state on this day.",
  "rap.nowe": { one: "{n} new report", other: "{n} new reports" },
  "rap.przeglad": "Daily review", "rap.historia": "History", "rap.historia_tip": "Reports day by day, with a calendar",
  "rap.postep": "{i} of {n}", "rap.postep_tip": "Card {i} of {n} today",
  "rap.pomin": "Skip", "rap.gotowe": "Done", "rap.cofnij": "Undo",
  "rap.pominieta": "Skipped, the card is in History.", "rap.zrobiona": "Done.",
  "rap.odp_pole": "Your reply to {kto}", "rap.odp_wyslij": "Send", "rap.odp_anuluj": "Cancel",
  "rap.odp_skrot": "Ctrl+Enter sends", "rap.wyslano": "Sent to {kto}", "rap.otworz": "Open conversation",
  "rap.odp_blad": "The reply was not sent. The text stays in the box.",
  "rap.koniec": "All done for today", "rap.koniec_opis": { one: "{n} card reviewed.", other: "{n} cards reviewed." },
  "rap.dzis_pusto": "No reports today yet. The first one arrives with the next routine.",
  "rap.do_historii": "Open History",
  "rap.system": "System status", "rap.system_opis": { one: "{n} check, nothing to do", other: "{n} checks, nothing to do" },
  "rap.w_karcie": { one: "{n} report", other: "{n} reports" },
});

const DZIEN_MAKS = 100;                 // raportów jednego dnia na jedną odpowiedź (rutyny dają kilka dziennie)
// poranny brief to główny raport dnia: pierwszy na liście dnia (po decyzjach i problemach) i w filtrach
const RODZAJ_GLOWNY = "jarvo-daily-brief";
const briefNajpierw = (lista, klucz) => lista.slice().sort((a, b) => (klucz(b) === RODZAJ_GLOWNY) - (klucz(a) === RODZAJ_GLOWNY));

// ------------------------------------------------------------------------------------------------- daty (czyste)
const dwa = (n) => String(n).padStart(2, "0");
// dzień kalendarzowy w strefie przeglądarki: "RRRR-MM-DD"
function kluczDnia(ts) {
  const d = new Date(ts * 1000);
  return `${d.getFullYear()}-${dwa(d.getMonth() + 1)}-${dwa(d.getDate())}`;
}
// granice dnia w sekundach: {od: północ, przed: następna północ} (zmiana czasu: Date liczy sam)
function granicyDnia(klucz) {
  const [r, m, d] = klucz.split("-").map(Number);
  return { od: new Date(r, m - 1, d).getTime() / 1000, przed: new Date(r, m - 1, d + 1).getTime() / 1000 };
}
// siatka miesiąca od poniedziałku: pełne tygodnie, dni sąsiednich miesięcy z wMiesiacu = false
function siatkaMiesiaca(rok, miesiac) {
  const pierwszy = new Date(rok, miesiac, 1);
  const przesuniecie = (pierwszy.getDay() + 6) % 7;
  const dniWMiesiacu = new Date(rok, miesiac + 1, 0).getDate();
  const tygodnie = Math.ceil((przesuniecie + dniWMiesiacu) / 7);
  const komorki = [];
  for (let i = 0; i < tygodnie * 7; i++) {
    const d = new Date(rok, miesiac, 1 - przesuniecie + i);
    komorki.push({ klucz: `${d.getFullYear()}-${dwa(d.getMonth() + 1)}-${dwa(d.getDate())}`, dzien: d.getDate(), wMiesiacu: d.getMonth() === miesiac });
  }
  return komorki;
}
// wpisy kalendarza [{ts, rodzaj, nowy, blad}] → {klucz dnia: {liczba, nowe, blad, rodzaje: [rodzaj…] bez powtórzeń}}
function dniKalendarza(wpisy) {
  const dni = {};
  for (const w of wpisy || []) {
    const k = kluczDnia(w.ts);
    const d = dni[k] || (dni[k] = { liczba: 0, nowe: 0, blad: false, rodzaje: [] });
    d.liczba += 1;
    if (w.nowy) d.nowe += 1;
    if (w.blad) d.blad = true;
    if (!d.rodzaje.includes(w.rodzaj)) d.rodzaje.push(w.rodzaj);
  }
  return dni;
}
// kolory rodzajów (--j-barwa-N) w stałej kolejności wyraźnie różnych barw: rodzaje po id alfabetycznie, więc ten sam
// rodzaj ma ten sam kolor w kalendarzu, filtrze i raporcie, a kilka rodzajów nigdy nie dostaje dwóch zieleni
const BARWY_RODZAJOW = [5, 1, 3, 7, 2, 4, 6, 8, 9];
function koloryRodzajow(rodzaje) {
  const mapa = {};
  [...new Set(rodzaje || [])].sort().forEach((r, i) => { mapa[r] = `var(--j-barwa-${BARWY_RODZAJOW[i % BARWY_RODZAJOW.length]})`; });
  return mapa;
}
const DNI_TYGODNIA = { pl: ["pn", "wt", "śr", "cz", "pt", "so", "nd"], en: ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"] };
// tekst do pola wiadomości po „Odpowiedz”: rodzaj, numer briefu (po nim rutyna rozpoznaje odpowiedź) i czas, bez
// treści raportu (24.11 właściciel: „bez tego dzień dobry, stan floty, nieestetyczne”)
function cytatRaportu(r, teraz = Date.now() / 1000) {
  const numer = (String(r.tekst || "").match(/\b[BT]-\d{4}-(?:\d{2}-\d{2}|W\d{2})\b/) || [])[0];
  const kiedy = kluczDnia(r.ts) === kluczDnia(teraz) ? Czas.godzina(r.ts) : `${Czas.data(r.ts)}, ${Czas.godzina(r.ts)}`;
  return `> ${T("rap.cytat")} „${r.nazwa}”${numer ? ` ${numer}` : ""} (${kiedy})\n\n`;
}

// nagłówek dnia: Dziś / Wczoraj, dalej dzień tygodnia z datą (rok tylko poza bieżącym). Wynik zapamiętany na język,
// dzień i dzisiejszą datę, formaty Intl raz na opcje: kalendarz woła to dwa razy na komórkę przy każdym renderze, a
// toLocaleDateString buduje formatter od nowa (28.11 profil osi floty na telefonie: 95 ms na zdarzenie `flota.os`)
const DNI_NAZWY = new Map(), DNI_FORMATY = new Map();
const formatDnia = (loc, o) => {
  const k = `${loc}|${JSON.stringify(o)}`;
  let f = DNI_FORMATY.get(k);
  if (!f) DNI_FORMATY.set(k, (f = new Intl.DateTimeFormat(loc, o)));
  return f;
};
function nazwaDnia(klucz, teraz = Date.now() / 1000) {
  const loc = isPL() ? "pl-PL" : "en-GB", pamiec = `${loc}|${klucz}|${kluczDnia(teraz)}`;
  const byla = DNI_NAZWY.get(pamiec);
  if (byla) return byla;
  const { od } = granicyDnia(klucz);
  const g = Czas.grupa(od + 3600, teraz);
  const d = new Date(od * 1000);
  const rok = d.getFullYear() !== new Date(teraz * 1000).getFullYear() ? { year: "numeric" } : {};
  const duza = (s) => s.charAt(0).toUpperCase() + s.slice(1);
  // inny dzień też w dwóch liniach jak „Dziś”: dzień tygodnia nad datą (jedna wysokość i szerokość w nawigacji)
  const wynik = g === "dzis" || g === "wczoraj"
    ? { glowna: T(`grupa.${g}`), pod: formatDnia(loc, { weekday: "long", day: "numeric", month: "long", ...rok }).format(d) }
    : { glowna: duza(formatDnia(loc, { weekday: "long" }).format(d)), pod: formatDnia(loc, { day: "numeric", month: "long", ...rok }).format(d) };
  if (DNI_NAZWY.size > 500) DNI_NAZWY.clear();
  DNI_NAZWY.set(pamiec, wynik);
  return wynik;
}

// Układ raportu w motywie TARS (tylko wygląd, treść ta sama): linia „Etykieta: treść” (krótka etykieta na początku
// linii, np. „Gotowe od wczoraj:”, „W toku:”) staje się osobnym akapitem z etykietą pogrubioną (style robią z niej
// kolumnę sekcji), sama etykieta („Czeka na Ciebie (5 decyzji):”) małym nagłówkiem nad listą, a w punktach listy
// numerowanej (decyzje) pytanie do pierwszego „?” (albo „:”) jest pogrubione i „Rekomenduję …” wyróżnione. Bloki kodu
// i punkty z własnym pogrubieniem zostają bez zmian.
const ETYKIETA_RAPORTU = /^([A-ZĄĆĘŁŃÓŚŹŻ][^:*`#>|\n·]{1,44}):(?:\s+(.*))?$/u;
const PUNKT_DECYZJI = /^(\s*\d+[.)]\s+)(.+)$/;
function ukladRaportu(tekst) {
  let kod = false;
  const wyj = [];
  for (const linia of String(tekst || "").split("\n")) {
    if (/^\s*(```|~~~)/.test(linia)) kod = !kod;
    // „**Etykieta (44)**: treść”: pogrubiona etykieta z dwukropkiem za pogrubieniem; dwukropek nie trafia do treści
    const b = !kod && /^\*\*([^*\n:]{1,60}?)\*\*:(?:\s+(.*))?$/.exec(linia);
    const e = b ? [linia, b[1], b[2]] : !kod && ETYKIETA_RAPORTU.exec(linia);
    const p = !kod && !e && PUNKT_DECYZJI.exec(linia);
    if (e && e[1].trim().split(/\s+/).length <= 5) {
      wyj.push("", e[2] ? `**${e[1].trim()}:** ${e[2]}` : `#### ${e[1].trim()}:`, "");
    } else if (p && !p[2].includes("**")) {
      const t = p[2], q = t.search(/\?(\s|$)/), i = q > 0 ? q : t.search(/:(\s|$)/);
      const pytanie = i > 0 && i < 220 ? `**${t.slice(0, i + 1)}**${t.slice(i + 1)}` : t;
      wyj.push(p[1] + pytanie.replace(/(Rekomenduj[eę][^.,;:)]*)/u, "*$1*"));
    } else wyj.push(linia);
  }
  return wyj.join("\n").replace(/\n{3,}/g, "\n\n").trim();
}

// ------------------------------------------------------------------------------------------------- odpowiedź
// „Odpowiedz”: cytat raportu na początek szkicu rozmowy (bez dubla przy drugim kliknięciu), potem rozmowa z kursorem;
// `dopisek` (tekst z pola Przeglądu dnia, gdy rozmówca nie ma jeszcze rozmowy) idzie za cytatem
function odpowiedzNaRaport(r, rozmowca, dopisek = "") {
  const k = rozmowca.watek_id || "nowa";
  const cytat = cytatRaportu(r);
  sklep.ustaw((s) => {
    const byl = s.szkice[k] || {};
    const tekst = String(byl.tekst || "");
    if (tekst.startsWith(cytat) && !dopisek) return s;
    const reszta = tekst.startsWith(cytat) ? tekst.slice(cytat.length) : tekst;
    return { ...s, szkice: { ...s.szkice, [k]: { tekst: cytat + dopisek + reszta, pliki: byl.pliki || [], ts: Date.now() / 1000 } } };
  });
  Fokus.odloz("kompozytor");
  Trasa.idz({ widok: "rozmowca", rozmowca: rozmowca.klucz });
}

// ------------------------------------------------------------------------------------------------- dzień (czyste)
// stan raportu ze streszczenia zaplecza (raporty.py): decyzja, problem, ok, info; bez streszczenia z flagi błędu
const stanRaportu = (r) => r.stan || (r.blad ? "problem" : "info");
const WAGA_STANU = { decyzja: 0, problem: 1 };
// raporty dnia → grupy rutyn [{rodzaj, r: najnowszy, starsze: [...]}]: raport z decyzją i problemem na górze dnia,
// potem poranny brief, potem od najnowszej rutyny; stan grupy to stan jej najnowszego raportu
function grupyDnia(raporty) {
  const mapa = new Map();
  for (const r of (raporty || []).slice().sort((a, b) => b.ts - a.ts)) {
    const g = mapa.get(r.rodzaj);
    if (g) g.starsze.push(r);
    else mapa.set(r.rodzaj, { rodzaj: r.rodzaj, r, starsze: [] });
  }
  const waga = (g) => WAGA_STANU[stanRaportu(g.r)] ?? 2;
  return [...mapa.values()].sort((a, b) => waga(a) - waga(b)
    || (b.rodzaj === RODZAJ_GLOWNY) - (a.rodzaj === RODZAJ_GLOWNY) || b.r.ts - a.r.ts);
}
// liczniki góry dnia: decyzje czekające w najnowszych raportach rutyn, rutyny z problemem, wszystkie raporty dnia
function licznikiDnia(grupy) {
  let decyzje = 0, problemy = 0, raporty = 0;
  for (const g of grupy) {
    const s = stanRaportu(g.r);
    if (s === "decyzja") decyzje += Math.max(1, g.r.decyzje || 0);
    if (s === "problem") problemy += 1;
    raporty += 1 + g.starsze.length;
  }
  return { decyzje, problemy, raporty };
}
// wartość punktu z wyróżnionymi liczbami: [{t, liczba}]
function czesciLiczb(tekst) {
  const s = String(tekst ?? ""), out = [];
  let i = 0;
  for (const m of s.matchAll(/[+-]?\d+(?:[.,:/]\d+)*%?/g)) {
    if (m.index > i) out.push({ t: s.slice(i, m.index), liczba: false });
    out.push({ t: m[0], liczba: true });
    i = m.index + m[0].length;
  }
  if (i < s.length) out.push({ t: s.slice(i), liczba: false });
  return out;
}

// ------------------------------------------------------------------------------------------------- raport
function ZnakStanuRaportu({ r }) {
  const s = stanRaportu(r);
  if (s === "decyzja") return html`<span class="j-rap-stan is-decyzja">${T("rap.decyzje", { n: Math.max(1, r.decyzje || 0) })}</span>`;
  if (s === "problem") return html`<span class="j-rap-stan is-problem" title=${T("rap.blad")}><${Ikona} n="alert" r=${14}/>${T("rap.stan_problem")}</span>`;
  if (s === "ok") return html`<span class="j-rap-stan is-ok"><${Ikona} n="check" r=${14}/>${T("rap.stan_ok")}</span>`;
  return null;
}

const NaglowekRaportu = ({ r, id }) => html`<header class="j-rap-r-g">
  <h3 id=${id}>${r.nazwa}</h3>
  <time datetime=${new Date(r.ts * 1000).toISOString()} title=${`${Czas.data(r.ts)}, ${Czas.godzina(r.ts)}`}>${Czas.godzina(r.ts)}</time>
  ${r.nowy && html`<span class="j-rap-nowy">${T("rap.nowy")}</span>`}
  <${ZnakStanuRaportu} r=${r}/>
</header>`;

// punkty streszczenia: etykieta małym tekstem, wartość mocno, liczby wyróżnione
function Punkty({ punkty }) {
  if (!punkty || !punkty.length) return null;
  return html`<dl class="j-rap-punkty">${punkty.map((p, i) => html`<div key=${i}><dt>${p.etykieta}</dt>
    <dd>${czesciLiczb(p.wartosc).map((c, j) => (c.liczba ? html`<b key=${j}>${c.t}</b>` : c.t))}</dd></div>`)}</dl>`;
}

// pytania raportu, który czeka na decyzję: widoczne bez rozwijania (styl decyzji z pełnej treści)
const Pytania = ({ r }) => (stanRaportu(r) === "decyzja" && (r.pytania || []).length
  ? html`<section class="j-rap-r-t j-rap-pytania" aria-label=${T("rap.pytania")}>
      <${TrescMd} klasa="j-msg-t" tekst=${ukladRaportu(r.pytania.map((p, i) => `${i + 1}. ${p}`).join("\n"))}/></section>`
  : null);

const TrescRaportu = ({ r }) => html`<div class="j-rap-r-t"><${TrescMd} tekst=${ukladRaportu(r.szczegoly ?? r.tekst)} klasa="j-msg-t"/></div>`;

function useKopiuj(tekst) {
  const [ok, setOk] = useState(false);
  const kopiuj = async () => {
    try { await copyText(tekst); setOk(true); setTimeout(() => setOk(false), 1500); } catch (e) { Komunikaty.pokaz(e.message || String(e), { rodzaj: "blad" }); }
  };
  return html`<${Przycisk} rodzaj="cichy" ikona=${ok ? "check" : "copy"} etykieta=${T(ok ? "md.skopiowano" : "msg.kopiuj")} klasa="j-rap-kopiuj" onClick=${kopiuj}/>`;
}

const PrzyciskOdpowiedz = ({ r, rozmowca }) => rozmowca && html`<${Przycisk} rodzaj="glowny" ikona="turn" data-odpowiedz=""
  etykieta=${T("rap.odpowiedz_tip", { kto: nazwaRozmowcy(rozmowca) })} onClick=${() => odpowiedzNaRaport(r, rozmowca)}>${T("rap.odpowiedz")}</${Przycisk}>`;

// Raport zwinięty (sedno, punkty, pytania przy decyzji); „Całość” rozwija treść w miejscu, a szeroko wybiera raport do
// prawej kolumny. Starsze raporty tej rutyny z dnia pod „+N wcześniejszych”. React.memo: przełączenie kalendarza czy
// odświeżenie dnia nie składa od nowa każdego raportu (testy node mają React bez memo).
const Raport = (React.memo || ((f) => f))(function RaportW({ r, rozmowca, kolor, szeroki, wybranyId, onWybierz, starsze }) {
  const [caly, setCaly] = useState(false);
  const [wczesniejsze, setWczesniejsze] = useState(false);
  const kopiuj = useKopiuj(r.tekst);
  const id = `j-rap-r-${r.id}`, wybrany = szeroki && wybranyId === r.id, rozwiniety = caly && !szeroki;
  const wybierz = (e) => { if (szeroki && !e.target.closest("button, a")) onWybierz(r.id); };
  return html`<article class=${cx("j-rap-r", `is-${stanRaportu(r)}`, r.nowy && "is-nowy", rozwiniety && "is-caly", wybrany && "is-wybrany")}
      data-raport=${r.id} style=${{ "--j-rap-kolor": kolor }} aria-labelledby=${id} onClick=${wybierz}>
    <${NaglowekRaportu} r=${r} id=${id}/>
    <p class="j-rap-sedno">${r.sedno || r.nazwa}</p>
    <${Punkty} punkty=${r.punkty}/>
    ${!szeroki && html`<${Pytania} r=${r}/>`}
    ${rozwiniety && html`<${TrescRaportu} r=${r}/>`}
    <footer class="j-rap-r-s">
      <button type="button" class="j-rap-calosc" aria-expanded=${szeroki ? undefined : String(caly)} aria-pressed=${szeroki ? String(wybrany) : undefined}
        onClick=${() => (szeroki ? onWybierz(r.id) : setCaly(!caly))}>${T(rozwiniety ? "rap.zwin" : "rap.calosc")}
        <${Ikona} n=${szeroki ? "right" : "down"} r=${16} klasa="j-rap-calosc-i"/></button>
      ${!szeroki && html`<${PrzyciskOdpowiedz} r=${r} rozmowca=${rozmowca}/>`}
      ${!szeroki && kopiuj}
    </footer>
    ${starsze && starsze.length > 0 && html`<div class="j-rap-starsze">
      <button type="button" class="j-rap-starsze-b" aria-expanded=${String(wczesniejsze)} onClick=${() => setWczesniejsze(!wczesniejsze)}>
        ${wczesniejsze ? T("rap.wczesniejsze_zwin") : T("rap.wczesniejsze", { n: starsze.length })}</button>
      ${wczesniejsze && starsze.map((s) => html`<${Raport} key=${s.id} r=${s} rozmowca=${rozmowca} kolor=${kolor} szeroki=${szeroki}
        wybranyId=${wybranyId} onWybierz=${onWybierz}/>`)}
    </div>`}
  </article>`;
});

// szeroko: pełna treść wybranego raportu w prawej kolumnie
function RaportPelny({ r, rozmowca, kolor }) {
  const kopiuj = useKopiuj(r.tekst);
  return html`<article class=${cx("j-rap-pelny", `is-${stanRaportu(r)}`)} style=${{ "--j-rap-kolor": kolor }} aria-labelledby="rap-pelny-tytul" aria-live="polite">
    <${NaglowekRaportu} r=${r} id="rap-pelny-tytul"/>
    <p class="j-rap-sedno">${r.sedno || r.nazwa}</p>
    <${Punkty} punkty=${r.punkty}/>
    <${Pytania} r=${r}/>
    <footer class="j-rap-r-s"><${PrzyciskOdpowiedz} r=${r} rozmowca=${rozmowca}/>${kopiuj}</footer>
    <${TrescRaportu} r=${r}/>
  </article>`;
}

// trzy liczniki góry dnia; dotknięcie filtruje dzień po stanie („Raporty” zdejmuje filtr)
function Liczniki({ liczniki, filtr, ustaw }) {
  const pozycje = [["decyzja", "rap.czeka", liczniki.decyzje], ["problem", "rap.problemy", liczniki.problemy], [null, "rap.raporty", liczniki.raporty]];
  return html`<div class="j-rap-liczniki" role="group" aria-label=${T("rap.liczniki")}>
    ${pozycje.map(([stan, klucz, n]) => html`<button type="button" key=${klucz} class=${cx("j-rap-licznik", stan && `is-${stan}`, n > 0 && "is-ma")}
      aria-pressed=${String(filtr === stan)} disabled=${!!stan && !n && filtr !== stan} onClick=${() => ustaw(filtr === stan ? null : stan)}>
      <b>${n}</b><span>${T(klucz)}</span></button>`)}
  </div>`;
}


// „Listopad 2026”: nagłówek kalendarza miesiąca (Aktualizacje i Oś floty)
const tytulMiesiaca = (rok, miesiac) => formatDnia(isPL() ? "pl-PL" : "en-GB", { month: "long", year: "numeric" })
  .format(new Date(rok, miesiac, 1)).replace(/^./, (z) => z.toUpperCase());

// ------------------------------------------------------------------------------------------------- kalendarz
// Bez własnych strzałek miesiąca (19.11 właściciel: „dwa sety strzałek, po co miesiące”): miesiąc kalendarza idzie
// za wybranym dniem, a dni zmieniają ‹ › w nagłówku i ←/→; jedyne strzałki w widoku to te dzienne.
function Kalendarz({ miesiac, wybrany, dni, rodzaj, idzDo, dzis, kolory }) {
  const komorki = useMemo(() => siatkaMiesiaca(miesiac.r, miesiac.m), [miesiac.r, miesiac.m]);
  const tytul = tytulMiesiaca(miesiac.r, miesiac.m);
  const naglowki = DNI_TYGODNIA[isPL() ? "pl" : "en"];
  return html`<div class="j-kal" role="group" aria-label=${T("rap.kalendarz")}>
    <div class="j-kal-g"><b class="j-kal-t" aria-live="polite">${tytul}</b></div>
    <div class="j-kal-siatka">
      ${naglowki.map((n) => html`<span key=${n} class="j-kal-dt" aria-hidden="true">${n}</span>`)}
      ${komorki.map((c) => {
        const d = dni[c.klucz];
        const widoczne = d ? (rodzaj ? d.rodzaje.filter((x) => x === rodzaj) : d.rodzaje) : [];
        const przyszly = c.klucz > dzis;
        const opis = `${nazwaDnia(c.klucz).pod || nazwaDnia(c.klucz).glowna}${d ? `: ${T("rap.w_dniu", { n: d.liczba })}${d.nowe ? `, ${T("rap.nowe", { n: d.nowe })}` : ""}` : ""}`;
        return html`<button type="button" key=${c.klucz} data-dzien=${c.klucz} disabled=${przyszly}
          class=${cx("j-kal-d", !c.wMiesiacu && "is-obok", c.klucz === wybrany && "is-wybrany", c.klucz === dzis && "is-dzis",
            widoczne.length > 0 && "is-ma", d && d.nowe > 0 && "is-nowe", d && d.blad && "is-blad")}
          aria-pressed=${String(c.klucz === wybrany)} aria-current=${c.klucz === dzis ? "date" : undefined} aria-label=${opis}
          onClick=${() => idzDo(c.klucz)}>
          <span>${c.dzien}</span>
          <i class="j-kal-kropki" aria-hidden="true">${widoczne.slice(0, 3).map((x) => html`<b key=${x} style=${{ background: kolory[x] }}></b>`)}</i>
        </button>`;
      })}
    </div>
  </div>`;
}

// filtr rodzaju (jeden rząd przewijany w bok): zostaje na wybranym dniu, gdy ten dzień ma raport tego rodzaju; inaczej
// idzie na ostatni dzień rodzaju. Wybrany rodzaj wjeżdża w widok rzędu.
function Rodzaje({ rodzaje, rodzaj, dzien, rodzajeDnia, kolory }) {
  const ul = useRef(null);
  useEffect(() => {
    const el = ul.current && ul.current.querySelector("[aria-current]");
    if (el && el.parentElement.offsetLeft) ul.current.scrollLeft = Math.max(0, el.parentElement.offsetLeft - 16);
  }, [rodzaj]);
  const razem = rodzaje.reduce((n, x) => n + x.liczba, 0);
  const pozycja = (wartosc, nazwa, liczba) => {
    const tu = (rodzaj || null) === wartosc;
    return html`<li key=${wartosc || "*"}><a href=${Trasa.zbuduj({ widok: "aktualizacje", historia: true, dzien: !wartosc || rodzajeDnia.includes(wartosc) ? dzien : undefined, rodzaj: wartosc })} aria-current=${tu ? "true" : undefined}
      class=${cx("j-rap-f", tu && "is-aktywny")} style=${wartosc ? { "--j-rap-kolor": kolory[wartosc] } : undefined}>
      <i class=${cx("j-rap-kropka", !wartosc && "is-wszystkie")} aria-hidden="true"></i><span>${nazwa}</span><small>${liczba}</small></a></li>`;
  };
  return html`<nav class="j-rap-rodzaje" aria-label=${T("rap.filtr")}><ul ref=${ul}>
    ${pozycja(null, T("rap.wszystkie"), razem)}${rodzaje.map((x) => pozycja(x.rodzaj, x.nazwa, x.liczba))}</ul></nav>`;
}

// ------------------------------------------------------------------------------------------------- przegląd dnia (czyste)
// raporty karty do pokazania: jeszcze nieprzejrzane (karta, która wróciła z nowym raportem agenta, pokazuje tylko nowe),
// a gdy wszystkie przejrzane, całość
const otwarteKarty = (k) => { const o = k.raporty.filter((r) => !r.przeglad); return o.length ? o : k.raporty; };
// klucz oznaczenia w tej karcie przeglądarki: karta z tymi samymi nieprzejrzanymi raportami
const kluczOznaczenia = (k) => `${k.klucz}|${k.raporty.filter((r) => !r.przeglad).map((r) => r.id).join(",")}`;
// kolejka dnia z kart zaplecza (raporty.py karty_dnia, już w kolejności): karty z raportem do przejrzenia, bez
// oznaczonych tu przed odpowiedzią serwera; postęp „pozycja z razem” (razem = wszystkie karty dnia)
function kolejkaPrzegladu(karty, oznaczone = {}) {
  const lista = karty || [];
  const kolejka = lista.filter((k) => k.zostalo && !oznaczone[kluczOznaczenia(k)]);
  return { kolejka, razem: lista.length, zrobione: lista.length - kolejka.length,
    pozycja: Math.min(lista.length, lista.length - kolejka.length + 1) };
}
// tytuł karty: nazwa porannego briefu na jego karcie, inaczej agent (rozmówca profilu, bez niego przedrostek „Agent:”
// z nazwy rutyny albo sama nazwa)
function tytulKartyDnia(k, rozmowca) {
  const brief = k.raporty.find((r) => r.rodzaj === RODZAJ_GLOWNY);
  if (brief) return brief.nazwa;
  if (rozmowca) return nazwaRozmowcy(rozmowca);
  const n = String((k.raporty[0] || {}).nazwa || "");
  return (n.match(/^([^:]{1,40}):\s/) || [])[1] || n || k.profil;
}
// nazwa rutyny w karcie bez przedrostka agenta: „Workout: podsumowanie dnia” → „Podsumowanie dnia”
function nazwaSekcji(nazwa) {
  const s = String(nazwa || "").replace(/^[^:]{1,40}:\s+/, "");
  return s.charAt(0).toUpperCase() + s.slice(1);
}

// ------------------------------------------------------------------------------------------------- przegląd dnia
// jeden raport w karcie: nazwa rutyny (tylko dla czytnika, gdy to tytuł karty), godzina i stan, sedno, punkty, pytania;
// „Całość” rozwija treść w miejscu
function SekcjaKarty({ r, tytul }) {
  const [caly, setCaly] = useState(false);
  const id = `j-rap-s-${r.id}`, nazwa = nazwaSekcji(r.nazwa);
  return html`<section class=${cx("j-rap-sekcja", `is-${stanRaportu(r)}`, caly && "is-caly")} aria-labelledby=${id}>
    <header class="j-rap-r-g"><h4 id=${id} class=${cx(nazwa === tytul && "j-sr")}>${nazwa}</h4>
      <time datetime=${new Date(r.ts * 1000).toISOString()}>${Czas.godzina(r.ts)}</time><${ZnakStanuRaportu} r=${r}/></header>
    <p class="j-rap-sedno">${r.sedno || r.nazwa}</p>
    <${Punkty} punkty=${r.punkty}/>
    <${Pytania} r=${r}/>
    ${caly && html`<${TrescRaportu} r=${r}/>`}
    <button type="button" class="j-rap-calosc" aria-expanded=${String(caly)} onClick=${() => setCaly(!caly)}>${T(caly ? "rap.zwin" : "rap.calosc")}
      <${Ikona} n="down" r=${16} klasa="j-rap-calosc-i"/></button>
  </section>`;
}

// pole odpowiedzi pod kartą: wysyłka do stałej rozmowy rozmówcy (akcje.wyslij, cytat raportu na początku); rozmówca
// bez rozmowy dostaje tekst w szkicu i widok rozmowy (odpowiedzNaRaport)
function OdpowiedzKarty({ r, rozmowca, onWyslano, onZamknij }) {
  const [tekst, setTekst] = useState("");
  const [wysyla, setWysyla] = useState(false);
  const pole = useRef(null);
  useEffect(() => { if (pole.current) pole.current.focus(); }, []);
  const kto = nazwaRozmowcy(rozmowca);
  const wyslij = async () => {
    const t = tekst.trim();
    if (!t || wysyla) return;
    if (!rozmowca.watek_id) { odpowiedzNaRaport(r, rozmowca, t); return; }
    setWysyla(true);
    const id = await akcje.wyslij({ watek: rozmowca.watek_id, tekst: cytatRaportu(r) + t, koordynator: rozmowca.cel || "jarvo" });
    setWysyla(false);
    if (!id) { Komunikaty.pokaz(T("rap.odp_blad"), { rodzaj: "blad" }); return; }
    setTekst("");
    onWyslano(kto);
  };
  return html`<form class="j-rap-odp" onSubmit=${(e) => { e.preventDefault(); wyslij(); }}>
    <label class="j-rap-odp-t" for="rap-odp-pole">${T("rap.odp_pole", { kto })}</label>
    <textarea id="rap-odp-pole" ref=${pole} rows="3" value=${tekst} onInput=${(e) => setTekst(e.target.value)}
      onKeyDown=${(e) => { if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) { e.preventDefault(); wyslij(); } if (e.key === "Escape") { e.stopPropagation(); onZamknij(); } }}></textarea>
    <div class="j-rap-odp-s">
      <small>${T("rap.odp_skrot")}</small>
      <${Przycisk} rodzaj="cichy" onClick=${onZamknij}>${T("rap.odp_anuluj")}</${Przycisk}>
      <${Przycisk} rodzaj="glowny" ikona="turn" type="submit" disabled=${!tekst.trim() || wysyla}>${T("rap.odp_wyslij")}</${Przycisk}>
    </div>
  </form>`;
}

// karta dnia: agent z raportami dnia (scalone sekcje), akcje Odpowiedz / Pomiń / Gotowe, pole odpowiedzi pod kartą
function KartaDnia({ karta, rozmowca, kolor, onOznacz }) {
  const [odp, setOdp] = useState(false);
  const raporty = otwarteKarty(karta);
  const glowny = raporty.find((r) => stanRaportu(r) === "decyzja") || raporty[0];
  // karta z pytaniami: główna akcja to odpowiedź, bez pytań „Gotowe”
  const pyta = stanRaportu(glowny) === "decyzja";
  const id = `j-rap-k-${karta.klucz}`, tytul = tytulKartyDnia(karta, rozmowca);
  const wyslano = (kto) => {
    setOdp(false);
    onOznacz(karta, "gotowe", { tekst: T("rap.wyslano", { kto }), akcja: () => Trasa.idz({ widok: "rozmowca", rozmowca: rozmowca.klucz }), etykieta: T("rap.otworz") });
  };
  return html`<div class="j-rap-karta-w">
    <article class=${cx("j-rap-r", "j-rap-karta", `is-${karta.rodzaj}`)} style=${{ "--j-rap-kolor": kolor }} aria-labelledby=${id} data-karta=${karta.klucz}>
      <header class="j-rap-karta-g">
        <h3 id=${id}>${tytul}</h3>
        ${raporty.length > 1 && html`<small>${T("rap.w_karcie", { n: raporty.length })}</small>`}
      </header>
      ${raporty.map((r) => html`<${SekcjaKarty} key=${r.id} r=${r} tytul=${tytul}/>`)}
      <footer class="j-rap-r-s j-rap-akcje">
        ${rozmowca && html`<${Przycisk} rodzaj=${pyta && !odp ? "glowny" : "zwykly"} ikona="turn" data-odpowiedz="" aria-expanded=${String(odp)}
          aria-controls="rap-odp-pole" onClick=${() => setOdp(!odp)}>${T("rap.odpowiedz")}</${Przycisk}>`}
        <span class="j-rozpych"></span>
        <${Przycisk} rodzaj="cichy" data-pomin="" onClick=${() => onOznacz(karta, "pominiete")}>${T("rap.pomin")}</${Przycisk}>
        <${Przycisk} rodzaj=${pyta ? "zwykly" : "glowny"} ikona="check" data-gotowe="" onClick=${() => onOznacz(karta, "gotowe")}>${T("rap.gotowe")}</${Przycisk}>
      </footer>
    </article>
    ${odp && rozmowca && html`<${OdpowiedzKarty} r=${glowny} rozmowca=${rozmowca} onWyslano=${wyslano} onZamknij=${() => setOdp(false)}/>`}
  </div>`;
}

// pasek postępu: odcinek na kartę dnia (przejrzane pełne, bieżąca w akcencie) i „2 z 6”
function PostepDnia({ razem, zrobione, pozycja }) {
  const koniec = zrobione >= razem;
  return html`<div class="j-rap-postep" role="progressbar" aria-valuemin="0" aria-valuemax=${razem} aria-valuenow=${zrobione}
      aria-label=${T("rap.przeglad")} aria-valuetext=${T("rap.postep_tip", { i: pozycja, n: razem })}>
    <ol aria-hidden="true">${Array.from({ length: razem }, (_, i) => html`<li key=${i} class=${cx(i < zrobione && "is-zrobiona", !koniec && i === zrobione && "is-biezaca")}></li>`)}</ol>
    <b>${koniec ? T("rap.koniec") : T("rap.postep", { i: pozycja, n: razem })}</b>
  </div>`;
}

// „Stan systemu”: rutyny kontrolne bez problemu i pytania, zwinięte na dole przeglądu
function StanSystemu({ raporty }) {
  if (!raporty.length) return null;
  return html`<details class="j-rap-system">
    <summary><${Ikona} n="right" r=${14} klasa="j-rap-system-i"/><b>${T("rap.system")}</b><small>${T("rap.system_opis", { n: raporty.length })}</small></summary>
    <ul>${raporty.map((r) => html`<li key=${r.id}><time>${Czas.godzina(r.ts)}</time><span><b>${r.nazwa}</b>${r.sedno || ""}</span></li>`)}</ul>
  </details>`;
}

const RAP_PRZEGLAD = new Map();          // dzień → ostatnia odpowiedź (ponowne wejście rysuje się od razu)

function PrzegladDnia() {
  const wersja = useSklep((s) => s.raporty.wersja);
  const rozmowcy = useSklep((s) => s.rozmowcy);
  const dzis = kluczDnia(Date.now() / 1000);
  // dzień bez raportów (np. po północy) pokazuje wczorajszą kolejkę, dopóki dziś nic nie przyszło (8.12 właściciel o 1:38
  // dostał „Dziś jeszcze nie ma raportów”, choć wczorajsze karty czekały)
  const wczoraj = kluczDnia(Date.now() / 1000 - 86400);
  const [st, setSt] = useState(() => RAP_PRZEGLAD.get(dzis) || { karty: [], system: [], dzien: dzis, laduje: true, blad: null });
  const [oznaczone, setOznaczone] = useState({});
  const zywy = useRef(true), tresc = useRef(null);
  useEffect(() => () => { zywy.current = false; }, []);
  const wczytaj = async () => {
    setSt((s) => ({ ...s, laduje: true, blad: null }));
    try {
      let dzien = dzis, d = await api.raporty.przeglad(granicyDnia(dzis));
      if (!(d.karty || []).length) {
        const w = await api.raporty.przeglad(granicyDnia(wczoraj));
        if ((w.karty || []).some((k) => k.raporty.some((r) => !r.przeglad))) { d = w; dzien = wczoraj; }
      }
      const nowy = { karty: d.karty || [], system: d.system || [], dzien, laduje: false, blad: null };
      RAP_PRZEGLAD.set(dzis, nowy);
      if (zywy.current) setSt(nowy);
    } catch (e) {
      if (zywy.current) setSt((s) => ({ ...s, laduje: false, blad: e.message || String(e) }));
    }
  };
  useEffect(() => { wczytaj(); }, [dzis, wersja]);
  const { kolejka, razem, zrobione, pozycja } = useMemo(() => kolejkaPrzegladu(st.karty, oznaczone), [st.karty, oznaczone]);
  const kolory = useMemo(() => koloryRodzajow(st.karty.map((k) => k.profil)), [st.karty]);
  const rozmowcaProfilu = (profil) => rozmowcy.find((x) => x.zaplecze === "hermes" && x.cel === profil) || null;
  const zapisz = async (ids, stan) => {
    const r = await api.raporty.oznacz(ids, stan);
    sklep.zmien("raporty", { nieprzeczytane: (r && r.nieprzeczytane) || 0 });
  };
  // oznaczenie od razu w widoku (następna karta), serwer w tle; błąd przywraca kartę, „Cofnij” zdejmuje oznaczenie
  const oznacz = async (k, stan, toast) => {
    const klucz = kluczOznaczenia(k), ids = k.raporty.filter((r) => !r.przeglad).map((r) => r.id);
    const przywroc = () => setOznaczone((o) => { const n = { ...o }; delete n[klucz]; return n; });
    setOznaczone((o) => ({ ...o, [klucz]: stan }));
    if (tresc.current) tresc.current.scrollTop = 0;
    try {
      await zapisz(ids, stan);
      Komunikaty.pokaz(toast ? toast.tekst : T(stan === "pominiete" ? "rap.pominieta" : "rap.zrobiona"), toast
        ? { akcja: toast.akcja, etykieta: toast.etykieta }
        : { akcja: () => zapisz(ids, null).then(przywroc, (e) => Komunikaty.pokaz(e.tekst ? e.tekst() : String(e), { rodzaj: "blad" })), etykieta: T("rap.cofnij") });
    } catch (e) {
      przywroc();
      Komunikaty.pokaz(e.tekst ? e.tekst() : String(e), { rodzaj: "blad" });
    }
  };
  const karta = kolejka[0] || null;
  const nd = nazwaDnia(st.dzien || dzis);
  return html`<section class="j-rap is-przeglad" aria-label=${T("rap.tytul")}>
    <${NaglowekWidoku} ikona=${IKONY_WIDOKOW.aktualizacje} tytul=${T("rap.tytul")} opis=${`${T("rap.przeglad")} · ${nd.pod || nd.glowna}`}>
      <div class="j-rap-nawig"><${Przycisk} rodzaj="cichy" klasa="j-rap-najnowsze" podpowiedz=${T("rap.historia_tip")} data-historia=""
        onClick=${() => Trasa.idz({ widok: "aktualizacje", historia: true })}>${T("rap.historia")}</${Przycisk}></div>
    </${NaglowekWidoku}>
    <div class="j-rap-tresc" ref=${tresc}>
      <div class="j-rap-przeglad">
        ${karta && html`<${PostepDnia} razem=${razem} zrobione=${zrobione} pozycja=${pozycja}/>`}
        ${karta && html`<${KartaDnia} key=${kluczOznaczenia(karta)} karta=${karta} rozmowca=${rozmowcaProfilu(karta.profil)} kolor=${kolory[karta.profil]} onOznacz=${oznacz}/>`}
        ${st.blad && html`<p class="j-pasek-pusto" role="alert">${st.blad}
          <button type="button" class="j-link" onClick=${() => wczytaj()}>${T("ui.ponow")}</button></p>`}
        ${!karta && !st.blad && !st.laduje && html`<${Pusto} ikona=${razem ? "check" : "repeat"} tytul=${T(razem ? "rap.koniec" : "rap.dzis_pusto")}>
          ${razem > 0 && html`<p>${T("rap.koniec_opis", { n: razem })}</p>`}
          <p><a class="j-link" href=${Trasa.zbuduj({ widok: "aktualizacje", historia: true, dzien: razem ? st.dzien || dzis : undefined })} data-do-historii="">${T("rap.do_historii")} →</a></p>
        </${Pusto}>`}
        ${!karta && st.laduje && !st.karty.length && html`<p class="j-pasek-pusto"><${Spinner}/></p>`}
        <${StanSystemu} raporty=${st.system}/>
      </div>
    </div>
  </section>`;
}

// ------------------------------------------------------------------------------------------------- widok
// ostatni dzień z raportami (tego rodzaju przy filtrze), gdy adres nie ma dnia
function ostatniDzienRaportow(rodzaje, rodzaj) {
  const zrodlo = rodzaj ? rodzaje.filter((x) => x.rodzaj === rodzaj) : rodzaje;
  const ts = zrodlo.reduce((m, x) => Math.max(m, x.ostatni || 0), 0);
  return ts ? kluczDnia(ts) : null;
}
// Ostatnie odpowiedzi w pamięci karty (miesiąc kalendarza, dzień z rodzajem): ponowne wejście w Aktualizacje i powrót
// do oglądanego dnia rysują się od razu z pamięci, świeże dane z serwera podmieniają je w tle
const RAP_PAMIEC = { kal: new Map(), dzien: new Map() };
const RAP_KAL_PUSTY = { wpisy: [], rodzaje: [], najnowszy: null, wczytany: false };

function Historia({ trasa }) {
  const rodzaj = trasa.rodzaj || null;
  const wersja = useSklep((s) => s.raporty.wersja);
  const rozmowcy = useSklep((s) => s.rozmowcy);
  const dzis = kluczDnia(Date.now() / 1000);
  const start = trasa.dzien || dzis;
  const [miesiac, setMiesiac] = useState(() => { const [r, m] = start.split("-").map(Number); return { r, m: m - 1 }; });
  const [kal, setKal] = useState(() => RAP_PAMIEC.kal.get(`${miesiac.r}-${miesiac.m}`) || RAP_KAL_PUSTY);
  const [st, setSt] = useState(() => {
    const d0 = trasa.dzien || (kal.wczytany ? ostatniDzienRaportow(kal.rodzaje, rodzaj) || dzis : null);
    return (d0 && RAP_PAMIEC.dzien.get(`${d0}|${rodzaj || ""}`)) || { raporty: [], poprzedni: null, nastepny: null, laduje: true, blad: null, dzien: null };
  });
  const [kalOtwarty, setKalOtwarty] = useState(false);       // kalendarz pod przyciskiem z datą
  const [filtr, setFiltr] = useState(null);                  // licznik góry dnia: decyzja | problem | null
  const [wybranyId, setWybranyId] = useState(null);          // szeroko: raport w prawej kolumnie
  const szeroki = useMedia("(min-width: 1024px)");
  const zywy = useRef(true);
  const lista = useRef(null);
  useEffect(() => () => { zywy.current = false; }, []);

  const ostatni = useMemo(() => ostatniDzienRaportow(kal.rodzaje, rodzaj), [kal.rodzaje, rodzaj]);
  const dzien = trasa.dzien || (kal.wczytany ? ostatni || dzis : null);

  // kalendarz miesiąca widoku (z dniami sąsiednich miesięcy w siatce)
  useEffect(() => {
    const kom = siatkaMiesiaca(miesiac.r, miesiac.m);
    const od = granicyDnia(kom[0].klucz).od, przed = granicyDnia(kom[kom.length - 1].klucz).przed;
    api.raporty.kalendarz({ od, do: przed }).then((d) => {
      const k = { wpisy: d.wpisy || [], rodzaje: d.rodzaje || [], najnowszy: d.najnowszy || null, wczytany: true };
      RAP_PAMIEC.kal.set(`${miesiac.r}-${miesiac.m}`, k);
      if (zywy.current) setKal(k);
    }, (e) => { if (zywy.current) setKal((k) => ({ ...k, wczytany: true })); setSt((s) => ({ ...s, blad: e.message || String(e) })); });
  }, [miesiac.r, miesiac.m, wersja]);

  // wybrany dzień spoza miesiąca kalendarza (‹ ›, strzałki, adres): kalendarz idzie za nim
  useEffect(() => {
    if (!dzien) return;
    const [r, m] = dzien.split("-").map(Number);
    if (r !== miesiac.r || m - 1 !== miesiac.m) setMiesiac({ r, m: m - 1 });
  }, [dzien]);

  // raporty dnia
  const wczytajDzien = async () => {
    if (!dzien) return;
    const klucz = `${dzien}|${rodzaj || ""}`, zPamieci = RAP_PAMIEC.dzien.get(klucz);
    setSt((s) => (zPamieci && s.dzien !== dzien ? { ...zPamieci, laduje: true } : { ...s, laduje: true, blad: null }));
    try {
      const { od, przed } = granicyDnia(dzien);
      const d = await api.raporty.lista({ od, przed, rodzaj: rodzaj || undefined, limit: DZIEN_MAKS });
      const nowy = { raporty: d.raporty || [], poprzedni: d.poprzedni || null, nastepny: d.nastepny || null, laduje: false, blad: null, dzien };
      RAP_PAMIEC.dzien.set(klucz, nowy);
      if (!zywy.current) return;
      setSt(nowy);
      sklep.zmien("raporty", { nieprzeczytane: d.nieprzeczytane || 0 });
      // dzień bez filtra pokazuje wszystko z tego dnia: jego najnowszy raport = przeczytane do tej chwili
      const naj = (d.raporty || [])[0];
      if (!rodzaj && naj && naj.ts > (d.przeczytane_do || 0)) akcje.raportyPrzeczytane(naj.ts);
    } catch (e) {
      if (zywy.current) setSt((s) => ({ ...s, laduje: false, blad: e.message || String(e) }));
    }
  };
  useEffect(() => { wczytajDzien(); }, [dzien, rodzaj, wersja]);
  useEffect(() => { setFiltr(null); if (lista.current) lista.current.scrollTop = 0; }, [dzien, rodzaj]);

  const idzDo = (k, zastap = false) => { setKalOtwarty(false); Trasa.idz({ widok: "aktualizacje", dzien: k, rodzaj: rodzaj || undefined }, { zastap }); };
  const poprzedni = st.dzien === dzien && st.poprzedni ? kluczDnia(st.poprzedni) : null;
  const nastepny = st.dzien === dzien && st.nastepny ? kluczDnia(st.nastepny) : null;
  // ←/→ poprzedni / następny dzień z raportami, gdy widok jest otwarty (na całym dokumencie: po wejściu fokus nie
  // stoi w widoku, a strzałki działają od razu), ale nie w polach tekstowych, menu i oknach
  const sasiedzi = useRef({});
  sasiedzi.current = { poprzedni, nastepny, idzDo };
  useEffect(() => {
    const klawisz = (e) => {
      if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
      if (e.target.closest && e.target.closest("input, textarea, select, [contenteditable], [role=menu], [role=listbox], [role=dialog]")) return;
      const s = sasiedzi.current, cel = e.key === "ArrowLeft" ? s.poprzedni : e.key === "ArrowRight" ? s.nastepny : null;
      if (cel) { e.preventDefault(); s.idzDo(cel); }
    };
    document.addEventListener("keydown", klawisz);
    return () => document.removeEventListener("keydown", klawisz);
  }, []);

  const dni = useMemo(() => dniKalendarza(kal.wpisy), [kal.wpisy]);
  const kolory = useMemo(() => koloryRodzajow(kal.rodzaje.map((x) => x.rodzaj).concat(st.raporty.map((r) => r.rodzaj))), [kal.rodzaje, st.raporty]);
  const rodzaje = useMemo(() => briefNajpierw(kal.rodzaje.slice().sort((a, b) => b.liczba - a.liczba || a.nazwa.localeCompare(b.nazwa)), (x) => x.rodzaj), [kal.rodzaje]);
  const grupy = useMemo(() => grupyDnia(st.raporty), [st.raporty]);
  const liczniki = useMemo(() => licznikiDnia(grupy), [grupy]);
  const widoczne = filtr ? grupy.filter((g) => stanRaportu(g.r) === filtr) : grupy;
  // szeroko: wybrany raport (także wcześniejszy z grupy) albo pierwszy widoczny
  const wybrany = (szeroki && (widoczne.flatMap((g) => [g.r, ...g.starsze]).find((r) => r.id === wybranyId) || (widoczne[0] || {}).r)) || null;
  const rozmowcaRaportu = (r) => rozmowcy.find((x) => x.zaplecze === "hermes" && x.cel === r.profil) || null;
  const nd = dzien ? nazwaDnia(dzien) : null;
  const nowe = st.raporty.filter((r) => r.nowy).length;
  const pusto = !kal.rodzaje.length && kal.wczytany;

  const podsumowanie = st.dzien === dzien && st.raporty.length
    ? `${T("rap.w_dniu", { n: st.raporty.length })}${nowe > 0 ? ` · ${T("rap.nowe", { n: nowe })}` : ""}` : null;
  return html`<section class="j-rap" aria-label=${T("rap.tytul")}>
    <${NaglowekWidoku} ikona=${IKONY_WIDOKOW.aktualizacje} tytul=${T("rap.tytul")} opis=${podsumowanie}>
      ${nd && html`<div class="j-rap-nawig">
        ${trasa.dzien && trasa.dzien !== ostatni && html`<${Przycisk} rodzaj="cichy" maly klasa="j-rap-najnowsze" podpowiedz=${T("rap.najnowsze_tip")}
          onClick=${() => Trasa.idz({ widok: "aktualizacje", historia: true, rodzaj: rodzaj || undefined })}>${T("rap.najnowsze")}</${Przycisk}>`}
        <${Przycisk} rodzaj="cichy" ikona="back" etykieta=${T("rap.poprzedni")} disabled=${!poprzedni} onClick=${() => idzDo(poprzedni)}/>
        <button type="button" class="j-rap-data" aria-expanded=${String(kalOtwarty)} aria-controls="j-rap-kal" onClick=${() => setKalOtwarty(!kalOtwarty)}>
          <b>${nd.glowna}</b>${nd.pod && html`<small>${nd.pod}</small>`}<${Ikona} n="down" r=${14} klasa="j-rap-data-i"/></button>
        <${Przycisk} rodzaj="cichy" ikona="right" etykieta=${T("rap.nastepny")} disabled=${!nastepny} onClick=${() => idzDo(nastepny)}/>
      </div>`}
    </${NaglowekWidoku}>
    <div class="j-rap-tresc" ref=${lista}>
      <div class="j-rap-gora">
        <${Chip} ikona="back" klasa="j-rap-wroc" data-przeglad="" onClick=${() => Trasa.idz({ widok: "aktualizacje" })}>${T("rap.przeglad")}</${Chip}>
        ${kalOtwarty && html`<div class="j-rap-kal" id="j-rap-kal">
          <${Kalendarz} miesiac=${miesiac} wybrany=${dzien} dni=${dni} rodzaj=${rodzaj} idzDo=${idzDo} dzis=${dzis} kolory=${kolory}/></div>`}
        ${rodzaje.length > 0 && html`<${Rodzaje} rodzaje=${rodzaje} rodzaj=${rodzaj} dzien=${trasa.dzien} rodzajeDnia=${(dni[dzien] || {}).rodzaje || []} kolory=${kolory}/>`}
        ${st.raporty.length > 0 && html`<${Liczniki} liczniki=${liczniki} filtr=${filtr} ustaw=${setFiltr}/>`}
      </div>
      <div class=${cx("j-rap-dzien", szeroki && "is-szeroki")}>
        <div class="j-rap-lista">
          ${widoczne.map((g) => html`<${Raport} key=${g.r.id} r=${g.r} starsze=${g.starsze} rozmowca=${rozmowcaRaportu(g.r)} kolor=${kolory[g.rodzaj]}
            szeroki=${szeroki} wybranyId=${wybrany && wybrany.id} onWybierz=${setWybranyId}/>`)}
          ${filtr && !widoczne.length && html`<p class="j-pasek-pusto">${T("rap.filtr_pusto")}</p>`}
          ${st.blad && html`<p class="j-pasek-pusto" role="alert">${st.blad}
            <button type="button" class="j-link" onClick=${() => wczytajDzien()}>${T("ui.ponow")}</button></p>`}
          ${!st.blad && !st.laduje && !st.raporty.length && (pusto
            ? html`<${Pusto} ikona="repeat" tytul=${T("rap.pusto")}/>`
            : html`<${Pusto} ikona="repeat" tytul=${T(rodzaj ? "rap.dzien_pusto_rodzaj" : "rap.dzien_pusto")}>
                ${ostatni && ostatni !== dzien && html`<button type="button" class="j-link" onClick=${() => Trasa.idz({ widok: "aktualizacje", historia: true, rodzaj: rodzaj || undefined })}>${T("rap.najnowsze_tip")} →</button>`}
              </${Pusto}>`)}
          ${st.laduje && !st.raporty.length && html`<p class="j-pasek-pusto"><${Spinner}/></p>`}
        </div>
        ${wybrany && html`<${RaportPelny} key=${wybrany.id} r=${wybrany} rozmowca=${rozmowcaRaportu(wybrany)} kolor=${kolory[wybrany.rodzaj]}/>`}
      </div>
    </div>
  </section>`;
}

// Aktualizacje: Przegląd dnia (domyślnie) albo Historia (adres z „historia”, dniem albo rodzajem)
const Aktualizacje = ({ trasa }) => (trasa.historia ? html`<${Historia} trasa=${trasa}/>` : html`<${PrzegladDnia}/>`);

// rdzeń montuje widok przez Zasoby.wez("Aktualizacje") po wczytaniu pakietu (docs/HQ.md „Pakiety”)
if (typeof Zasoby !== "undefined" && Zasoby.daj) Zasoby.daj({ Aktualizacje, kluczDnia, granicyDnia, siatkaMiesiaca, dniKalendarza, cytatRaportu });
