// Teraz we flocie (góra widoku #/os, pakiet `osfloty`, docs/HQ.md „Kto, co, czym”). W pięć sekund widać, kto pracuje,
// nad czym, na czym i czy coś jest przeciążone (JARO 24.12: automat obwinił render Jarva, a procesor zajęły testy
// Operatora). Pasek serwera dzieli prawdziwe zużycie między prace, pod nim maszyny i urządzenia, na których ktoś pracuje
// (kto i od kiedy); reszta stoi w jednej linii „Bez pracy”, którą można rozwinąć (27.12). Niżej lista prac: to,
// na co czeka właściciel, potem od najcięższej. Procent to część całej maszyny, więc wiersze sumują się do paska.
// Dane: GET /flota/teraz co 5 s, tylko gdy widok jest na ekranie. Dotknięcie wiersza pokazuje szczegóły.

Object.assign(SLOWNIK.pl, {
  "ost.pracuja": { one: "Pracuje {n}", few: "Pracują {n}", many: "Pracuje {n}", other: "Pracuje {n}" },
  "ost.nikt": "Nikt teraz nie pracuje.", "ost.serwer": "Serwer",
  "ost.m_przeciazona": "przeciążony", "ost.m_pelna": "pracuje pełną parą", "ost.m_zajeta": "zajęty", "ost.m_wolna": "wolny",
  "ost.z_przeciazona": "Jarvo czeka na procesor.",
  "ost.z_pelna": "Jarvo ma pierwszeństwo i nie czeka.",
  "ost.z_zajeta": "Serwer jest zajęty.",
  "ost.najwiecej": "Najwięcej bierze {kto}: {ile}.", "ost.udzial": "Największy udział: {kto} ({ile}).",
  "ost.dostawca": "Dostawca serwera",
  "ost.z_wolna": "Serwer ma wolne miejsce.", "ost.z_bez_kogo": "Serwer pracuje, ale nie dla floty.",
  "ost.n_pelna": "pełna", "ost.n_zajeta": "zajęta", "ost.n_wolna": "wolna", "ost.n_spi": "śpi", "ost.n_niedostepna": "niedostępna", "ost.n_nieznana": "bez świeżego pomiaru",
  "ost.rezerwacja": "zarezerwowana",
  "ost.n_brak": "nikt z floty na niej nie pracuje", "ost.bez_pracy": "Bez pracy: {kto}", "ost.niedostepne": "Niedostępne: {kto}", "ost.nieznane": "Bez świeżego pomiaru: {kto}",
  "ost.maszyn": { one: "{n} maszyna", few: "{n} maszyny", many: "{n} maszyn", other: "{n} maszyny" }, "ost.w_pamieci": "w pamięci {ile}",
  "ost.czeka_w_tle": "czeka na swoje prace w tle", "ost.jednorazowa": "Jednorazowe polecenie", "ost.cpu": "{ile} CPU", "ost.n_zajete": "zajęte {ile}", "ost.czekasz": "czekasz na to", "ost.pytanie": "pyta Cię",
  "ost.po_pracy": "skończył, a jego procesy dalej działają", "ost.do": "jeszcze ok. {ile}",
  "ost.w_tle": { one: "{n} praca w tle, prawie nic nie bierze", few: "{n} prace w tle, prawie nic nie biorą", many: "{n} prac w tle, prawie nic nie biorą", other: "{n} pracy w tle, prawie nic nie biorą" },
  "ost.reszta": "Reszta serwera", "ost.silnik": "Panel i silnik Jarva", "ost.uslugi": "Usługi serwera", "ost.system": "System", "ost.zabrane": "Zabrane przez dostawcę serwera",
  "ost.zakonczone": "Ostatnio zakończone prace",
  "ost.pamiec": "Pamięć", "ost.procesor": "Procesor", "ost.gdzie": "Gdzie", "ost.model": "Model", "ost.zlecil": "Zlecił", "ost.od": "Od",
  "ost.programy": "Co dokładnie działa", "ost.rdzenie": "{ile} z {z} rdzeni", "ost.z_pamieci": "{ile} z {z}",
  "ost.usluga": "usługa serwera", "ost.stare": "Obraz sprzed {ile}. Panel go nie odświeża.", "ost.bez_pomiaru": "Na tym komputerze nie ma pomiaru zużycia.",
  "osf.dnia_sesje": "Podagenci i prace w tle", "osf.dnia_automaty": "Meldunki automatów", "osf.podagenci_prace": "Jego prace w tle",
});
Object.assign(SLOWNIK.en, {
  "ost.pracuja": { one: "{n} working", other: "{n} working" },
  "ost.nikt": "Nobody is working right now.", "ost.serwer": "Server",
  "ost.m_przeciazona": "overloaded", "ost.m_pelna": "running at full speed", "ost.m_zajeta": "busy", "ost.m_wolna": "free",
  "ost.z_przeciazona": "Jarvo is waiting for the CPU.",
  "ost.z_pelna": "Jarvo has priority and is not waiting.",
  "ost.z_zajeta": "The server is busy.",
  "ost.najwiecej": "{kto} takes the most: {ile}.", "ost.udzial": "Largest share: {kto} ({ile}).",
  "ost.dostawca": "Server provider",
  "ost.z_wolna": "The server has free capacity.", "ost.z_bez_kogo": "The server is busy, but not for the fleet.",
  "ost.n_pelna": "full", "ost.n_zajeta": "busy", "ost.n_wolna": "free", "ost.n_spi": "asleep", "ost.n_niedostepna": "unavailable", "ost.n_nieznana": "no recent reading",
  "ost.rezerwacja": "reserved",
  "ost.n_brak": "nobody from the fleet is using it", "ost.bez_pracy": "Idle: {kto}", "ost.niedostepne": "Unavailable: {kto}", "ost.nieznane": "No recent reading: {kto}",
  "ost.maszyn": { one: "{n} machine", other: "{n} machines" }, "ost.w_pamieci": "{ile} in memory",
  "ost.czeka_w_tle": "waiting for its background jobs", "ost.jednorazowa": "One-off command", "ost.cpu": "{ile} CPU", "ost.n_zajete": "{ile} used", "ost.czekasz": "you are waiting for this", "ost.pytanie": "asking you",
  "ost.po_pracy": "finished, but its processes are still running", "ost.do": "about {ile} left",
  "ost.w_tle": { one: "{n} background job using almost nothing", other: "{n} background jobs using almost nothing" },
  "ost.reszta": "Rest of the server", "ost.silnik": "Jarvo panel and engine", "ost.uslugi": "Server services", "ost.system": "System", "ost.zabrane": "Taken by the server provider",
  "ost.zakonczone": "Recently finished work",
  "ost.pamiec": "Memory", "ost.procesor": "CPU", "ost.gdzie": "Where", "ost.model": "Model", "ost.zlecil": "Requested by", "ost.od": "Since",
  "ost.programy": "What exactly is running", "ost.rdzenie": "{ile} of {z} cores", "ost.z_pamieci": "{ile} of {z}",
  "ost.usluga": "server service", "ost.stare": "This picture is {ile} old. The panel is not refreshing it.", "ost.bez_pomiaru": "Usage is not measured on this computer.",
  "osf.dnia_sesje": "Subagents and background jobs", "osf.dnia_automaty": "Automatic messages", "osf.podagenci_prace": "Its background jobs",
});

