// Poranny brief (docs/HQ.md „Poranny brief”): te same karty co na liście, po jednym agencie na ekran, na końcu główny
// brief Jarva. Skład, treść z tamtego dnia, odpowiedzi i miejsce trzyma serwer (brief_dnia.py), więc przerwany
// brief wraca w to samo miejsce na każdym urządzeniu, a przejrzany zostaje w Historii: strona dnia zaczyna się od „Brief
// dnia”, a adres #/aktualizacje/<dzień>/brief otwiera go jako ekrany. Obraz powitania (hq/web/postac/gazeta.png) wpisuje
// hq/web/postac/gazeta.py.
const JARVO_GAZETA = { w: 60, h: 117, obraz: "data:image/webp;base64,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" };

Object.assign(SLOWNIK.pl, {
  "brief.pytanie": "Gotowy na poranny brief?", "brief.pytanie_z": "Gotowy na brief z {dzien}?", "brief.start": "Zaczynamy", "brief.dokoncz": "Dokończ od ekranu {n} z {z}", "brief.lista": "Pokaż jako listę", "brief.wroc": "Dokończ poranny brief",
  "brief.jeszcze_raz": "Zobacz brief jeszcze raz", "brief.dalej": "Dalej", "brief.wstecz": "Wstecz", "brief.koniec": "Gotowe", "brief.ekran": "Ekran {n} z {z}",
  "brief.agenci": { one: "{n} agent", few: "{n} agentów", many: "{n} agentów", other: "{n} agenta" },
  "brief.pytania": { one: "{n} pytanie", few: "{n} pytania", many: "{n} pytań", other: "{n} pytania" }, "brief.bez_pytan": "bez pytań",
  "brief.minuty": { one: "ok. {n} minuta", few: "ok. {n} minuty", many: "ok. {n} minut", other: "ok. {n} minuty" },
  "brief.sami": { one: "Agenci sami rozstrzygnęli {n} pytanie według Twoich zasad", few: "Agenci sami rozstrzygnęli {n} pytania według Twoich zasad", many: "Agenci sami rozstrzygnęli {n} pytań według Twoich zasad", other: "Agenci sami rozstrzygnęli {n} pytania według Twoich zasad" },
  "brief.pilne": "Najbliższy termin bez odpowiedzi: {co} ({kiedy})", "brief.glowny": "Główny brief", "brief.plan": "Co teraz zrobią agenci", "brief.cisi": "Nic ważnego nie mieli: {kto}.", "brief.brakuje": "Nie ma jeszcze raportu od: {kto}.", "brief.brakowalo": "Tego dnia nie przyszedł raport od: {kto}.",
  "brief.bez_glownego": "Główny brief Jarva jeszcze nie przyszedł. Znajdziesz go później w Historii.", "brief.bez_glownego_dnia": "Tego dnia nie było głównego briefu Jarva.",
  "brief.niepewne": "Nie wiem, czy to ważne", "brief.to_wszystko": "To wszystko na dziś", "brief.to_wszystko_z": "To cały brief z {dzien}", "brief.odp": "Odpowiedziałeś na {n} z {z} pytań.", "brief.reszta": "Reszta czeka na liście.", "brief.na_rano": { one: "{n} sprawa czeka na jutrzejszy brief.", few: "{n} sprawy czekają na jutrzejszy brief.", many: "{n} spraw czeka na jutrzejszy brief.", other: "{n} sprawy czeka na jutrzejszy brief." },
  "brief.raport": { one: "Raport", few: "Raporty", many: "Raporty", other: "Raporty" }, "brief.czytaj": "Czytaj całość", "brief.caly": "Cały brief Jarva", "brief.odpowiedzi": "Twoje odpowiedzi", "brief.bez_odpowiedzi": "Bez odpowiedzi", "brief.odpowiedz": "Odpowiedz na liście",
  "brief.dnia": "Brief dnia", "brief.strona_dnia": "Strona dnia", "brief.przejrzany": "Przejrzany {kiedy}", "brief.nieprzejrzany": "Nieprzejrzany", "brief.przejdz": "Przejdź jeszcze raz", "brief.otworz": "Przejdź brief",
  "brief.czeka": "Czeka na Ciebie", "brief.rozstrzygniete": "Już rozstrzygnięte", "brief.agent_sam": "{kto} rozstrzygnął to bez Ciebie, {kiedy}", "brief.zasada": "Twoja zasada: {z}", "brief.termin_minal": "Termin minął {kiedy}", "brief.nieaktualne": "Sprawa jest już zamknięta",
  "brief.niedokonczone": "Jeszcze nieskończone", "brief.los_wlasciciel": "Został jeden Twój krok", "brief.los_nie_wyszlo": "Nie udało się", "brief.los_robi_dalej": "{kto} robi to dalej", "brief.termin": "{co}, termin {kiedy}", "brief.termin_byl": "{co}, termin minął {kiedy}", "brief.oddane": "{kto} miał to rozstrzygnąć sam ({kiedy}), ale nie napisał, co wyszło", "brief.zamkniete": "Zamknięte {kiedy}", "brief.czeka_na_liscie": "Czeka na Twoją odpowiedź na liście", "brief.wynik": "Czytaj, co zrobił", "brief.mimo_to": "Jarvo napisał to rano, ale sprawy poniżej dalej czekają.",
  "brief.oryginal_pl": "Oryginał po polsku", "brief.oryginal_en": "Oryginał po angielsku", "brief.z_rutyny": "Raport z rutyny", "brief.z_archiwum": "Z archiwum raportów: tego dnia kart i odpowiedzi jeszcze nie zapisywałem", "brief.notatki": "Uwagi z raportu",
  "brief.nieprzejrzane": "Nieprzejrzane:", "brief.wiecej": "i {n} więcej", "brief.brak_dnia": "Tego dnia nie było briefu.", "brief.kal_tak": "brief przejrzany", "brief.kal_nie": "brief nieprzejrzany", "brief.kal_arch": "brief z archiwum raportów", "brief.wpisy": "Wszystkie wpisy dnia",
});
Object.assign(SLOWNIK.en, {
  "brief.pytanie": "Ready for your morning brief?", "brief.pytanie_z": "Ready for the brief from {dzien}?", "brief.start": "Let’s go", "brief.dokoncz": "Continue from screen {n} of {z}", "brief.lista": "Show as a list", "brief.wroc": "Finish the morning brief",
  "brief.jeszcze_raz": "See the brief again", "brief.dalej": "Next", "brief.wstecz": "Back", "brief.koniec": "Done", "brief.ekran": "Screen {n} of {z}",
  "brief.agenci": { one: "{n} agent", other: "{n} agents" }, "brief.pytania": { one: "{n} question", other: "{n} questions" }, "brief.bez_pytan": "no questions",
  "brief.minuty": { one: "about {n} minute", other: "about {n} minutes" },
  "brief.sami": { one: "Agents settled {n} question themselves, by your rules", other: "Agents settled {n} questions themselves, by your rules" },
  "brief.pilne": "Nearest deadline without an answer: {co} ({kiedy})", "brief.glowny": "The main brief", "brief.plan": "What your agents do next", "brief.cisi": "Nothing important from: {kto}.", "brief.brakuje": "No report yet from: {kto}.", "brief.brakowalo": "No report came that day from: {kto}.",
  "brief.bez_glownego": "Jarvo’s main brief has not arrived yet. You will find it in History later.", "brief.bez_glownego_dnia": "There was no main brief from Jarvo that day.",
  "brief.niepewne": "Not sure if this matters", "brief.to_wszystko": "That’s all for today", "brief.to_wszystko_z": "That’s the whole brief from {dzien}", "brief.odp": "You answered {n} of {z} questions.", "brief.reszta": "The rest is waiting on the list.", "brief.na_rano": { one: "{n} item is waiting for tomorrow’s brief.", other: "{n} items are waiting for tomorrow’s brief." },
  "brief.raport": { one: "Report", other: "Reports" }, "brief.czytaj": "Read in full", "brief.caly": "Jarvo’s full brief", "brief.odpowiedzi": "Your answers", "brief.bez_odpowiedzi": "Not answered", "brief.odpowiedz": "Answer on the list",
  "brief.dnia": "Brief of the day", "brief.strona_dnia": "Day page", "brief.przejrzany": "Reviewed {kiedy}", "brief.nieprzejrzany": "Not reviewed", "brief.przejdz": "Go through it again", "brief.otworz": "Go through the brief",
  "brief.czeka": "Waiting for you", "brief.rozstrzygniete": "Already settled", "brief.agent_sam": "{kto} settled this without you, {kiedy}", "brief.zasada": "Your rule: {z}", "brief.termin_minal": "The deadline passed {kiedy}", "brief.nieaktualne": "This one is already closed",
  "brief.niedokonczone": "Not finished yet", "brief.los_wlasciciel": "One step of yours is left", "brief.los_nie_wyszlo": "It did not go through", "brief.los_robi_dalej": "{kto} is still working on it", "brief.termin": "{co}, due {kiedy}", "brief.termin_byl": "{co}, the deadline passed {kiedy}", "brief.oddane": "{kto} was to settle this alone ({kiedy}) but did not write what came of it", "brief.zamkniete": "Closed {kiedy}", "brief.czeka_na_liscie": "Waiting for your answer on the list", "brief.wynik": "Read what was done", "brief.mimo_to": "Jarvo wrote this in the morning, but the items below are still waiting.",
  "brief.oryginal_pl": "Original in Polish", "brief.oryginal_en": "Original in English", "brief.z_rutyny": "Routine report", "brief.z_archiwum": "From the report archive: cards and answers were not saved back then", "brief.notatki": "Notes from the report",
  "brief.nieprzejrzane": "Not reviewed:", "brief.wiecej": "and {n} more", "brief.brak_dnia": "There was no brief on this day.", "brief.kal_tak": "brief reviewed", "brief.kal_nie": "brief not reviewed", "brief.kal_arch": "brief from the report archive", "brief.wpisy": "All posts of the day",
});

