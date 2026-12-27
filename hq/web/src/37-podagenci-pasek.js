// Pasek nad kompozytorem rozmowy omp (pakiet „podagenci”, wejście w rdzeniu: PasekPodagentow w 37-podagenci.js). Lista
// rozwija się nad pasek. Najbliżej niego subagenci: podagenci sesji i osobne agenty (serwer: hq_podagenci_omp.rs, hq_prace_w_tle.rs), każdy z pełną
// nazwą, modelem i wysiłkiem, zdaniem ze zlecenia, tym, co robi teraz, krokami, kosztem i czasem. Nad nimi w jednej
// zwiniętej linii procesy w tle (budowa, tunel, most, podgląd) i zaplanowane; nie liczą się do pracujących. 24.12
// właściciel: „co to są ci agenci, nie pokazują się, jakie to modele, co robią?”. Wiersz otwiera kroki i wiadomości
// agenta, a przy pomocniku innym narzędziem i kolejce zlecenie, kroki z logu i odpowiedź w tym samym układzie (27.12). Zegar tyka tylko przy otwartej liście, podgląd czyta się tylko dla otwartego
// wiersza i tylko po zmianie.

Object.assign(SLOWNIK.pl, {
  "pod.pracuje": { one: "{n} subagent pracuje", few: "{n} subagentów pracuje", many: "{n} subagentów pracuje", other: "{n} subagenta pracuje" },
  "pod.procesy": { one: "{n} proces w tle", few: "{n} procesy w tle", many: "{n} procesów w tle", other: "{n} procesu w tle" },
  "pod.zaplanowane": "Zaplanowane",
  "pod.lista": "Prace: {nazwa}", "pod.mysli": "myśli", "pod.czeka": "czeka na wynik",
  "pod.zwin": "Zwiń",
  "pod.zadania": { one: "{n} zadanie", few: "{n} zadania", many: "{n} zadań", other: "{n} zadania" },
  "pod.gotowe": { one: "{n} gotowe", few: "{n} gotowe", many: "{n} gotowych", other: "{n} gotowego" },
  "pod.pomoc": { one: "{n} wymaga pomocy", few: "{n} wymagają pomocy", many: "{n} wymaga pomocy", other: "{n} wymaga pomocy" },
  "pod.blokada": { one: "{n} zablokowane", few: "{n} zablokowane", many: "{n} zablokowanych", other: "{n} zablokowanego" },
  "pod.blad": { one: "{n} nieudane", few: "{n} nieudane", many: "{n} nieudanych", other: "{n} nieudanego" },
  "pod.trwa": "{n} w toku", "pod.kolejka": "{n} w kolejce", "pod.odczyt": "sprawdzam stan ({n})",
  "pod.przerwana": { one: "{n} zatrzymane", few: "{n} zatrzymane", many: "{n} zatrzymanych", other: "{n} zatrzymanego" },
  "pod.powrot": "Wróć do zadań", "pod.inne": "Inne zlecenia",
  "pod.st_czeka": "zaplanowane", "pod.log_pusty": "Jeszcze nic nie napisano.", "pod.zlecenie": "Zlecenie", "pod.wiadomosc": "Wiadomość",
  "pod.bez_odpowiedzi": "Jeszcze bez odpowiedzi: pomocnik oddaje ją w całości na końcu.", "pod.linia": "{plik}, linia {n}: {tekst}",
  "pod.jsonl": { one: "Dane JSONL: {n} wiersz", few: "Dane JSONL: {n} wiersze", many: "Dane JSONL: {n} wierszy", other: "Dane JSONL: {n} wiersza" },
  "pod.bez_podgladu": "Nie wczytano podglądu.", "pod.pusto": "Agent dopiero zaczyna.",
  "pod.razem": "Od początku: {ile}",
  "pod.zuzycie": "Nowe tokeny {we}, z pamięci {pam}, odpowiedzi {wy}. Koszt w cenach API to równoważnik, przy subskrypcji nie jest rachunkiem.",
});
Object.assign(SLOWNIK.en, {
  "pod.pracuje": { one: "{n} subagent working", other: "{n} subagents working" },
  "pod.procesy": { one: "{n} background process", other: "{n} background processes" },
  "pod.zaplanowane": "Scheduled",
  "pod.lista": "Jobs: {nazwa}", "pod.mysli": "thinking", "pod.czeka": "waiting for a result",
  "pod.zwin": "Collapse",
  "pod.zadania": { one: "{n} task", other: "{n} tasks" },
  "pod.gotowe": { one: "{n} done", other: "{n} done" }, "pod.pomoc": { one: "{n} needs help", other: "{n} need help" },
  "pod.blokada": { one: "{n} blocked", other: "{n} blocked" }, "pod.blad": { one: "{n} failed", other: "{n} failed" },
  "pod.trwa": "{n} in progress", "pod.kolejka": "{n} queued", "pod.odczyt": "checking status ({n})", "pod.przerwana": { one: "{n} stopped", other: "{n} stopped" },
  "pod.powrot": "Back to tasks", "pod.inne": "Other assignments",
  "pod.st_czeka": "scheduled", "pod.log_pusty": "Nothing written yet.", "pod.zlecenie": "Task", "pod.wiadomosc": "Message",
  "pod.bez_odpowiedzi": "No answer yet: the helper delivers it in one piece at the end.", "pod.linia": "{plik}, line {n}: {tekst}",
  "pod.jsonl": { one: "JSONL data: {n} line", other: "JSONL data: {n} lines" },
  "pod.bez_podgladu": "Preview not loaded.", "pod.pusto": "The agent is just starting.",
  "pod.razem": "Since the start: {ile}",
  "pod.zuzycie": "New tokens {we}, cached {pam}, output {wy}. Cost at API prices is an equivalent, not a bill on a subscription.",
});