const OST_CO_MS = 5000, OST_STARY_S = 45, OST_DROBNA = 0.1, OST_STOI = 0.4;

// ------------------------------------------------------------------------------------------------- dane (czyste)
const ostLiczba = (x, po = 1) => x.toLocaleString(isPL() ? "pl-PL" : "en-GB", { minimumFractionDigits: po, maximumFractionDigits: po });
// rdzenie → część całej maszyny: 1,9 z 4 → „48%”
const ostProcent = (cpu, rdzenie) => {
  const p = (cpu || 0) / Math.max(1, rdzenie || 1) * 100;
  return p > 0 && p < 1 ? "<1%" : `${Math.round(p)}%`;
};
const ostPamiec = (b) => (b >= 1073741824 ? `${ostLiczba(b / 1073741824)} GB` : `${Math.round((b || 0) / 1048576)} MB`);

// Kolejność wierszy: pytanie do właściciela, praca, na którą czeka, potem od najcięższej, a przy równych od najstarszej;
// na końcu to, co zostało po skończonej pracy, i usługi.
function ostPorzadek(prace) {
  const waga = (p) => (p.stan === "pytanie" ? 0 : p.wlasciciel ? 1 : p.stan === "po_pracy" ? 3 : 2), c = (p) => Math.round((p.cpu || 0) * 100);
  return prace.slice().sort((a, b) => waga(a) - waga(b) || c(b) - c(a) || (a.od || 0) - (b.od || 0) || (a.id < b.id ? -1 : 1));
}
// Otwarty wiersz nie ucieka spod palca: kolejność stoi, nowe prace dochodzą na końcu.
function ostTrzymaj(prace, poprzednie) {
  const nr = new Map(poprzednie.map((p, i) => [p.id, i]));
  return prace.slice().sort((a, b) => (nr.has(a.id) ? nr.get(a.id) : 1e6) - (nr.has(b.id) ? nr.get(b.id) : 1e6));
}