const imieAgenta = (p) => { const r = sklep.stan().rozmowcy.find((x) => x.cel === p); return r ? imieRozmowcy(r) : nazwaRaportu(p); };
const trasaBriefu = (dzien) => ({ widok: "aktualizacje", dzien, rodzaj: "brief" });
// „24.12” i „24 Dec”, a w zdaniu „24 grudnia” i „24 December”
const dzienKrotko = (klucz) => { const [, m, d] = klucz.split("-"); return isPL() ? `${Number(d)}.${m}` : formatDnia("en-GB", { day: "numeric", month: "short" }).format(new Date(granicyDnia(klucz).od * 1000)); };
const dzienWZdaniu = (klucz) => formatDnia(isPL() ? "pl-PL" : "en-GB", { day: "numeric", month: "long" }).format(new Date(granicyDnia(klucz).od * 1000));
const kiedyDokladnie = (ts) => `${dzienKrotko(kluczDnia(ts))}, ${Czas.godzina(ts)}`;

// ------------------------------------------------------------------------------------------------- brief (czyste)
const zyweKarty = (d) => new Map(["wierzch", "dawno", "w_toku"].flatMap((g) => ((d && d[g]) || []).map((k) => [k.id, { k, g }])));
// brief z wcześniejszego dnia pyta o to, o co pytał wtedy: karta z listy daje przyciski, ale nie dokłada nowszej treści
function zBriefu(b, m, z) {
  if (!z || !(b.dzien < kluczDnia(Date.now() / 1000))) return z;
  const pytania = z.k.pytania.filter((p) => m.pytania.some((q) => q.pl === p.pl));
  return m.pytania.length && !pytania.length ? null : { ...z, k: { ...z.k, tytul: m.tytul, zdania: m.zdania, pytania } };
}
// ekrany z kartami, na końcu główny brief. Karta to `m` (treść z dnia briefu), a gdy brief jeszcze nie jest przejrzany
// i sprawa dalej czeka albo się robi, także `k` z listy: na niej działają przyciski
const ekranyBriefu = (b, d) => {
  const zywe = b.koniec ? new Map() : zyweKarty(d);
  return [...b.ekrany.map((e) => ({ ...e, karty: e.karty.map((m) => ({ m, ...zBriefu(b, m, zywe.get(m.id)) })) })), { glowny: true, karty: [] }];
};
// Cały brief z miejscem i odpowiedziami ze świeższej listy; zanim przyjdzie, wystarcza jej skrót (bez raportów i `sami`)
const briefDoWidoku = (skrot, caly) => (skrot && caly ? { ...caly, krok: skrot.krok, koniec: skrot.koniec, odpowiedzi: skrot.odpowiedzi } : caly || skrot);
// pytania karty z odpowiedziami: {pytania: pytania z jednej odpowiedzi, odp, at, praca}
function pytaniaKarty(b, { m, k, g }) {
  const teraz = Date.now() / 1000;
  const lista = (k || m).pytania.map((p) => { const o = b.odpowiedzi.find((x) => x.sprawa === m.id && x.pytanie.pl === p.pl); return o ? { ...p, odp: o.odp, odp_at: o.at, praca: o.praca } : p; });
  return razemAkt(lista.map((p, i) => [p, i]).filter(([p]) => !k || zyjePytanie(p, teraz))).map((nry) => {
    const pytania = nry.map((i) => lista[i]), p = pytania[0], w = k && Odpowiedzi.daj(k, nry);
    return { pytania, odp: w ? w.odp : p.odp || null, at: w ? null : p.odp_at || null, praca: p.praca || null, czeka: !!k && g !== "w_toku" };
  });
}
const pytaniaBriefu = (b, d) => ekranyBriefu(b, d).flatMap((e) => e.karty.flatMap((x) => pytaniaKarty(b, x)));
function zdanieBriefu(b, d) {
  const agenci = b.ekrany.length, pyt = pytaniaBriefu(b, d).filter((p) => !p.odp && p.czeka).length;
  const min = Math.max(1, Math.round((agenci * 15 + pyt * 12 + 20) / 60));
  return `${[T("brief.agenci", { n: agenci }), pyt ? T("brief.pytania", { n: pyt }) : T("brief.bez_pytan"), T("brief.minuty", { n: min })].join(", ")}.`;
}
// krok agenta po zgodzie (albo po podanych danych); przy „Nie” i własnych słowach go nie ma
const potemBriefu = ({ pytania: [p], odp }) => ((odp === "tak" || (p.powod === "dane" && odp && odp !== "nie")) && p.po_tak ? jezykAkt(p.po_tak) : null);
// Co stało się z pytaniem z raportu (`p.stan` z serwera): otwarte ma kartę z listy (`k`, `nry`) i jej przyciski, a na stronie
// dnia odsyła na listę; niedokończone to sprawa, której agent nie zamknął (`sprawa`: co zostało i do kiedy); reszta ma wynik
function losPytania(b, d, p) {
  if (p.stan !== "karta") return { los: p.stan === "otwarte" ? "niedokonczone" : p.stan, at: p.at, praca: p.praca, zasada: p.zasada, sprawa: p.los, wynik: p.wynik, klucz: p.klucz };
  const x = zyweKarty(d).get(p.sprawa), pl = p.pytanie && p.pytanie.pl;
  const o = b.odpowiedzi.find((y) => y.sprawa === p.sprawa && y.pytanie.pl === pl) || (p.odp ? { odp: p.odp, at: p.at } : null);
  if (x && x.g !== "w_toku") {
    const nry = razemAkt(x.k.pytania.map((q, i) => [q, i]).filter(([q]) => zyjePytanie(q))).find((l) => l.some((i) => x.k.pytania[i].pl === pl));
    if (nry && !x.k.pytania[nry[0]].odp && !(b.koniec && o)) return b.koniec ? { los: "czeka" } : { los: "otwarte", k: x.k, nry };
  }
  return o ? { los: "odp", odp: o.odp, at: o.at, praca: o.praca } : { los: b.koniec ? "bez_odpowiedzi" : "nieaktualne" };
}
// los pytania jednym zdaniem: kto, kiedy i co wyszło; `profil`: agent, którego to pytanie
function zdanieLosu(p, x, profil) {
  const kto = imieAgenta(profil), kiedy = x.at ? kiedyDokladnie(x.at) : "";
  if (x.los === "niedokonczone") {
    const s = x.sprawa || {}, co = T(`brief.los_${s.stan || "robi_dalej"}`, { kto });
    return s.termin ? T(s.termin > Date.now() / 1000 ? "brief.termin" : "brief.termin_byl", { co, kiedy: kiedyDokladnie(s.termin) }) : co;
  }
  if (x.los === "odp") return `${T("akt.odpowiedzial", { odp: slowoAkt(p.pytanie, x.odp) })}${kiedy && `, ${kiedy}`}`;
  return { agent: T("brief.agent_sam", { kto, kiedy }), oddane: T("brief.oddane", { kto, kiedy }), zamkniete: T("brief.zamkniete", { kiedy }), termin: T("brief.termin_minal", { kiedy }),
    czeka: T("brief.czeka_na_liscie"), nieaktualne: T("brief.nieaktualne") }[x.los] || T("brief.bez_odpowiedzi");
}
const NIE_SKONCZONE = ["niedokonczone", "czeka", "otwarte"], ZAMKNIETE = ["agent", "zamkniete", "termin", "odp"];
const ikonaLosu = (x) => (ZAMKNIETE.includes(x.los) ? "check" : (x.sprawa || {}).stan === "robi_dalej" ? "repeat" : NIE_SKONCZONE.includes(x.los) ? "alert" : "msg");
// Pytania z losem w częściach: nieskończone, rozstrzygnięte i bez odpowiedzi. W części pytania z jednej odpowiedzi agenta
// stoją razem, a jego wynik raz pod nimi.
function grupyLosow(lista) {
  const czesci = { niedokonczone: new Map(), rozstrzygniete: new Map(), bez_odpowiedzi: new Map() };
  lista.forEach((y, i) => {
    const { los, klucz, praca } = y.x, grupy = czesci[NIE_SKONCZONE.includes(los) ? "niedokonczone" : ZAMKNIETE.includes(los) || los === "nieaktualne" ? "rozstrzygniete" : "bez_odpowiedzi"];
    const g = klucz || (praca && praca.klucz) || `_${i}`;
    if (grupy.has(g)) grupy.get(g).push(y); else grupy.set(g, [y]);
  });
  return Object.entries(czesci).map(([c, grupy]) => [c, [...grupy.values()]]).filter(([, l]) => l.length);
}
// główny brief bez raportu w bazie nie ma pola `pytania`
const pytaniaZ = (r) => (r && r.pytania) || [];
// Wpis w Historii: plakietka liczy tylko pytania, które dalej czekają, a przy zamkniętych stoi wynik i nie ma na co odpowiadać
function czekajacePytania(raporty, b) {
  if (!b) return raporty;
  const zBriefu = new Map([...b.ekrany, ...b.cisi].flatMap((e) => e.raporty).concat({ ...b.glowny, id: (b.glowny || {}).wpis }).map((r) => [r.id, r]));
  return raporty.map((r) => {
    const pytania = pytaniaZ(zBriefu.get(r.id)).filter((p) => p.stan !== "notatka");
    if (r.stan !== "decyzja" || !zBriefu.has(r.id)) return r;
    const losy = pytania.map((p) => ({ p, x: losPytania({ ...b, koniec: 1 }, ListaAkt.dane, p) }));
    const czeka = losy.filter(({ p, x }) => x.los === "czeka" || (["bez", "bez_odpowiedzi"].includes(x.los) && !b.archiwum) || (x.los === "niedokonczone" && (p.los || {}).stan === "wlasciciel"));
    return { ...r, losy, czeka, decyzje: czeka.length, stan: czeka.length ? "decyzja" : "info", zamkniete: losy.length > 0 && losy.every(({ x }) => ZAMKNIETE.includes(x.los)) };
  });
}
// „Zasada właściciela: „2026-12-01 · [hacker] Zapisujemy się…”” bez daty i adresata, jak ją powiedział
const slowaZasady = (z) => (/^[^„]*„(?:\d{4}-\d\d-\d\d\s*·\s*)?(?:\[[^\]]*\]\s*)?([\s\S]*)”$/.exec(z || "") || [null, z || ""])[1];
const jezykTekstu = (t) => (/[ąćęłńóśźż]/i.test(t) ? "pl" : /\b(?:the|and|is|of|to)\b/i.test(t) ? "en" : null);
const obcyJezyk = (t) => { const j = jezykTekstu(String(t || "")); return j && (j === "pl") !== isPL() ? j : null; };
// „HACKER” i „TRADER: ocena” w ekranie agenta: jego imię stoi już w nagłówku
function tytulRaportu(r) {
  const n = String(r.nazwa || "").trim(), agent = nazwaRaportu(r.profil).toLowerCase();
  if (!n || n.toLowerCase() === agent) return T("brief.z_rutyny");
  const bez = n.toLowerCase().startsWith(`${agent}: `) ? n.slice(agent.length + 2) : n;
  return bez.charAt(0).toUpperCase() + bez.slice(1);
}
// lista: dzień, w którym wolał zwykłą listę; otwarty: brief zaczęty w tej karcie przeglądarki (po odświeżeniu znowu wita gazeta)
const dniaBrief = { lista: null, otwarty: null };