// narzędzia omp słowem (ostatnia czynność); nieznane zostają nazwą narzędzia
const NARZEDZIA_PODAGENTA = {
  bash: ["terminal", "terminal"], read: ["czyta", "reading"], edit: ["edytuje", "editing"], ast_edit: ["edytuje", "editing"],
  write: ["zapisuje", "writing"], grep: ["szuka w plikach", "searching files"], glob: ["szuka plików", "finding files"],
  find: ["szuka plików", "finding files"], eval: ["liczy", "evaluating"], task: ["zleca podagentom", "delegating"],
  wait: ["czeka", "waiting"], web_search: ["szuka w sieci", "searching the web"], fetch: ["czyta stronę", "fetching"],
  lsp: ["lsp", "lsp"], browser: ["przeglądarka", "browser"], ask: ["pyta", "asking"], todo_write: ["plan", "plan"],
};
const PODGLAD_CO_MS = 2000, DZIENNIK_CO_S = 5;

// napis paska: subagenci, bez nich procesy w tle, a bez jednych i drugich to, co czeka na swoją godzinę
function naglowekPaska(lista) {
  const n = pracujacychPodagentow(lista), procesy = lista.filter((p) => p.stan === "pracuje").length - n;
  return n ? T("pod.pracuje", { n }) : procesy ? T("pod.procesy", { n: procesy }) : T("pod.zaplanowane");
}

// co robi teraz: program postęp z logu; agent narzędzie w toku, „myśli” między narzędziami, a po swojej turze
// czeka na własne prace
function czynnoscPodagenta(p) {
  if (p.teraz) return p.teraz;
  if (p.rodzaj === "program") return "";
  if (p.stan === "pracuje" && p.faza === "czeka") return T("pod.czeka");
  if (p.stan === "pracuje" && p.faza !== "narzedzie") return T("pod.mysli");
  const n = NARZEDZIA_PODAGENTA[p.narzedzie];
  return n ? L(n[0], n[1]) : String(p.narzedzie || "").replace(/^mcp__/, "").replace(/_/g, " ");
}

// „Opus 5.6 · high”; nieznany model to pusty napis
const modelPodagenta = (p) => (p.model ? [krotkiModel(p.model), p.poziom].filter(Boolean).join(" · ") : "");

// kroki i koszt w jednej linii: „12 kroków · $0.84”; tokeny są w dymku
const zuzyciePodagenta = (p) => [p.kroki > 0 && T("os.kroki", { n: p.kroki }),
  p.zuzycie && p.zuzycie.koszt >= 0.01 && `$${p.zuzycie.koszt.toFixed(2)}`].filter(Boolean).join(" · ");
const opisZuzycia = (z) => (z ? T("pod.zuzycie", { we: krotkoTokeny(z.wejscie), pam: krotkoTokeny(z.pamiec), wy: krotkoTokeny(z.wyjscie) }) : "");
// podagent z dalszym zleceniem: wiersz liczy bieżące, a dymek czasu wszystko od jego powstania
const opisRazem = (p, teraz) => (p.razem && p.razem.od ? T("pod.razem", { ile: [czasPracy(teraz - p.razem.od), zuzyciePodagenta(p.razem)].filter(Boolean).join(" · ") }) : "");

// czas pracy w sekundach; bez czasu startu null
const czasPodagenta = (p, teraz) => (p.od ? Math.max(0, teraz - p.od) : null);

const idPodagenta = (p) => p.id || `p.${p.nazwa}`;
const maPodglad = (p) => !p.rodzaj || !!p.podglad;