// Programy w tle, które puścił podagent, to jego praca: jeden wiersz z sumą, a w szczegółach z osobna. Pomocnik z modelem
// pracuje sam, więc ma własny wiersz.
function ostZlacz(prace) {
  const wg = new Map(prace.map((p) => [p.id, { ...p }]));
  for (const p of prace) {
    const szef = p.rodzaj === "praca" && !p.model && String(p.rodzic || "").includes("/") && wg.get(p.rodzic);
    if (!szef) continue;
    wg.delete(p.id);
    szef.cpu = (szef.cpu || 0) + (p.cpu || 0);
    szef.pamiec = (szef.pamiec || 0) + (p.pamiec || 0);
    szef.gdzie = [...new Set([...(szef.gdzie || []), ...(p.gdzie || [])])];
    szef.prace = [...(szef.prace || []), p];
  }
  return [...wg.values()];
}

// Zasoby poza serwerem (maszyny z obrazu, telefony, komputer i pulpit z prac) → { zajete: [{id, nazwa, od, kto, m}], wolne }:
// zajęty ma na sobie pracę albo prawdziwe obciążenie, reszta nikomu nie zabiera wiersza.
function ostZasoby(d, prace) {
  const maszyny = ((d && d.maszyny) || []).filter((m) => m.id !== "serwer"), od = (d && d.zajete_od) || {};
  const znane = new Set(["serwer", ...maszyny.map((m) => m.id)]);
  const urzadzenia = [...new Set(prace.flatMap((p) => p.gdzie || []))].filter((g) => !znane.has(g));
  const zajete = [], wolne = [];
  for (const m of maszyny.concat(urzadzenia.map((id) => ({ id, nazwa: osfNazwaZasobu(id) })))) {
    const kto = prace.filter((p) => (p.gdzie || []).includes(m.id));
    if (kto.length || m.zarezerwowana || m.stan === "zajeta" || m.stan === "pelna") zajete.push({ id: m.id, nazwa: m.nazwa, od: od[m.id] || 0, kto, m });
    else wolne.push(m);
  }
  return { zajete, wolne };
}