// ------------------------------------------------------------------------------------------------- widok
const NieprzejrzaneAkt = ({ dni }) => dni.length > 0 && html`<p class="j-akt-nieprz"><span>${T("brief.nieprzejrzane")}</span>
  ${dni.slice(0, 5).map((dz) => html`<a key=${dz} class="j-link" data-brief=${dz} href=${Trasa.zbuduj(trasaBriefu(dz))}>${dzienKrotko(dz)}</a>`)}
  ${dni.length > 5 && html`<a class="j-link" href=${Trasa.zbuduj({ widok: "aktualizacje", dzien: dni[5] })}>${T("brief.wiecej", { n: dni.length - 5 })}</a>`}</p>`;

function PowitanieBriefu({ b, d, onStart, onLista }) {
  const dzis = b.dzien === kluczDnia(Date.now() / 1000);
  return html`<div class="j-brief-witaj">
    <img class="j-brief-jarvo" src=${JARVO_GAZETA.obraz} width=${JARVO_GAZETA.w} height=${JARVO_GAZETA.h} alt=""/>
    <h2>${dzis ? T("brief.pytanie") : T("brief.pytanie_z", { dzien: dzienWZdaniu(b.dzien) })}</h2>
    <p>${zdanieBriefu(b, d)}${b.brakuje.length > 0 && ` ${T(dzis ? "brief.brakuje" : "brief.brakowalo", { kto: b.brakuje.map(imieAgenta).join(", ") })}`}</p>
    <button type="button" class="j-btn j-btn-glowny" data-brief-start="" onClick=${onStart}>${b.krok > 0 ? T("brief.dokoncz", { n: Math.min(b.krok, b.ekrany.length) + 1, z: b.ekrany.length + 1 }) : T("brief.start")}</button>
    <button type="button" class="j-link" onClick=${onLista}>${T("brief.lista")}</button>
    <${NieprzejrzaneAkt} dni=${d.nieprzejrzane}/>
  </div>`;
}