function PozycjaPodgladu({ x, watek, zywe, pierwsza }) {
  if (x.rodzaj === "wlasciciel") {
    return html`<details class="j-po-zl"><summary>${T(pierwsza ? "pod.zlecenie" : "pod.wiadomosc")}</summary>
      <${TrescMd} tekst=${x.tekst} klasa="j-msg-t"/></details>`;
  }
  if (x.rodzaj !== "agent" && x.rodzaj !== "kroki") return html`<p class="j-msg-sys">${x.tekst}</p>`;
  return html`<div class="j-po-tura">
    ${x.kroki && x.kroki.length > 0 && html`<${PracaTury} kroki=${x.kroki} szczegoly=${true} zywe=${zywe && x.rodzaj === "kroki"} watek=${watek} agent="s:"/>`}
    ${x.tekst && html`<time class="j-msg-wt">${Czas.godzina(x.ts)}</time><${TrescMd} tekst=${x.tekst} klasa="j-msg-t"/>`}</div>`;
}

// ------------------------------------------------------------------------------------------------- pomocnik i kolejka
const KROK_LOGU = /^\[?(?:(\d{4})-(\d\d)-(\d\d)[T ]|(\d\d)\.(\d\d)(?:\.\d{2,4})?\s+)?(\d\d):(\d\d)(?::(\d\d))?(?:[.,]\d+)?(Z|[+-]\d\d:?\d\d)?\]?\s+(\S.*)$/;
const BLAD_POWLOKI = /^(?:\S*\/)?([\w.-]+): (?:line|linia|wiersz) (\d+): (.+)$/;
const DOPISEK_POMOCNIKA = /^Każdy wynik pomocnika przejrzyj i sprawdź biegiem/;
const KONIEC_POMOCNIKA = /^Pomocnik „.+” (?:skończył|stanął) .*?(?:kod (\d+)|\(kod (\d+)\))/;

// Log → kroki takie jak u podagenta: wiersz z godziną to krok, a to, co program wypisał po nim, jest w jego szczegółach.
// Błąd powłoki i koniec pomocnika mają własny krok; ogon odpowiedzi w meldunku pomija się, bo odpowiedź stoi pod krokami.
// `od`: pomocnik pisze do wspólnego logu kolejki, więc wcześniejsze kroki nie są jego. Log bez kroków: pusta lista.
function krokiLogu(tekst, od = 0, teraz = Date.now() / 1000) {
  const kroki = [], rok = new Date(teraz * 1000).getFullYear();
  let ts = 0, ogon = false;
  const krok = (o) => { kroki.push({ kid: `l${kroki.length}`, narzedzie: "log", ts, czas_ms: 0, wiersze: [], ...o }); ogon = false; };
  for (const w of String(tekst || "").split("\n")) {
    const g = KROK_LOGU.exec(w), b = !g && BLAD_POWLOKI.exec(w), k = !g && !b && KONIEC_POMOCNIKA.exec(w);
    if (g) {
      const dzis = new Date((ts || teraz) * 1000);
      const d = g[1] ? new Date(+g[1], g[2] - 1, +g[3]) : g[4] ? new Date(rok, g[5] - 1, +g[4]) : new Date(dzis.getFullYear(), dzis.getMonth(), dzis.getDate());
      // pełna data ze strefą („…T05:30:05Z”) to chwila, a nie godzina na zegarze tego komputera
      const zeStrefa = g[1] && g[9] ? Date.parse(`${g[1]}-${g[2]}-${g[3]}T${g[6]}:${g[7]}:${g[8] || "00"}${g[9].replace(/^([+-]\d\d)(\d\d)$/, "$1:$2")}`) : NaN;
      ts = (Number.isNaN(zeStrefa) ? d.setHours(+g[6], +g[7], +(g[8] || 0)) : zeStrefa) / 1000;
      if (ts > teraz + 86400) ts = new Date(ts * 1000).setFullYear(rok - 1) / 1000;     // grudzień czytany w styczniu
      krok({ ts, verb: g[10], blad: /\bkod [1-9]|\bexit(?: code)? [1-9]/.test(g[10]) });
    } else if (b) krok({ verb: T("pod.linia", { plik: b[1], n: b[2], tekst: b[3] }), blad: true });
    else if (k) krok({ verb: w.trim(), blad: +(k[1] || k[2]) > 0 });
    else if (DOPISEK_POMOCNIKA.test(w)) ogon = false;
    else if (/^Ogon odpowiedzi:/.test(w)) ogon = true;
    else if (!ogon && w.trim() && kroki.length) kroki[kroki.length - 1].wiersze.push(w);
  }
  // przed pierwszą godziną: chwila pierwszego kroku, który ją ma
  const pierwszy = (kroki.find((x) => x.ts) || { ts: od }).ts;
  // godzina bez sekund: krok z tej samej minuty co start pomocnika jest już jego
  return kroki.map((x) => (x.ts ? x : { ...x, ts: pierwszy })).filter((x) => x.ts >= Math.floor((od || 0) / 60) * 60)
    .map(({ wiersze, ...x }) => (wiersze.length ? { ...x, podglad: wiersze.join("\n") } : x));
}