// Obraz z serwera → { serwer, maszyny, prace, wTle, stoi, reszta }: praca w tle, która prawie nic nie bierze (tunel, most,
// podgląd), idzie do jednej zwiniętej linii, ale agent z modelem pracuje, choć myśli u dostawcy, a nie na procesorze.
// Rozmowa po turze, która tylko zajmuje pamięć, nie pracuje (`stoi`); panel, usługi i system to reszta serwera.
const ostZyje = (p) => p.stan === "pracuje" || p.stan === "pytanie";
function ostPodzial(d) {
  const wszystkie = (d && d.prace) || [], tlo = (p) => p.rodzaj === "tlo" || p.rodzaj === "system";
  const serwer = ((d && d.maszyny) || []).find((m) => m.id === "serwer") || null;
  const drobna = (p) => serwer && p.rodzaj === "praca" && !p.model && (p.cpu || 0) < OST_DROBNA && !(p.gdzie || []).some((g) => g !== "serwer");
  const stoi = (p) => serwer && p.rodzaj === "rozmowa" && p.stan === "po_pracy" && (p.cpu || 0) < OST_STOI;
  const prace = ostZlacz(wszystkie.filter((p) => !tlo(p) && !stoi(p)));
  return {
    serwer,
    maszyny: ((d && d.maszyny) || []).filter((m) => m.id !== "serwer"),
    prace: ostPorzadek(prace.filter((p) => !drobna(p))),
    wTle: prace.filter(drobna),
    stoi: wszystkie.filter(stoi).map((p) => ({ ...p, czeka: wszystkie.some((x) => ostZyje(x) && String(x.rodzic || "").split("/")[0] === p.id) })),
    reszta: wszystkie.filter(tlo),
  };
}

// nazwa pracy: podagent i praca w tle własną nazwą, rozmowa, zadanie i rutyna nazwą agenta
const ostJednorazowa = (p) => p.rodzaj === "usluga" && /^run-/.test(p.nazwa || "");
const ostNazwa = (p) => (ostJednorazowa(p) ? T("ost.jednorazowa") : p.rodzaj === "podagent" || p.rodzaj === "praca" || p.rodzaj === "usluga" ? p.nazwa
  : p.rodzaj === "tlo" || p.rodzaj === "system" ? T(`ost.${p.id}`) : osfAgent(p.agent) || p.nazwa);
// czyja: podagent stoi pod sesją, praca w tle pod tym, kto ją puścił („HarnessPi · Operator”)
function ostCzyja(p) {
  if (p.rodzaj === "usluga") return T("ost.usluga");
  if (p.rodzaj !== "podagent" && p.rodzaj !== "praca") return "";
  const puscil = String(p.rodzic || "").split("/")[1];
  return [puscil, osfAgent(p.agent)].filter(Boolean).join(" · ");
}
const ostGdzie = (g, maszyny) => {
  if (g === "serwer") return T("ost.serwer").toLowerCase();
  const m = (maszyny || []).find((x) => x.id === g);
  return m ? m.nazwa : osfNazwaZasobu(g);
};
const ostTrwa = (s) => osfTrwanie(s);

const ostKtoWinny = (p) => (ostCzyja(p) && p.rodzaj !== "usluga" ? `${ostNazwa(p)} (${ostCzyja(p)})` : ostNazwa(p));
// Porównujemy osobne pozycje, nie sumę szarego odcinka paska. Programy podagenta są już w jego wierszu.
function ostZdanie(s, prace, reszta) {
  if (s.stan === "wolna") return T("ost.z_wolna");
  const wiekszy = (n, p) => p.cpu > (n ? n.cpu : OST_DROBNA) ? p : n;
  const praca = prace.reduce(wiekszy, null);
  const winny = wiekszy(reszta.reduce(wiekszy, praca), { id: "dostawca", rodzaj: "tlo", cpu: s.zabrane });
  if (!winny) return T("ost.z_bez_kogo");
  const kto = ostKtoWinny(winny), ile = ostProcent(winny.cpu, s.rdzenie);
  return `${T(`ost.z_${s.stan}`)} ${T(winny === praca ? "ost.najwiecej" : "ost.udzial", { kto, ile })}`;
}

// ------------------------------------------------------------------------------------------------- widok
// stały kolor pracy: pierwszy wolny odcień, trzymany, dopóki praca jest na liście (nie skacze przy zmianie kolejności)
function useKolory(prace) {
  const mapa = useRef(new Map());
  const ids = new Set(prace.map((p) => p.id));
  for (const id of mapa.current.keys()) if (!ids.has(id)) mapa.current.delete(id);
  for (const p of prace) {
    if (mapa.current.has(p.id)) continue;
    const zajete = [...mapa.current.values()];
    let n = 0;
    while (n < 9 && zajete.includes(n)) n++;
    mapa.current.set(p.id, zajete.length < 9 ? n : mapa.current.size % 9);
  }
  return (id) => `var(--j-barwa-${mapa.current.get(id) ?? 9})`;
}