// tekst raportu do czytania: „•” jako lista i bez napisu „SEDNO:”, a przy raporcie, który sedno ma już nad treścią, bez tej linii
const doCzytania = (tekst, bezSedna) => String(tekst || "").replace(bezSedna ? /^\s*SEDNO:[^\n]*\n*/ : /^\s*SEDNO:\s*/, "").replace(/^• ?/gm, "- ");
const Calosc = ({ tekst }) => html`<div class="j-rap-r-t"><${TrescMd} tekst=${ukladRaportu(tekst)} klasa="j-msg-t"/></div>`;
const Oryginal = ({ tekst }) => { const j = obcyJezyk(tekst); return j && html`<small class="j-oryg">${T(`brief.oryginal_${j}`)}</small>`; };
// pytania z raportu z losem, po częściach; wynik agenta raz pod wszystkimi pytaniami, na które odpisał naraz, zwinięty
const LosyPytan = ({ lista, profil, widziane = new Set() }) => grupyLosow(lista).map(([czesc, grupy]) => html`<section key=${czesc} class=${cx("j-brief-los", `is-${czesc}`)}><h3>${T(`brief.${czesc}`)}</h3>
  ${grupy.map((g, i) => { const kto = g[0].profil || profil, praca = (g.find(({ x }) => x.praca && x.praca.wynik) || g[0]).x.praca, zasady = g.map(({ x }) => x.zasada).filter((z) => z && !widziane.has(z) && widziane.add(z));
    return html`<div key=${i} class="j-brief-los-g"><ul>${g.map(({ p, x }, j) => html`<li key=${j}><p>${jezykAkt(p.tresc)}</p>
        ${czesc !== "bez_odpowiedzi" && html`<p class=${cx("j-brief-los-k", NIE_SKONCZONE.includes(x.los) && "is-otwarte")}><${Ikona} n=${ikonaLosu(x)} r=${14}/>${zdanieLosu(p, x, kto)}</p>`}
        ${x.wynik && html`<p>${jezykAkt(x.wynik)}</p>`}
        ${x.los === "niedokonczone" && ((x.sprawa || {}).co || []).map((t) => html`<p key=${t}>${t}</p>`)}</li>`)}</ul>
      ${zasady.map((z) => html`<p key=${z} class="j-brief-zasada">${T("brief.zasada", { z: slowaZasady(z) })}</p>`)}
      ${znanaPraca(praca) && (praca.wynik ? html`<details class="j-brief-wyn"><summary>${T(`akt.pr_${praca.stan}`, { kto: imieAgenta(praca.kto || kto), g: kiedyDokladnie(praca.do || praca.od) })}<span>${T("brief.wynik")}</span><${Ikona} n="down" r=${14}/></summary>
        <div class="j-akt-wynik"><${TrescMd} tekst=${praca.wynik} klasa="j-msg-t"/></div></details>` : g.some(({ x }) => x.los !== "oddane") && html`<${PracaAkt} praca=${praca} profil=${kto}/>`)}</div>`; })}</section>`);