// Odpowiedź → [{ md } | { jsonl, n }]: wiersze JSON jeden pod drugim (w płotku albo bez) to dane dla programu, a nie treść.
function czesciOdpowiedzi(tekst) {
  const czesci = [], wiersze = String(tekst || "").split("\n");
  const json = (w) => /^\s*\{".*\}\s*$/.test(w || ""), plotek = (w) => /^\s*```/.test(w || "");
  let md = [];
  const zamknij = () => { if (md.join("").trim()) czesci.push({ md: md.join("\n").trim() }); md = []; };
  for (let i = 0; i < wiersze.length; i++) {
    if (!json(wiersze[i])) { md.push(wiersze[i]); continue; }
    let j = i;
    while (j < wiersze.length && json(wiersze[j])) j++;
    const wPlotku = plotek(md[md.length - 1]) && plotek(wiersze[j]);
    if (j - i < 2 && !wPlotku) { md.push(wiersze[i]); continue; }
    if (wPlotku) md.pop();
    zamknij();
    czesci.push({ jsonl: wiersze.slice(i, j).join("\n"), n: j - i });
    i = wPlotku ? j : j - 1;
  }
  zamknij();
  return czesci;
}

function PodgladPomocnika({ d, p, watek, zywe }) {
  // ostatni krok trwającej pracy tyka jak u podagenta
  const kroki = useMemo(() => krokiLogu(d.tekst, d.od).map((k, i, l) => (zywe && i === l.length - 1 ? { ...k, czas_ms: null } : k)), [d, zywe]);
  const odp = d.odpowiedz, czesci = useMemo(() => czesciOdpowiedzi(odp && odp.tekst), [d]);
  const zlecenie = d.zlecenie || (d.polecenie && `${[p.nazwa, p.opis].filter(Boolean).join(": ")}\n\n\`\`\`\n${d.polecenie}\n\`\`\``);
  // program bez godzin w logu (budowa, pomiar) zostaje logiem
  const log = !kroki.length && !odp && (d.tekst.trim() || T("pod.log_pusty"));
  return html`${zlecenie && html`<details class="j-po-zl"><summary>${T("pod.zlecenie")}</summary><${TrescMd} tekst=${zlecenie} klasa="j-msg-t"/></details>`}
    ${kroki.length > 0 && html`<${PracaTury} kroki=${kroki} szczegoly=${true} zywe=${zywe} watek=${watek} agent="s:"/>`}
    ${log && html`<pre class="j-po-log">${log}</pre>`}
    ${odp && !czesci.length && html`<p class="j-krok-sz-n">${T("pod.bez_odpowiedzi")}</p>`}
    ${czesci.length > 0 && html`<div class="j-po-tura">${odp.nazwa && html`<p class="j-po-odp">${odp.nazwa}</p>`}
      ${czesci.map((c, i) => (c.md ? html`<${TrescMd} key=${i} tekst=${c.md} klasa="j-msg-t"/>`
        : html`<details key=${i} class="j-po-zl"><summary>${T("pod.jsonl", { n: c.n })}</summary><pre class="j-po-log">${c.jsonl}</pre></details>`))}</div>`}`;
}

// Kroki i wiadomości agenta albo koniec logu. Odczyt po otwarciu i po zmianie wiersza, najwyżej co 2 s; dziennik
// jednostki bez pliku logu i log pomocnika nie zmieniają wiersza, więc czyta się je co 5 s (`tyk`).
function PodgladPracy({ watek, p, tyk }) {
  const id = idPodagenta(p);
  const [d, setD] = useState(null);
  const ost = useRef(0);
  const slad = [p.stan, p.faza, p.narzedzie, p.kroki, p.teraz, tyk].join("|");
  useEffect(() => {
    const t = setTimeout(() => {
      ost.current = Date.now();
      api.rozmowy.praca(watek, id).then(setD, () => setD((s) => s || { rodzaj: "blad" }));
    }, Math.max(0, ost.current + PODGLAD_CO_MS - Date.now()));
    return () => clearTimeout(t);
  }, [watek, id, slad]);
  const pozycje = useMemo(() => (d && d.pozycje ? Os.widok(d.pozycje, []) : []), [d]);
  const zywe = p.stan === "pracuje";
  const przewin = useKoniecKroku(d);
  // otwarty wiersz, który nie mieści się w liście, staje nagłówkiem tuż pod belką (27.12: przewijał się do końca podglądu
  // i nagłówek znikał pod „Zwiń”); bez scrollIntoView, który ruszyłby całą aplikację
  useEffect(() => {
    const el = przewin.ref.current, l = d && el.closest(".j-po-l");
    // gotową odpowiedź pomocnika czyta się od góry, a nie od jej ostatnich wierszy
    if (d && d.odpowiedz && d.odpowiedz.tekst) el.scrollTop = 0;
    if (!l) return;
    const w = el.closest("li").getBoundingClientRect(), widac = l.getBoundingClientRect();
    if (w.top < widac.top || w.bottom > widac.bottom) l.scrollTop += w.top - widac.top;
  }, [!!d]);
  if (!d || d.rodzaj === "blad") {
    return html`<p class="j-po-p j-krok-sz-n" role="status" ref=${przewin.ref}>${d ? T("pod.bez_podgladu") : html`<${Spinner}/> ${T("krok.wczytuje")}`}</p>`;
  }
  if (d.rodzaj === "log") return html`<div class="j-po-p" ...${przewin}><${PodgladPomocnika} d=${d} p=${p} watek=${watek} zywe=${zywe}/></div>`;
  return html`<div class="j-po-p" ...${przewin}>${pozycje.length ? pozycje.map((x, i) => html`<${PozycjaPodgladu} key=${x.id} x=${x} watek=${watek}
    zywe=${zywe && i === pozycje.length - 1} pierwsza=${i === 0}/>`) : html`<p class="j-krok-sz-n">${T("pod.pusto")}</p>`}</div>`;
}

// Hermes: identyfikator karty przeżywa ponowienie; podagent w tle ma numer tylko w obrębie delegacji.
const STAN_PODAGENTA = { completed: ["gotowe", "done"], interrupted: ["przerwane", "interrupted"], failed: ["błąd", "failed"],
  error: ["błąd", "error"], timeout: ["za długo", "timed out"], cancelled: ["anulowane", "cancelled"], stopped: ["zatrzymane", "stopped"] };

function zadaniaZespolu(grupa, karty, delegacje) {
  const lista = grupa.karty.map((x) => {
    const id = x.karta.task_id, k = kartaZadania(x, karty[id]) || x.karta, etap = k.etap;
    const stan = !etap ? "odczyt" : etap === "czeka" ? "kolejka"
      : etap === "gotowe" || etap === "przerwana" ? etap : etap === "porzucona" ? "blad" : etap === "zablokowana"
      ? (k.pytanie ? "pomoc" : "blokada") : "pracuje";
    const koniec = k.koniec || (stan !== "pracuje" && stan !== "kolejka" && stan !== "odczyt" && k.ostatnio);
    const teraz = stan === "gotowe" ? bezZnakowMd(k.podsumowanie || x.wynik) : stan === "pracuje" ? terazKarty(k) : powodKarty(k);
    return { id, x, stan, nazwa: nazwaAgenta(k.agent || x.karta.agent), opis: tytulKarty(k.tytul || x.karta.tytul || x.tekst),
      etap: etap ? opisEtapu(k) : L("Wczytuję…", "Loading…"),
      od: stan === "pracuje" ? k.od : null,
      czas_s: k.czeka_od ? k.czas_pracy : k.od && koniec ? Math.max(0, koniec - k.od) : null,
      teraz: teraz || "" };
  });
  for (const d of delegacje) {
    if (!grupa.pidy.includes(d.przebieg_id)) continue;
    for (const z of d.zadania) {
      const stan = z.stan === "completed" ? "gotowe" : z.koniec ? "blad" : "pracuje";
      const [pl, en] = STAN_PODAGENTA[z.stan] || (z.koniec ? [z.stan, z.stan] : ["pracuje", "working"]);
      lista.push({ id: `${d.id}:${z.nr}`, did: d.id, z, stan, etap: L(pl, en),
        nazwa: z.etykieta || L(`Podagent ${z.nr + 1}`, `Subagent ${z.nr + 1}`), opis: z.cel || d.cel_wspolny,
        od: !z.koniec && d.start, czas_s: z.czas_s, kroki: z.narzedzia,
        teraz: z.koniec ? bezZnakowMd(z.wynik) : terazKarty(z) || L("zaczyna…", "starting…") });
    }
  }
  return lista;
}

// Kolor grupy mówi jej najpilniejszy stan: błąd, czekanie na właściciela, przeszkoda, praca, a gdy nic nie trwa, wynik.
// Klasa stanu jest ta sama co u rozmówcy (praca zleconego zadania to „w tle”), więc czerwień zostaje błędom.
const PILNOSC_ZADAN = ["blad", "pomoc", "blokada", "pracuje", "kolejka", "odczyt", "gotowe", "przerwana"];
const klasaZadania = (stan) => `is-${stan === "pracuje" ? "w_tle" : stan}`;
const klasaZadan = (lista) => klasaZadania(PILNOSC_ZADAN.find((s) => lista.some((p) => p.stan === s)));

function naglowekZadan(lista) {
  const ile = { pracuje: 0, kolejka: 0, gotowe: 0, przerwana: 0, pomoc: 0, blokada: 0, blad: 0, odczyt: 0 };
  for (const p of lista) ile[p.stan]++;
  const stany = Object.keys(ile).filter((s) => ile[s]).map((s) => T(`pod.${s === "pracuje" ? "trwa" : s}`, { n: ile[s] }));
  return `${T("pod.zadania", { n: lista.length })}: ${stany.join(", ")}`;
}

function DziennikPodagenta({ watek, p }) {
  const [linie, setLinie] = useState(null);
  const { did, z } = p;
  useEffect(() => {
    let zyje = true, t = null;
    const pobierz = () => zadanie("GET", `/rozmowy/${encodeURIComponent(watek)}/podagenci/${did}/${z.nr}`)
      .then((d) => { if (zyje) setLinie(d.linie || []); }).catch(() => { if (zyje) setLinie([]); })
      .finally(() => { if (zyje && !z.koniec) t = setTimeout(pobierz, 3000); });
    pobierz();
    return () => { zyje = false; clearTimeout(t); };
  }, [watek, did, z.nr, z.koniec]);
  return html`<div class="j-po-p">
    ${p.opis && html`<p>${p.opis}</p>`}
    ${z.wynik && html`<${TrescMd} tekst=${z.wynik} klasa="j-msg-t"/>`}
    ${z.bledy > 0 && html`<p class="j-po-zastoj">${L("Błędy", "Errors")}: ${z.bledy}</p>`}
    <pre class="j-po-log">${linie == null ? L("Wczytuję…", "Loading…") : linie.length ? linie.join("\n") : L("Dziennik jest pusty.", "The log is empty.")}</pre>
  </div>`;
}

function WierszPracy({ p, watek, teraz, otwarty, przelacz, ctx }) {
  const sek = p.czas_s ?? czasPodagenta(p, teraz), idP = `j-po-p-${idPodagenta(p).replace(/[^\w-]/g, "_")}`;
  const zuzycie = zuzyciePodagenta(p), zastoj = zastojPodagenta(p, teraz), czynnosc = ctx ? p.teraz : zastoj || czynnoscPodagenta(p), model = modelPodagenta(p);
  const srodek = html`<i class="j-po-k" aria-hidden="true"></i>
    <span class="j-po-kto"><b class="j-po-nazwa" title=${p.nazwa}>${p.nazwa}</b>
      ${model && html`<span class="j-po-m" title=${p.model}>${model}</span>`}
      ${(p.etap || p.stan === "czeka") && html`<em class="j-po-st">${p.etap || T("pod.st_czeka")}</em>`}</span>
    <time class="j-po-czas" title=${opisRazem(p, teraz)}>${sek == null ? "" : Czas.trwanie(sek)}</time>
    ${p.opis && html`<span class="j-po-op" title=${p.opis}>${p.opis}</span>`}
    ${(czynnosc || zuzycie) && html`<span class="j-po-cz"><span class=${zastoj ? "j-po-zastoj" : undefined} title=${czynnosc}>${czynnosc}</span>
      ${zuzycie && html`<span class="j-po-z" title=${opisZuzycia(p.zuzycie)}>${zuzycie}</span>`}</span>`}`;
  const klasa = ctx ? klasaZadania(p.stan) : p.rodzaj === "program" ? "is-program" : `is-${p.stan}`;
  // zwinięty po przewinięciu wraca nagłówkiem pod belkę, a nie w połowie pod nią
  const li = useRef(null);
  useEffect(() => (otwarty ? () => {
    const l = li.current && li.current.closest(".j-po-l");
    if (l) l.scrollTop += Math.min(0, li.current.getBoundingClientRect().top - l.getBoundingClientRect().top);
  } : undefined), [otwarty]);
  if (!maPodglad(p)) return html`<li class=${klasa}><div class="j-po-w">${srodek}</div></li>`;
  // pomocnik i kolejka nie mają kroków w wierszu: ich log przybywa bez zmiany wiersza
  const bezZmian = p.rodzaj === "program" ? !p.teraz : p.kroki == null;
  const tyk = p.stan === "pracuje" && bezZmian ? Math.floor(teraz / DZIENNIK_CO_S) : 0;
  return html`<li ref=${li} class=${cx(klasa, otwarty && "is-otwarty")}>
    <button type="button" class="j-po-w" aria-expanded=${String(otwarty)} aria-controls=${idP} onClick=${() => przelacz(idPodagenta(p))}>${srodek}</button>
    ${otwarty && html`<div id=${idP}>${p.x ? html`<${KartaPracy} x=${p.x} ctx=${ctx}/>`
      : p.z ? html`<${DziennikPodagenta} watek=${watek} p=${p}/>` : html`<${PodgladPracy} watek=${watek} p=${p} tyk=${tyk}/>`}</div>`}</li>`;
}

function PasekPodagentowOmp({ klucz, watek, lista }) {
  const nazwa = useSklep((s) => nazwaRozmowcy(s.rozmowcy.find((x) => x.klucz === klucz)));
  return html`<${ListaPrac} klucz=${klucz} watek=${watek} lista=${lista} etykieta=${T("pod.lista", { nazwa })}/>`;
}

function ZespolJarva({ grupa, ctx, delegacje, naDole, scroller, setNaEkranie }) {
  const karty = useSklep((s) => s.karty);
  const lista = zadaniaZespolu(grupa, karty, delegacje);
  // „Wróć do zadań” pokazuje się tylko, gdy bloku nie widać; pas pod wygaszoną górną krawędzią osi się nie liczy
  useEffect(() => {
    const el = scroller.current && scroller.current.querySelector(`[data-zespol="${CSS.escape(grupa.id)}"]`);
    if (!el || !window.IntersectionObserver) return undefined;
    const ustaw = (pole, jest) => setNaEkranie((s) => ({ ...s, [grupa.id]: { ...s[grupa.id], [pole]: jest } }));
    const pilnuj = (pole, gora) => {
      const io = new IntersectionObserver((w) => ustaw(pole, w[w.length - 1].isIntersecting), { root: scroller.current, rootMargin: `${gora}px 0px 0px 0px` });
      io.observe(el);
      return io;
    };
    // drugi obserwator sięga daleko nad ekran: nie widzi tylko bloku, który jest niżej. Strony nie da się odczytać z samego
    // zniknięcia, bo skok na dół rozmowy przenosi blok spod ekranu nad ekran bez zdarzenia pierwszego obserwatora.
    const haki = [pilnuj("widac", -24), pilnuj("nieNizej", 1e6)];
    return () => { haki.forEach((io) => io.disconnect()); setNaEkranie((s) => ({ ...s, [grupa.id]: undefined })); };
  }, [grupa.id, !lista.length]);
  if (!lista.length) return null;
  return html`<${ListaPrac} klucz=${grupa.id} watek=${ctx.watek} lista=${lista} ctx=${ctx} naDole=${naDole} etykieta=${naglowekZadan(lista)}/>`;
}

// Pasek w doku rozwija się w górę: na dole listy, tuż nad paskiem, stoi najnowsza trwająca praca, a najdalej to, co
// czeka na swoją godzinę. Lista otwiera się więc od dołu i trzyma dół, dopóki właściciel jej nie przewinie.
const kolejnoscPrac = (l) => [...l].sort((a, b) => (a.stan === "pracuje") - (b.stan === "pracuje") || (a.od || 0) - (b.od || 0));
function ListaWDoku({ id, ile, children }) {
  return html`<ul class="j-po-l" id=${id} ...${useKoniecKroku(ile)}>${children}</ul>`;
}

function ListaPrac({ klucz, watek, lista, etykieta, ctx, naDole }) {
  const [otwarte, setOtwarte] = useState(false);
  const [procesyOtwarte, setProcesyOtwarte] = useState(false);
  const [wiersz, setWiersz] = useState(null);
  const przelacz = useCallback((id) => setWiersz((w) => (w === id ? null : id)), []);
  const subagenci = ctx ? lista : kolejnoscPrac(tylkoSubagenci(lista)), reszta = ctx ? [] : kolejnoscPrac(lista.filter((p) => !subagenci.includes(p)));
  const trwa = lista.some((p) => p.stan === "pracuje");
  const teraz = useTeraz(1000, otwarte && trwa);
  const id = `j-po-l-${klucz.replace(/[^\w-]/g, "_")}`;
  const wiersze = (l) => l.map((p) => html`<${WierszPracy} key=${idPodagenta(p)} p=${p} watek=${watek}
    teraz=${teraz} otwarty=${wiersz === idPodagenta(p)} przelacz=${przelacz} ctx=${ctx}/>`);
  return html`<section class=${cx("j-po", ctx ? `is-zadania ${klasaZadan(lista)}` : subagenci.length > 0 && "is-pracuje", otwarte && "is-otwarte")} aria-label=${etykieta}
      data-zespol=${ctx && klucz} onClickCapture=${ctx && (() => { naDole.current = false; })}>
    <button type="button" class="j-po-g" aria-expanded=${String(otwarte)} aria-controls=${id} onClick=${() => setOtwarte(!otwarte)}>
      <i class="j-po-k" aria-hidden="true"></i>
      <b class="j-po-t" aria-live="polite">${ctx ? etykieta : naglowekPaska(lista)}</b>
      ${otwarte ? html`<span class="j-po-zw">${T("pod.zwin")}</span>`
        : html`<span class="j-po-n">${ctx ? lista[0].opis : (subagenci.length ? subagenci : reszta).map((p) => p.nazwa).join(", ")}</span>`}
      <${Ikona} n="down" r=${14} klasa="j-po-s"/>
    </button>
    ${otwarte && (ctx ? html`<ul class="j-po-l" id=${id}>${wiersze(lista)}</ul>` : html`<${ListaWDoku} id=${id} ile=${lista.length}>
      ${(procesyOtwarte || !subagenci.length) && wiersze(reszta)}
      ${subagenci.length > 0 && reszta.length > 0 && html`<li key="procesy" class="j-po-procesy"><button type="button" aria-expanded=${String(procesyOtwarte)}
        onClick=${() => setProcesyOtwarte(!procesyOtwarte)}>${naglowekPaska(reszta)}<${Ikona} n="down" r=${14} klasa="j-po-s"/></button></li>`}
      ${wiersze(subagenci)}</${ListaWDoku}>`)}
  </section>`;
}

// Jeden odczyt delegacji dla wszystkich zleceń wątku. Kartami, także w zwiniętych grupach, zajmuje się useKartyWatku.
// menu panelu, bo systemowa lista wyboru rozwijała się w dół, na pole wiadomości
function InneZlecenia({ zlecenia, skocz }) {
  const guzik = useRef(null);
  const [otwarte, setOtwarte] = useState(false);
  const zamknij = useCallback(() => setOtwarte(false), []);
  return html`<button type="button" class="j-po-inne" ref=${guzik} aria-haspopup="menu" aria-expanded=${String(otwarte)} onClick=${() => setOtwarte(!otwarte)}>
      ${T("pod.inne")}<${Ikona} n="down" r=${14} klasa="j-po-s"/></button>
    ${otwarte && html`<${Menu} kotwica=${guzik.current} etykieta=${T("pod.inne")} nad=${true} onZamknij=${zamknij}
      pozycje=${zlecenia.map((g) => ({ id: g.id, tekst: `${Czas.godzina(g.ts)} · ${g.zadania[0].opis}`, akcja: () => skocz(g.id) }))}/>`}`;
}

// Pasek jest tylko wtedy, gdy zadanie trwa albo czeka na właściciela, a jego bloku nie widać (27.12 właściciel: „jest
// jakiś dziwny wróć do zadań, po co to”); lista „Inne zlecenia” tylko przy kolejnych takich blokach.
const ZYWE_ZADANIA = new Set(["pracuje", "pomoc"]);
function PowrotDoZadan({ grupy, watek, delegacje, setDelegacje, poza, pokazZespol }) {
  const karty = useSklep((s) => s.karty);
  const klucz = grupy.flatMap((g) => g.pidy).join(",");
  // serwer zna delegację tury dopiero po jej końcu (kroki zapisuje razem z nim), więc koniec każdej tury to nowy odczyt
  const trwajace = useSklep((s) => klucz.split(",").filter((pid) => s.przebiegi[pid] && !Os.KONCOWE.has(s.przebiegi[pid].stan)).join(","));
  useEffect(() => {
    if (!klucz) return undefined;
    const pidy = new Set(klucz.split(","));
    let zyje = true, t = null;
    const pobierz = () => zadanie("GET", `/rozmowy/${encodeURIComponent(watek)}/podagenci`)
      .then((d) => {
        if (!zyje) return;
        const moje = d.delegacje.filter((x) => pidy.has(x.przebieg_id));
        setDelegacje(moje);
        if (moje.some((x) => !x.koniec)) t = setTimeout(pobierz, 3000);
      })
      .catch(() => { if (zyje) t = setTimeout(pobierz, 10000); });
    pobierz();
    return () => { zyje = false; clearTimeout(t); };
  }, [watek, klucz, trwajace]);
  const zywe = grupy.filter((g) => poza.has(g.id)).map((g) => ({ id: g.id, ts: g.ts, zadania: zadaniaZespolu(g, karty, delegacje) }))
    .filter((g) => g.zadania.some((p) => ZYWE_ZADANIA.has(p.stan)));
  const cel = zywe.pop();
  if (!cel) return null;
  const skocz = (id) => pokazZespol(id, () => {
    const b = document.querySelector(`[data-zespol="${CSS.escape(id)}"] > .j-po-g`);
    if (!b) return;
    if (b.getAttribute("aria-expanded") !== "true") b.click();
    b.focus({ preventScroll: true });
  });
  return html`<div class=${cx("j-po j-po-powrot is-zadania", klasaZadan(cel.zadania))}>
    <button type="button" class="j-po-g" onClick=${() => skocz(cel.id)}>
      <${Ikona} n="up" r=${14} klasa=${poza.get(cel.id) === "down" ? "is-w-dol" : undefined}/><b class="j-po-t">${T("pod.powrot")}</b>
      <span class="j-po-n">${naglowekZadan(cel.zadania)}</span>
    </button>
    ${zywe.length > 0 && html`<${InneZlecenia} zlecenia=${zywe} skocz=${skocz}/>`}
  </div>`;
}

Zasoby.daj({ PasekPodagentowOmp, ZespolJarva, PowrotDoZadan });