function OstSerwer({ s, prace, reszta, kolor }) {
  // rdzenie, których gospodarz maszyny teraz nie daje, nie są wolne, choć nikt z floty ich nie używa
  const r = s.rdzenie, ile = ostProcent((s.zajete || 0) + (s.zabrane || 0), r);
  const czesci = prace.filter((p) => (p.cpu || 0) >= 0.05).sort((a, b) => b.cpu - a.cpu);
  const tlo = reszta.concat(prace.filter((p) => (p.cpu || 0) < 0.05)).reduce((n, p) => n + (p.cpu || 0), s.zabrane || 0);
  return html`<div class=${cx("j-ost-serwer", `is-${s.stan}`)}>
    <p class="j-ost-s-g"><b>${T("ost.serwer")}</b><em>${T(`ost.m_${s.stan}`)}</em><strong>${ile}</strong></p>
    <div class="j-ost-pasek" role="img" aria-label=${`${T("ost.serwer")}: ${ile}`}>
      ${czesci.map((p) => html`<i key=${p.id} title=${`${ostNazwa(p)}: ${ostProcent(p.cpu, r)}`} style=${{ width: `${p.cpu / r * 100}%`, background: kolor(p.id) }}></i>`)}
      <i class="is-tlo" title=${`${T("ost.reszta")}: ${ostProcent(tlo, r)}`} style=${{ width: `${tlo / r * 100}%` }}></i>
      <span class="j-ost-limit" style=${{ left: `${(s.limit || 0.8) * 100}%` }}></span>
    </div>
    <p class="j-ost-zdanie" role="status">${ostZdanie(s, prace, reszta)}</p>
  </div>`;
}

// wiersz maszyny albo urządzenia, na którym ktoś pracuje: kto, od kiedy i jak bardzo je obciąża
function OstZasob({ z, teraz }) {
  const kto = [...new Set(z.kto.map(ostKtoWinny))];
  const zajete = z.m.stan === "niedostepna" || z.m.stan === "nieznana" ? T(`ost.n_${z.m.stan}`)
    : z.m.zarezerwowana && !kto.length ? T("ost.rezerwacja")
    : z.m.zajete != null && z.m.stan !== "spi" ? T("ost.n_zajete", { ile: ostProcent(z.m.zajete, z.m.rdzenie) }) : "";
  const od = z.od ? `${T("osf.od", { godz: Czas.godzina(z.od) })} · ${ostTrwa(teraz - z.od)}` : "";
  return html`<li class=${z.m.stan === "pelna" && "is-pelna"} data-zasob=${z.id}>
    <b>${z.nazwa}</b><em>${zajete}</em>
    <span>${[kto.slice(0, 3).join(", ") + (kto.length > 3 ? ` +${kto.length - 3}` : ""), od].filter(Boolean).join(" · ")}</span></li>`;
}

// rozmowa po turze jako pozycja linii „Bez pracy”: model następnej tury i pamięć; sesja, której podagenci pracują, czeka
const ostStoi = (p) => ({ id: p.id, nazwa: ostNazwa(p), czeka: p.czeka,
  opis: [p.czeka && T("ost.czeka_w_tle"), p.model && krotkiModel(p.model), T("ost.w_pamieci", { ile: ostPamiec(p.pamiec) })].filter(Boolean).join(" · ") });