const Notatki = ({ pytania }) => { const l = pytania.filter((p) => p.stan === "notatka"); return l.length > 0 && html`<h4 class="j-brief-not">${T("brief.notatki")}</h4><ul>${l.map((p, i) => html`<li key=${i}>${p.calosc}</li>`)}</ul>`; };
// raporty rutyn agenta: sedno od razu, pełny tekst po rozwinięciu w miejscu; `otwarty`: agent nie ma w briefie żadnej
// karty. Otwarte pytania stoją wyżej jako karty, więc pod raportem są tylko te, które już mają wynik.
const RaportyBriefu = ({ raporty, otwarty, b, d }) => raporty.length > 0 && html`<section class="j-brief-rap"><h3>${T("brief.raport", { n: raporty.length })}<${Oryginal} tekst=${raporty.map((r) => r.tekst).join(" ")}/></h3>
  ${raporty.map((r, i) => {
    const pytania = pytaniaZ(r), tekst = doCzytania(r.tekst, !!r.sedno).trim();
    const sedno = r.sedno && !pytania.some((p) => p.calosc === r.sedno) ? r.sedno : "";
    const naglowek = html`<span class="j-brief-rap-n"><b>${r.tytul || tytulRaportu(r)}</b><time datetime=${new Date(r.ts * 1000).toISOString()}>${kiedyDokladnie(r.ts)}</time></span>`;
    const opis = sedno && html`<span class="j-brief-rap-s">${sedno}</span>`;
    const lista = pytania.filter((p) => !p.powtorka).map((p) => ({ p, x: losPytania(b, d, p) }))
      .filter(({ p, x }) => !["otwarte", "notatka"].includes(x.los) && !(p.stan === "karta" && b.ekrany.some((e) => e.karty.some((m) => m.id === p.sprawa))));
    return html`<div key=${r.id}>
      ${tekst || pytania.some((p) => p.stan === "notatka") ? html`<details open=${!!otwarty && i === 0}>
        <summary>${naglowek}${opis}<span class="j-brief-rap-c"><span>${T("brief.czytaj")}</span><span>${T("rap.zwin")}</span><${Ikona} n="down" r=${14}/></span></summary>
        <div class="j-brief-rap-t">${tekst && html`<${Calosc} tekst=${tekst}/>`}<${Notatki} pytania=${pytania}/></div>
      </details>` : html`<div class="j-brief-rap-skrot">${naglowek}${opis}</div>`}
      <${LosyPytan} profil=${r.profil} lista=${lista}/></div>`;
  })}</section>`;

