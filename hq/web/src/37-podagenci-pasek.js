// Pasek prac nad kompozytorem rozmowy omp (pakiet „podagenci”, wejście w rdzeniu: PasekPodagentow w 37-podagenci.js):
// podagenci sesji i prace puszczone poza ich listą (osobny agent, pomocnik, budowa, wgranie; serwer: hq_prace_w_tle.rs)
// na jednej liście, w jednym wyglądzie. 23.12 właściciel: „nawet jak osobne programy, to powinno być to pokazane, a nie
// niewiadoma”. Klik = lista (nazwa, opis, stan, co robi teraz, model, kroki, zużycie, czas); wiersz otwiera kroki
// i wiadomości agenta albo koniec logu programu. Zegar tyka tylko przy otwartej liście, podgląd czyta się tylko dla
// otwartego wiersza i tylko po zmianie. Skończeni podagenci znikają po 20 s, prace z wynikiem po 10 min.

Object.assign(SLOWNIK.pl, {
  "pod.pracuje": { one: "{n} podagent pracuje", few: "{n} podagentów pracuje", many: "{n} podagentów pracuje", other: "{n} podagenta pracuje" },
  "pod.trwa": { one: "{n} praca trwa", few: "{n} prace trwają", many: "{n} prac trwa", other: "{n} pracy trwa" },
  "pod.koniec": "Podagenci skończyli", "pod.koniec_prac": "Prace skończone", "pod.zaplanowane": "Zaplanowane",
  "pod.lista": "Prace: {nazwa}", "pod.mysli": "myśli", "pod.czeka": "czeka na wynik",
  "pod.gotowe_n": "gotowe {n}", "pod.przerwane_n": "przerwane {n}", "pod.nieudane_n": "nieudane {n}", "pod.czeka_n": "zaplanowane {n}",
  "pod.st_pracuje": "pracuje", "pod.st_gotowe": "gotowy", "pod.st_przerwany": "przerwany", "pod.st_blad": "błąd",
  "pod.w_gotowe": "udane", "pod.w_przerwany": "przerwane", "pod.w_blad": "nieudane", "pod.w_koniec": "skończone", "pod.w_czeka": "zaplanowane",
  "pod.kod": "kod {n}", "pod.log_pusty": "Jeszcze nic nie napisano.", "pod.zlecenie": "Zlecenie", "pod.wiadomosc": "Wiadomość",
  "pod.bez_podgladu": "Nie wczytano podglądu.", "pod.pusto": "Agent dopiero zaczyna.",
  "pod.zuzycie": "Nowe tokeny {we}, z pamięci {pam}, odpowiedzi {wy}. Koszt w cenach API to równoważnik, przy subskrypcji nie jest rachunkiem.",
});
Object.assign(SLOWNIK.en, {
  "pod.pracuje": { one: "{n} subagent working", other: "{n} subagents working" },
  "pod.trwa": { one: "{n} job running", other: "{n} jobs running" },
  "pod.koniec": "Subagents finished", "pod.koniec_prac": "Jobs finished", "pod.zaplanowane": "Scheduled",
  "pod.lista": "Jobs: {nazwa}", "pod.mysli": "thinking", "pod.czeka": "waiting for a result",
  "pod.gotowe_n": "done {n}", "pod.przerwane_n": "interrupted {n}", "pod.nieudane_n": "failed {n}", "pod.czeka_n": "scheduled {n}",
  "pod.st_pracuje": "working", "pod.st_gotowe": "done", "pod.st_przerwany": "interrupted", "pod.st_blad": "error",
  "pod.w_gotowe": "succeeded", "pod.w_przerwany": "interrupted", "pod.w_blad": "failed", "pod.w_koniec": "finished", "pod.w_czeka": "scheduled",
  "pod.kod": "code {n}", "pod.log_pusty": "Nothing written yet.", "pod.zlecenie": "Task", "pod.wiadomosc": "Message",
  "pod.bez_podgladu": "Preview not loaded.", "pod.pusto": "The agent is just starting.",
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

function podsumowaniePodagentow(lista) {
  const s = { pracuje: 0, gotowe: 0, przerwane: 0, nieudane: 0, czeka: 0, razem: (lista || []).length };
  for (const p of lista || []) {
    if (p.stan === "pracuje") s.pracuje += 1;
    else if (p.stan === "czeka") s.czeka += 1;
    else if (p.stan === "blad") s.nieudane += 1;
    else if (p.stan === "przerwany") s.przerwane += 1;
    else s.gotowe += 1;
  }
  return s;
}

// napis paska: sami podagenci jak dotąd, a gdy jest wśród nich osobna praca, liczy się „prace”
function naglowekPaska(lista, s) {
  const prace = lista.some((p) => p.rodzaj && (p.stan === "pracuje" || !s.pracuje));
  if (s.pracuje) return T(prace ? "pod.trwa" : "pod.pracuje", { n: s.pracuje });
  if (s.czeka) return T("pod.zaplanowane");
  return T(prace ? "pod.koniec_prac" : "pod.koniec");
}

// co robi teraz: program ostatni wiersz logu; agent narzędzie w toku, „myśli” między narzędziami, a po swojej turze
// czeka na własne prace; skończony: ostatnie narzędzie
function czynnoscPodagenta(p) {
  if (p.teraz) return p.teraz;
  if (p.rodzaj === "program") return "";
  if (p.stan === "pracuje" && p.faza === "czeka") return T("pod.czeka");
  if (p.stan === "pracuje" && p.faza !== "narzedzie") return T("pod.mysli");
  const n = NARZEDZIA_PODAGENTA[p.narzedzie];
  return n ? L(n[0], n[1]) : String(p.narzedzie || "").replace(/^mcp__/, "").replace(/_/g, " ");
}

const stanPodagenta = (p) => (p.rodzaj && p.stan !== "pracuje"
  ? [T(`pod.w_${p.stan}`), p.stan === "blad" && p.kod && T("pod.kod", { n: p.kod })].filter(Boolean).join(", ") : T(`pod.st_${p.stan}`));

// model podagenta krótko: bez dostawcy i przedrostka „claude-”, z poziomem myślenia („opus-5-5 · medium”)
const modelPodagenta = (p) => (p.model ? [String(p.model).split("/").pop().replace(/^claude-/, ""), p.poziom].filter(Boolean).join(" · ") : "");

// kroki i zużycie w jednej linii: „12 kroków · 1.2M tok. · $0.84”
function zuzyciePodagenta(p) {
  const z = p.zuzycie || {}, tok = (z.wejscie || 0) + (z.pamiec || 0) + (z.wyjscie || 0);
  return [p.kroki > 0 && T("os.kroki", { n: p.kroki }), tok > 0 && `${krotkoTokeny(tok)} tok.`,
    z.koszt >= 0.01 && `$${z.koszt.toFixed(2)}`].filter(Boolean).join(" · ");
}
const opisZuzycia = (z) => (z ? T("pod.zuzycie", { we: krotkoTokeny(z.wejscie), pam: krotkoTokeny(z.pamiec), wy: krotkoTokeny(z.wyjscie) }) : "");

// czas pracy w sekundach: do teraz albo do końca; bez czasu startu null
const czasPodagenta = (p, teraz) => (p.od ? Math.max(0, (p.koniec || teraz) - p.od) : null);

const idPodagenta = (p) => p.id || `p.${p.nazwa}`;
const maPodglad = (p) => !p.rodzaj || !!p.podglad;

function PozycjaPodgladu({ x, watek, zywe, pierwsza }) {
  if (x.rodzaj === "wlasciciel") {
    return html`<details class="j-po-zl"><summary>${T(pierwsza ? "pod.zlecenie" : "pod.wiadomosc")}</summary>
      <${TrescMd} tekst=${x.tekst} klasa="j-msg-t"/></details>`;
  }
  if (x.rodzaj !== "agent" && x.rodzaj !== "kroki") return html`<p class="j-msg-sys">${x.tekst}</p>`;
  return html`<div class="j-po-tura">
    ${x.kroki && x.kroki.length > 0 && html`<${PracaTury} kroki=${x.kroki} szczegoly=${true} zywe=${zywe && x.rodzaj === "kroki"} watek=${watek}/>`}
    ${x.tekst && html`<time class="j-msg-wt">${Czas.godzina(x.ts)}</time><${TrescMd} tekst=${x.tekst} klasa="j-msg-t"/>`}</div>`;
}

// Kroki i wiadomości agenta albo koniec logu. Odczyt po otwarciu i po zmianie wiersza, najwyżej co 2 s; dziennik
// jednostki bez pliku logu nie zmienia wiersza, więc czyta się go co 5 s (`tyk`).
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
  // otwarty ostatni wiersz: cały podgląd w widocznej części listy (bez scrollIntoView, który ruszyłby całą aplikację)
  useEffect(() => {
    const el = przewin.ref.current, l = d && el.closest(".j-po-l");
    if (l) l.scrollTop += Math.max(0, el.getBoundingClientRect().bottom - l.getBoundingClientRect().bottom);
  }, [!!d]);
  if (!d || d.rodzaj === "blad") {
    return html`<p class="j-po-p j-krok-sz-n" role="status" ref=${przewin.ref}>${d ? T("pod.bez_podgladu") : html`<${Spinner}/> ${T("krok.wczytuje")}`}</p>`;
  }
  if (d.rodzaj === "log") return html`<pre class="j-po-p j-po-log" ...${przewin}>${d.tekst.trim() ? d.tekst : T("pod.log_pusty")}</pre>`;
  return html`<div class="j-po-p" ...${przewin}>${pozycje.length ? pozycje.map((x, i) => html`<${PozycjaPodgladu} key=${x.id} x=${x} watek=${watek}
    zywe=${zywe && i === pozycje.length - 1} pierwsza=${i === 0}/>`) : html`<p class="j-krok-sz-n">${T("pod.pusto")}</p>`}</div>`;
}

function WierszPracy({ p, watek, teraz, otwarty, przelacz }) {
  const sek = czasPodagenta(p, teraz), idP = `j-po-p-${idPodagenta(p).replace(/[^\w-]/g, "_")}`;
  const zuzycie = zuzyciePodagenta(p), czynnosc = czynnoscPodagenta(p);
  const srodek = html`<i class="j-po-k" aria-hidden="true"></i>
    <b class="j-po-nazwa" title=${p.nazwa}>${p.nazwa}</b>
    <em class="j-po-st">${stanPodagenta(p)}</em>
    <span class="j-po-cz" title=${czynnosc}>${czynnosc}</span>
    ${p.opis && html`<span class="j-po-op" title=${p.opis}>${p.opis}</span>`}
    ${p.model && html`<span class="j-po-m" title=${p.model}>${modelPodagenta(p)}</span>`}
    ${zuzycie && html`<span class="j-po-z" title=${opisZuzycia(p.zuzycie)}>${zuzycie}</span>`}
    <time class="j-po-czas">${sek == null ? "" : Czas.trwanie(sek)}</time>`;
  if (!maPodglad(p)) return html`<li class=${`is-${p.stan}`}><div class="j-po-w">${srodek}</div></li>`;
  const tyk = p.rodzaj === "program" && p.stan === "pracuje" && !p.teraz ? Math.floor(teraz / DZIENNIK_CO_S) : 0;
  return html`<li class=${cx(`is-${p.stan}`, otwarty && "is-otwarty")}>
    <button type="button" class="j-po-w" aria-expanded=${String(otwarty)} aria-controls=${idP} onClick=${() => przelacz(idPodagenta(p))}>${srodek}</button>
    ${otwarty && html`<div id=${idP}><${PodgladPracy} watek=${watek} p=${p} tyk=${tyk}/></div>`}</li>`;
}

function PasekPodagentowOmp({ klucz, watek, lista }) {
  const nazwa = useSklep((s) => nazwaRozmowcy(s.rozmowcy.find((x) => x.klucz === klucz)));
  const [otwarte, setOtwarte] = useState(false);
  const [wiersz, setWiersz] = useState(null);
  const przelacz = useCallback((id) => setWiersz((w) => (w === id ? null : id)), []);
  const s = podsumowaniePodagentow(lista);
  const teraz = useTeraz(1000, otwarte && s.pracuje > 0);
  const dodatki = [["gotowe", s.pracuje > 0], ["nieudane", true], ["przerwane", true], ["czeka", s.pracuje > 0]]
    .filter(([k, pokaz]) => pokaz && s[k]).map(([k]) => T(`pod.${k}_n`, { n: s[k] }));
  const pracujacy = lista.filter((p) => p.stan === "pracuje");
  const id = `j-po-l-${klucz.replace(/[^\w-]/g, "_")}`;
  return html`<section class=${cx("j-po", s.pracuje ? "is-pracuje" : !s.czeka && "is-koniec", otwarte && "is-otwarte")} aria-label=${T("pod.lista", { nazwa })}>
    <button type="button" class="j-po-g" aria-expanded=${String(otwarte)} aria-controls=${id} onClick=${() => setOtwarte(!otwarte)}>
      <i class="j-po-k" aria-hidden="true"></i>
      <b class="j-po-t" aria-live="polite">${naglowekPaska(lista, s)}</b>
      ${dodatki.length > 0 && html`<small class="j-po-d">${dodatki.join(" · ")}</small>`}
      <span class="j-po-n">${(pracujacy.length ? pracujacy : lista).map((p) => p.nazwa).join(", ")}</span>
      <${Ikona} n=${otwarte ? "up" : "down"} r=${14} klasa="j-po-s"/>
    </button>
    ${otwarte && html`<ul class="j-po-l" id=${id}>${lista.map((p) => html`<${WierszPracy} key=${idPodagenta(p)} p=${p} watek=${watek}
      teraz=${teraz} otwarty=${wiersz === idPodagenta(p)} przelacz=${przelacz}/>`)}</ul>`}
  </section>`;
}

Zasoby.daj({ PasekPodagentowOmp, podsumowaniePodagentow, czynnoscPodagenta, czasPodagenta, modelPodagenta });