// „Bez pracy: 4 maszyny, GPU 7900 XTX, Colab”: maszyny do ciężkiej pracy liczbą, reszta nazwą; niedostępna to nie wolna
function ostWolneTekst(wolne) {
  const zle = wolne.filter((m) => m.stan === "niedostepna"), stare = wolne.filter((m) => m.stan === "nieznana");
  const dobre = wolne.filter((m) => m.stan !== "niedostepna" && m.stan !== "nieznana" && !m.czeka);
  const ciezkie = dobre.filter((m) => m.ciezka), licz = ciezkie.length > 1;
  const reszta = (stoi) => dobre.filter((m) => !!m.opis === stoi && (!licz || !m.ciezka)).map((m) => m.nazwa);
  const nazwy = [...reszta(true), licz && T("ost.maszyn", { n: ciezkie.length }), ...reszta(false)].filter(Boolean);
  const tekst = [nazwy.length > 0 && T("ost.bez_pracy", { kto: nazwy.join(", ") }),
    stare.length > 0 && T("ost.nieznane", { kto: stare.map((m) => m.nazwa).join(", ") }),
    zle.length > 0 && T("ost.niedostepne", { kto: zle.map((m) => m.nazwa).join(", ") })].filter(Boolean).join(" · ");
  // sama sesja, która czeka na swoje prace w tle: linia zostaje, żeby dało się ją rozwinąć
  return tekst || wolne.filter((m) => m.czeka).map((m) => `${m.nazwa}: ${T("ost.czeka_w_tle")}`).join(" · ");
}
function OstWolne({ wolne }) {
  const [otwarte, setOtwarte] = useState(false);
  const tekst = ostWolneTekst(wolne);
  if (!tekst) return null;
  return html`<button type="button" class="j-ost-zwin" aria-expanded=${String(otwarte)} onClick=${() => setOtwarte(!otwarte)}>
      <${Ikona} n="right" r=${12}/><span>${tekst}</span></button>
    ${otwarte && html`<ul class="j-ost-wolne">${wolne.map((m) => html`<li key=${m.id}><b>${m.nazwa}</b><span>${m.opis || T(`ost.n_${m.stan || "brak"}`)}</span></li>`)}</ul>`}`;
}

function OstPelny({ p, r, maszyny, zadanie, id, teraz }) {
  const wiersz = (k, v) => v && html`<dt>${T(k)}</dt><dd>${v}</dd>`;
  const model = p.model ? [krotkiModel(p.model), p.poziom].filter(Boolean).join(" · ") : "";
  const rozmowa = p.watek_id ? Trasa.zbuduj({ widok: "watek", watek: p.watek_id }) : "";
  return html`<div class="j-osf-pelny" id=${id}>
    ${p.opis && html`<p class="j-ost-caly">${p.opis}</p>`}
    <dl class="j-osf-dane">
      ${r && wiersz("ost.procesor", `${ostProcent(p.cpu, r)}, ${T("ost.rdzenie", { ile: ostLiczba(p.cpu || 0), z: r })}`)}
      ${r && wiersz("ost.pamiec", ostPamiec(p.pamiec))}
      ${wiersz("ost.gdzie", (p.gdzie || []).map((g) => ostGdzie(g, maszyny)).join(", "))}
      ${wiersz("ost.model", model)}
      ${wiersz("ost.zlecil", p.zlecil ? osfKto(p.zlecil) : ostCzyja(p))}
      ${p.od && wiersz("ost.od", `${kluczDnia(p.od) === kluczDnia(Date.now() / 1000) ? "" : `${Czas.data(p.od)}, `}${Czas.godzina(p.od)}`)}
    </dl>
    ${p.prace && html`<h4 class="j-osf-h">${T("osf.podagenci_prace")}</h4>
      <ul class="j-ost-proc">${p.prace.map((x) => html`<li key=${x.id}><b>${[x.nazwa !== p.nazwa && x.nazwa, x.opis].filter(Boolean).join(": ")}</b>
        <span>${r ? `${ostProcent(x.cpu, r)} · ${ostPamiec(x.pamiec)}` : x.od && ostTrwa(teraz - x.od)}</span></li>`)}</ul>`}
    ${p.procesy && p.procesy.length > 0 && html`<h4 class="j-osf-h">${T("ost.programy")}</h4>
      <ul class="j-ost-proc">${p.procesy.map((x, i) => html`<li key=${i}><code>${x.polecenie}</code>${r && html`<span>${ostProcent(x.cpu, r)} · ${ostPamiec(x.pamiec)}</span>`}</li>`)}</ul>`}
    ${rozmowa && html`<p class="j-osf-akcje"><a class="j-link" href=${rozmowa}>${T("osf.otworz")} →</a></p>`}
    ${zadanie && html`<${OsfOdwolaj} w=${zadanie}/>`}
  </div>`;
}