// praca, o której coś wiadomo: skończona zawsze, a trwająca tylko z ostatniej doby (stara bez końca nie kręci się w archiwum)
const znanaPraca = (p) => !!p && (p.stan === "gotowe" || p.stan === "blad" || Date.now() / 1000 - (p.od || 0) < 86400);
// karta z archiwum: treść z tamtego dnia, co odpowiedział i kiedy, co agent zrobił potem; bez przycisków, które coś zmieniają
function KartaZBriefu({ x, b, d }) {
  const { m } = x, zywa = zyweKarty(d).get(m.id);
  const czeka = !!zywa && zywa.g !== "w_toku" && zywa.k.pytania.some((p) => !p.odp && zyjePytanie(p));
  return html`<article class=${cx("j-akt", `is-${m.rodzaj}`)} data-sprawa=${m.id}>
    <header><time datetime=${new Date(m.zmieniona * 1000).toISOString()}>${kiedyDokladnie(m.zmieniona)}</time></header>
    <h3>${jezykAkt(m.tytul)}</h3>${m.tytul.pl === m.tytul.en && html`<${Oryginal} tekst=${m.pytania.map((p) => p.pl).join(" ") || m.tytul.pl}/>`}
    ${m.zdania.slice(0, 4).map((z, i) => html`<p key=${i} class="j-akt-z">${jezykAkt(z)}</p>`)}
    ${m.pytania.length > 0 && html`<div class="j-akt-pyt">${pytaniaKarty(b, { m }).map((p, i) => html`<div key=${i} class="j-akt-p">
      <p>${p.pytania.map(jezykAkt).join(" ")}</p>
      ${p.odp ? html`<p class=${cx("j-akt-odp", p.odp === "tak" && "is-tak")}><${Ikona} n=${p.odp === "tak" ? "check" : p.odp === "nie" ? "x" : "pen"} r=${16}/><b>${slowoAkt(p.pytania[0], p.odp)}</b>${p.at && html`<small>${kiedyDokladnie(p.at)}</small>`}</p>`
        : m.zamknieta ? html`<p class="j-brief-los-k"><${Ikona} n="check" r=${14}/>${T("brief.zamkniete", { kiedy: kiedyDokladnie(m.zamknieta.at) })}</p><p class="j-akt-z">${jezykAkt(m.zamknieta.wynik)}</p>`
        : html`<p class="j-akt-odp"><small>${T(czeka ? "brief.czeka_na_liscie" : "brief.bez_odpowiedzi")}</small></p>`}
      ${znanaPraca(p.praca) && html`<${PracaAkt} praca=${p.praca} profil=${m.profil}/>`}</div>`)}</div>`}
    ${ObrazekAkt({ link: m.link })}
    ${((m.link && !obrazekAkt(m.link)) || czeka) && html`<footer>${m.link && !obrazekAkt(m.link) && html`<${LinkAkt} link=${m.link} rodzaj="zwykly"/>`}
      ${czeka && html`<a class="j-btn j-btn-cichy" href=${Trasa.zbuduj({ widok: "aktualizacje" })}>${T("brief.odpowiedz")}</a>`}</footer>`}
  </article>`;
}

function EkranAgenta({ e, karta, b, d, zwiniete }) {
  const agent = useSklep((s) => s.agenci[e.profil]);
  const kiedy = Math.max(0, ...e.karty.map(({ m }) => m.zmieniona), ...e.raporty.map((r) => r.ts), ...e.niepewne.map((n) => n.ts));
  return html`<div class="j-brief-agent">
    <header class="j-brief-kto"><${Awatar} agent=${agent || { name: e.profil }} r=${48}/><div><h2 tabIndex="-1">${imieAgenta(e.profil)}</h2>${kiedy > 0 && html`<p>${kiedyDokladnie(kiedy)}</p>`}</div></header>
    ${e.karty.map(karta)}
    ${e.niepewne.length > 0 && html`<section class="j-brief-np"><h3>${T("brief.niepewne")}</h3>${e.niepewne.map((n) => html`<p key=${n.tekst}>${n.tekst}</p>`)}</section>`}
    <${RaportyBriefu} raporty=${e.raporty} otwarty=${!e.karty.length && !zwiniete} b=${b} d=${d}/>
  </div>`;
}

// polecenia, których nie ma przy żadnym raporcie na tej stronie, w kształcie pytań z losem
const samiBriefu = (b) => b.sami.map((z) => ({ profil: z.profil, p: { tresc: { pl: z.pytanie, en: z.pytanie } },
  x: losPytania(b, null, { ...z, stan: { zamkniete: "agent", bez_wyniku: "oddane" }[(z.los || {}).stan] || "otwarte" }) }));
const SamiBriefu = ({ lista }) => lista.length > 0 && html`<details class="j-brief-sami"><summary><${Ikona} n="right" r=${14}/><b>${T("brief.sami", { n: lista.length })}</b></summary><${Oryginal} tekst=${lista.map(({ p }) => p.tresc.pl).join(" ")}/>
  <${LosyPytan} lista=${lista}/></details>`;