function OstWiersz({ p, r, maszyny, kolor, teraz, otwarty, przelacz, zadanie }) {
  const id = `j-ost-p-${p.id.replace(/[^\w-]/g, "_")}`;
  const zostalo = p.do && p.do > teraz ? T("ost.do", { ile: ostTrwa(p.do - teraz) }) : "";
  const model = p.model ? krotkiModel(p.model) : "";
  // „serwer” przy każdym wierszu nic nie mówi: miejsce widać, gdy praca jest gdzie indziej
  const gdzie = (p.gdzie || []).filter((g) => g !== "serwer").map((g) => ostGdzie(g, maszyny)).join(", ");
  const meta = [ostCzyja(p), gdzie, p.od && ostTrwa(teraz - p.od), zostalo].filter(Boolean).join(" · ");
  const zastoj = zastojPodagenta(p, teraz);
  const opis = ostJednorazowa(p) ? ((p.procesy || [])[0] || {}).polecenie
    : p.stan === "po_pracy" && p.rodzaj !== "usluga" ? T("ost.po_pracy") : p.opis || p.teraz;
  const ile = r && (p.cpu || 0) / r >= 0.01 ? T("ost.cpu", { ile: ostProcent(p.cpu, r) }) : "";
  return html`<li class=${cx("j-ost-w", p.wlasciciel && "is-wlasciciel", p.stan === "pytanie" && "is-pytanie", otwarty && "is-otwarty")} data-praca=${p.id}>
    <button type="button" class="j-ost-l" aria-expanded=${String(otwarty)} aria-controls=${id} onClick=${() => przelacz(p.id)}>
      <i style=${{ background: (p.cpu || 0) >= 0.05 ? kolor(p.id) : undefined }} aria-hidden="true"></i>
      <b class="j-ost-kto">${ostNazwa(p)}${p.stan === "pytanie" ? html`<em>${T("ost.pytanie")}</em>` : p.wlasciciel && html`<em>${T("ost.czekasz")}</em>`}${zastoj && html`<em>${zastoj}</em>`}</b>
      <strong class=${cx("j-ost-ile", (p.cpu || 0) >= 0.8 && "is-duzo")}>${ile}</strong>
      ${opis && html`<span class="j-ost-op">${opis}</span>`}
      <span class="j-ost-meta">${model && html`<b title=${p.model}>${model}</b>`}${model && meta && " · "}${meta}</span>
    </button>
    ${otwarty && html`<${OstPelny} p=${p} r=${r} maszyny=${maszyny} zadanie=${zadanie} id=${id} teraz=${teraz}/>`}</li>`;
}

// Lista główna i rozwinięte tło trzymają kolejność niezależnie, tylko na czas czytania widocznych szczegółów.
function OstLista({ prace, wiersz }) {
  const [otwarte, setOtwarte] = useState(() => new Set());
  const poprzednie = useRef([]);
  const czyta = otwarte.size > 0 && prace.some((p) => otwarte.has(p.id));
  const lista = useMemo(() => czyta ? ostTrzymaj(prace, poprzednie.current) : prace, [prace, czyta]);
  useEffect(() => {
    poprzednie.current = lista;
    if (!otwarte.size) return;
    const widoczne = new Set(lista.filter((p) => otwarte.has(p.id)).map((p) => p.id));
    if (widoczne.size !== otwarte.size) setOtwarte(widoczne);
  }, [lista, otwarte]);
  const przelacz = useCallback((id) => setOtwarte((s) => { const n = new Set(s); if (n.has(id)) n.delete(id); else n.add(id); return n; }), []);
  return html`<ul class="j-osf-ul">${lista.map((p) => wiersz(p, otwarte.has(p.id), przelacz))}</ul>`;
}