// główny brief: zdania redaktora, potem pełna treść Jarva; na ekranach (`ekran`) także podsumowanie odpowiedzi
// `pytanie(k, nry)`: pytanie karty z przyciskami
function GlownyBrief({ b, d, ekran, pytanie }) {
  const g = b.glowny, jarvo = useSklep((s) => s.agenci.jarvo), dzis = b.dzien === kluczDnia(Date.now() / 1000);
  const pytania = pytaniaBriefu(b, d), odp = pytania.filter((p) => p.odp), czekaja = pytania.filter((p) => !p.odp && p.czeka);
  const plan = b.koniec ? [] : [...(g ? g.plan.map(jezykAkt) : []), ...odp.map(potemBriefu).filter(Boolean)].filter((t, i, l) => l.indexOf(t) === i).slice(0, 5);
  const zRaportu = pytaniaZ(g).map((p) => ({ p, x: losPytania(b, d, p) })), otwarte = zRaportu.filter(({ x }, i) => x.los === "otwarte" && zRaportu.findIndex((y) => y.x.k === x.k && y.x.nry && y.x.nry[0] === x.nry[0]) === i);
  const sami = samiBriefu(b), cisi = b.cisi.filter((c) => !c.raporty.some((r) => pytaniaZ(r).some((p) => p.stan === "otwarte")));
  const pilne = czekaja.map((p) => p.pytania[0]).filter((p) => p.termin).sort((x, y) => x.termin - y.termin)[0];
  return html`<div class="j-brief-gl">
    <header class="j-brief-kto"><${Awatar} agent=${jarvo || { name: "jarvo" }} r=${48}/><div><h2 tabIndex="-1">${T("brief.glowny")}</h2><p>Jarvo${g ? `, ${kiedyDokladnie(g.ts)}` : ""}</p></div></header>
    <div class="j-brief-tekst">${g ? g.zdania.map((z, i) => html`<p key=${i}>${jezykAkt(z)}</p>`) : html`<p>${T(dzis ? "brief.bez_glownego" : "brief.bez_glownego_dnia")}</p>`}
      ${pilne && html`<p>${T("brief.pilne", { co: jezykAkt(pilne), kiedy: terminAkt(pilne.termin) })}</p>`}</div>
    ${g && g.tekst && html`<section class="j-brief-cale"><h3>${T("brief.caly")}<${Oryginal} tekst=${g.tekst}/></h3><${Calosc} tekst=${doCzytania(g.tekst)}/><${Notatki} pytania=${pytaniaZ(g)}/>${g.mimo_to_czeka && html`<p class="j-brief-mimo"><${Ikona} n="alert" r=${14}/>${T("brief.mimo_to")}</p>`}</section>`}
    ${pytanie && otwarte.length > 0 && html`<section class="j-brief-czeka"><h3>${T("brief.czeka")}</h3>${otwarte.map(({ p, x }) => html`<div key=${kluczAkt(x.k, x.nry)}>${pytanie(x.k, x.nry)}
      ${x.k.zdania.slice(0, 1).map((z) => html`<p key=${z.pl} class="j-akt-z">${jezykAkt(z)}</p>`)}</div>`)}</section>`}
    <${LosyPytan} profil="jarvo" lista=${[...zRaportu.filter(({ x }) => x.los !== "otwarte" && x.los !== "notatka"), ...sami.filter(({ x }) => x.los === "niedokonczone")]}/>
    ${plan.length > 0 && html`<section><h3>${T("brief.plan")}</h3><ul>${plan.map((t) => html`<li key=${t}>${t}</li>`)}</ul></section>`}
    <${SamiBriefu} lista=${sami.filter(({ x }) => x.los !== "niedokonczone")}/>
    ${b.cisi.length > 0 && html`${cisi.length > 0 && html`<p class="j-brief-cisi">${T("brief.cisi", { kto: cisi.map((c) => imieAgenta(c.profil)).join(", ") })}</p>`}
      <${RaportyBriefu} raporty=${b.cisi.flatMap((c) => c.raporty.map((r) => ({ ...r, tytul: `${imieAgenta(c.profil)}: ${tytulRaportu(r)}` })))} b=${b} d=${d}/>`}
    ${ekran && html`<section class="j-brief-fin"><h2><${Ikona} n="check" r=${20}/>${dzis ? T("brief.to_wszystko") : T("brief.to_wszystko_z", { dzien: dzienWZdaniu(b.dzien) })}</h2>
      ${pytania.length > 0 && html`<p>${T("brief.odp", { n: odp.length, z: pytania.length })}${czekaja.length > 0 && ` ${T("brief.reszta")}`}</p>`}
      ${odp.length > 0 && html`<h3>${T("brief.odpowiedzi")}</h3><ul>${odp.map((o, i) => html`<li key=${i}>${o.pytania.map(jezykAkt).join(" ")} <b>${slowoAkt(o.pytania[0], o.odp)}</b>${o.at && html` <small>${kiedyDokladnie(o.at)}</small>`}</li>`)}</ul>`}</section>`}
  </div>`;
}

// Strona dnia w Historii zaczyna się od briefu: cały do przeczytania, najpierw główny, potem agent po agencie. Dzień sprzed
// zapisywania briefów ma same raporty, więc nie ma czego przejść jako ekrany.
function BriefDnia({ b }) {
  const d = useListaAkt(), z = { ...b, koniec: b.koniec || 1 }, ekrany = ekranyBriefu(z, null).slice(0, -1);
  return html`<section class="j-brief-dzien" aria-labelledby="brief-dnia-tytul">
    <header><div><h2 id="brief-dnia-tytul">${T("brief.dnia")}</h2>
      <p class=${cx("j-brief-stan", (b.koniec || b.archiwum) && "is-byl")}>${b.archiwum ? T("brief.z_archiwum") : b.koniec ? html`<${Ikona} n="check" r=${14}/>${T("brief.przejrzany", { kiedy: kiedyDokladnie(b.koniec) })}` : T("brief.nieprzejrzany")}</p></div>
      ${!b.archiwum && html`<${Przycisk} rodzaj=${b.koniec ? "zwykly" : "glowny"} data-brief-ekrany="" onClick=${() => Trasa.idz(trasaBriefu(b.dzien))}>${T(b.koniec ? "brief.przejdz" : "brief.otworz")}</${Przycisk}>`}</header>
    <${GlownyBrief} b=${z} d=${d}/>
    ${ekrany.map((e) => html`<${EkranAgenta} key=${e.profil} e=${e} b=${z} d=${d} zwiniete=${true} karta=${(x) => html`<${KartaZBriefu} key=${x.m.id} x=${x} b=${b} d=${d}/>`}/>`)}
    ${b.brakuje.length > 0 && html`<p class="j-brief-cisi">${T("brief.brakowalo", { kto: b.brakuje.map(imieAgenta).join(", ") })}</p>`}
  </section>`;
}