// Obraz „teraz”; `dziala(true)`, gdy ma dane (widok nie powtarza wtedy prac w toku w liście dnia)
function OsfTeraz({ zadania, dziala }) {
  const [d, setD] = useState(null);
  const [wTle, setWTle] = useState(false);
  const teraz = useTeraz(OST_CO_MS, !!d);
  useEffect(() => {
    let zywy = true, t = 0;
    const krok = async () => {
      clearTimeout(t);
      if (document.visibilityState === "visible") {
        try {
          const n = await osfApi.teraz();
          if (zywy && n && n.at) setD({ ...n, odebrany: Date.now() / 1000 });
        } catch (_) { /* bez sieci zostaje ostatni obraz z informacją, sprzed ilu minut jest */ }
      }
      if (zywy) t = setTimeout(krok, OST_CO_MS);
    };
    krok();
    document.addEventListener("visibilitychange", krok);
    return () => { zywy = false; clearTimeout(t); document.removeEventListener("visibilitychange", krok); dziala(false); };
  }, []);
  // stary obraz (panel go nie odświeża albo nie odpowiada) nie zabiera z listy dnia prac w toku; zegar telefonu może iść
  // inaczej niż serwera
  const wiek = d ? d.teraz - d.at + Math.max(0, teraz - d.odebrany) : 0, swiezy = !!d && wiek <= OST_STARY_S;
  useEffect(() => { dziala(swiezy); }, [swiezy]);
  const o = useMemo(() => ostPodzial(d), [d]);
  const kolor = useKolory(o.prace.filter((p) => (p.cpu || 0) >= 0.05));
  if (!d) return null;
  const r = o.serwer && o.serwer.rdzenie;
  const wiersz = (p, otwarty, przelacz) => html`<${OstWiersz} key=${p.id} p=${p} r=${r} maszyny=${o.maszyny} kolor=${kolor} teraz=${teraz}
    otwarty=${otwarty} przelacz=${przelacz} zadanie=${p.zadanie && zadania.find((w) => w.id === p.zadanie)}/>`;
  const wszystkie = o.prace.concat(o.wTle), zasoby = ostZasoby(d, wszystkie), pracuje = o.prace.filter(ostZyje).length;
  return html`<section class="j-ost" aria-label=${T("osf.teraz")}>
    ${!swiezy && html`<p class="j-ost-stare" role="alert">${T("ost.stare", { ile: ostTrwa(wiek) })}</p>`}
    ${o.serwer ? html`<${OstSerwer} s=${o.serwer} prace=${wszystkie} reszta=${o.reszta.concat(o.stoi)} kolor=${kolor}/>`
      : html`<p class="j-ost-zdanie">${T("ost.bez_pomiaru")}</p>`}
    ${zasoby.zajete.length > 0 && html`<ul class="j-ost-maszyny">${zasoby.zajete.map((z) => html`<${OstZasob} key=${z.id} z=${z} teraz=${teraz}/>`)}</ul>`}
    <h2 class="j-osf-sekcja">${pracuje ? T("ost.pracuja", { n: pracuje }) : T("ost.nikt")}</h2>
    <${OstLista} prace=${o.prace} wiersz=${wiersz}/>
    ${o.wTle.length > 0 && html`<button type="button" class="j-ost-zwin" aria-expanded=${String(wTle)} onClick=${() => setWTle(!wTle)}>
      <${Ikona} n="right" r=${12}/>${T("ost.w_tle", { n: o.wTle.length })}</button>
      ${wTle && html`<${OstLista} prace=${o.wTle} wiersz=${wiersz}/>`}`}
    <${OstWolne} wolne=${o.stoi.map(ostStoi).concat(zasoby.wolne)}/>
    ${o.serwer && html`<dl class="j-ost-reszta"><dt>${T("ost.reszta")}</dt>
      ${o.reszta.map((p) => html`<dd key=${p.id}>${ostNazwa(p)} <b>${ostProcent(p.cpu, r)}</b></dd>`)}
      ${(o.serwer.zabrane || 0) / r >= 0.01 && html`<dd>${T("ost.zabrane")} <b>${ostProcent(o.serwer.zabrane, r)}</b></dd>`}
      <dd>${T("ost.pamiec")} <b>${T("ost.z_pamieci", { ile: ostPamiec(o.serwer.pamiec_zajeta), z: ostPamiec(o.serwer.pamiec_razem) })}</b></dd></dl>`}
  </section>`;
}