// `powitanie`: najpierw Jarvo z gazetą; przejrzany brief ogląda się od początku i bez zapisu miejsca
// `blad`: raporty briefu się nie wczytały, `onPonow` pyta o nie jeszcze raz
function Brief({ b, d, karta, pytanie, powitanie, blad, onPonow, onLista, onKoniec }) {
  const powtorka = useRef(!!b.koniec).current, ekrany = ekranyBriefu(b, d), ile = ekrany.length, wczytany = !!b.sami;
  const miejsce = powtorka ? 0 : Math.min(b.krok || 0, ile - 1);
  const [krok, setKrok] = useState(powitanie && !powtorka && dniaBrief.otwarty !== b.dzien ? -1 : miejsce);
  const tresc = useRef(null), dotyk = useRef(null), zapis = useRef(false);
  const [zapisuje, setZapisuje] = useState(false);
  const bladZapisu = useRef(null);
  const idz = async (n) => {
    if (zapis.current || n < 0 || (krok >= 0 && !wczytany)) return;
    if (!powtorka) {
      zapis.current = true; setZapisuje(true);
      if (bladZapisu.current !== null) {
        Komunikaty.zamknij(bladZapisu.current);
        bladZapisu.current = null;
      }
      try {
        const nr = ++odczytAkt;
        const lista = await api.aktualizacje.brief({ dzien: b.dzien, krok: Math.min(n, ile - 1), koniec: n >= ile });
        if (nr === odczytAkt) ustawListe(lista);
      } catch (e) {
        bladZapisu.current = Komunikaty.pokaz(e.tekst ? e.tekst() : String(e), { rodzaj: "blad" });
        return;
      } finally { zapis.current = false; setZapisuje(false); }
    }
    if (n >= ile) { onKoniec(); return; }
    dniaBrief.otwarty = b.dzien; setKrok(n);
  };
  const e = ekrany[krok];
  useEffect(() => {
    if (!tresc.current) return;
    tresc.current.scrollTop = 0;
    const h = tresc.current.querySelector("h2"); if (h && krok >= 0) h.focus({ preventScroll: true });
  }, [krok, wczytany]);
  useEffect(() => {
    const f = (ev) => {
      if (ev.defaultPrevented || ev.ctrlKey || ev.metaKey || ev.altKey || ev.target.closest("textarea, input, select, [role=menu]")) return;
      const naPrzycisku = ev.target.closest("button, a, summary");
      if (ev.key === "ArrowRight" || (ev.key === "Enter" && !naPrzycisku)) { ev.preventDefault(); idz(krok < 0 ? miejsce : krok + 1); }
      else if (ev.key === "ArrowLeft") { ev.preventDefault(); if (krok > 0) idz(krok - 1); }
    };
    document.addEventListener("keydown", f);
    return () => document.removeEventListener("keydown", f);
  }, [krok, ile, wczytany]);
  if (krok < 0) return html`<${PowitanieBriefu} b=${b} d=${d} onStart=${() => idz(miejsce)} onLista=${onLista}/>`;
  const gest = {
    onTouchStart: (ev) => { dotyk.current = ev.touches.length === 1 && !ev.target.closest("textarea, .j-rap-r-t, .j-akt-zr, .j-akt-wynik") ? [ev.touches[0].clientX, ev.touches[0].clientY] : null; },
    onTouchEnd: (ev) => {
      if (!dotyk.current) return;
      const x = ev.changedTouches[0].clientX - dotyk.current[0], y = ev.changedTouches[0].clientY - dotyk.current[1];
      dotyk.current = null;
      if (Math.abs(x) > 64 && Math.abs(x) > 1.8 * Math.abs(y)) { if (x < 0 && krok < ile - 1) idz(krok + 1); else if (x > 0 && krok > 0) idz(krok - 1); }
    },
  };
  return html`<div class="j-brief" ...${gest}>
    <div class="j-brief-postep" role="progressbar" aria-valuemin="1" aria-valuemax=${ile} aria-valuenow=${krok + 1} aria-label=${T("brief.ekran", { n: krok + 1, z: ile })}>
      ${ekrany.map((_, i) => html`<i key=${i} class=${i <= krok ? "is-byl" : ""}></i>`)}</div>
    <div class="j-brief-tresc" ref=${tresc} key=${krok}>${!wczytany ? (blad ? html`<${BladAkt} blad=${blad} onPonow=${onPonow}/>` : html`<${LadujeAkt}/>`) : e.glowny ? html`<${GlownyBrief} b=${b} d=${d} ekran=${true} pytanie=${pytanie}/>`
      : html`<${EkranAgenta} e=${e} b=${b} d=${d} karta=${karta}/>`}</div>
    <footer><${Przycisk} rodzaj="cichy" disabled=${zapisuje || krok === 0 || !wczytany} onClick=${() => idz(krok - 1)}>${T("brief.wstecz")}</${Przycisk}>
      <${Przycisk} rodzaj="glowny" disabled=${zapisuje || !wczytany} data-brief-dalej="" onClick=${() => idz(krok + 1)}>${T(krok === ile - 1 ? "brief.koniec" : "brief.dalej")}</${Przycisk}></footer>
  </div>`;
}
