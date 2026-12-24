// Pasek nad kompozytorem rozmowy omp (pakiet „podagenci”, wejście w rdzeniu: PasekPodagentow w 37-podagenci.js). Na
// górze subagenci: podagenci sesji i osobne agenty (serwer: hq_podagenci_omp.rs, hq_prace_w_tle.rs), każdy z pełną
// nazwą, modelem i wysiłkiem, zdaniem ze zlecenia, tym, co robi teraz, krokami, kosztem i czasem. Pod nimi w jednej
// zwiniętej linii procesy w tle (budowa, tunel, most, podgląd) i zaplanowane; nie liczą się do pracujących. 24.12
// właściciel: „co to są ci agenci, nie pokazują się, jakie to modele, co robią?”. Wiersz otwiera kroki i wiadomości
// agenta albo koniec logu programu. Zegar tyka tylko przy otwartej liście, podgląd czyta się tylko dla otwartego
// wiersza i tylko po zmianie.

Object.assign(SLOWNIK.pl, {
  "pod.pracuje": { one: "{n} subagent pracuje", few: "{n} subagentów pracuje", many: "{n} subagentów pracuje", other: "{n} subagenta pracuje" },
  "pod.procesy": { one: "{n} proces w tle", few: "{n} procesy w tle", many: "{n} procesów w tle", other: "{n} procesu w tle" },
  "pod.zaplanowane": "Zaplanowane",
  "pod.lista": "Prace: {nazwa}", "pod.mysli": "myśli", "pod.czeka": "czeka na wynik",
  "pod.zwin": "Zwiń",
  "pod.st_czeka": "zaplanowane", "pod.log_pusty": "Jeszcze nic nie napisano.", "pod.zlecenie": "Zlecenie", "pod.wiadomosc": "Wiadomość",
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
  "pod.st_czeka": "scheduled", "pod.log_pusty": "Nothing written yet.", "pod.zlecenie": "Task", "pod.wiadomosc": "Message",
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
  const zuzycie = zuzyciePodagenta(p), zastoj = zastojPodagenta(p, teraz), czynnosc = zastoj || czynnoscPodagenta(p), model = modelPodagenta(p);
  const srodek = html`<i class="j-po-k" aria-hidden="true"></i>
    <span class="j-po-kto"><b class="j-po-nazwa" title=${p.nazwa}>${p.nazwa}</b>
      ${model && html`<span class="j-po-m" title=${p.model}>${model}</span>`}
      ${p.stan === "czeka" && html`<em class="j-po-st">${T("pod.st_czeka")}</em>`}</span>
    <time class="j-po-czas" title=${opisRazem(p, teraz)}>${sek == null ? "" : Czas.trwanie(sek)}</time>
    ${p.opis && html`<span class="j-po-op" title=${p.opis}>${p.opis}</span>`}
    ${(czynnosc || zuzycie) && html`<span class="j-po-cz"><span class=${zastoj ? "j-po-zastoj" : undefined} title=${czynnosc}>${czynnosc}</span>
      ${zuzycie && html`<span class="j-po-z" title=${opisZuzycia(p.zuzycie)}>${zuzycie}</span>`}</span>`}`;
  const klasa = p.rodzaj === "program" ? "is-program" : `is-${p.stan}`;
  if (!maPodglad(p)) return html`<li class=${klasa}><div class="j-po-w">${srodek}</div></li>`;
  const tyk = p.rodzaj === "program" && p.stan === "pracuje" && !p.teraz ? Math.floor(teraz / DZIENNIK_CO_S) : 0;
  return html`<li class=${cx(klasa, otwarty && "is-otwarty")}>
    <button type="button" class="j-po-w" aria-expanded=${String(otwarty)} aria-controls=${idP} onClick=${() => przelacz(idPodagenta(p))}>${srodek}</button>
    ${otwarty && html`<div id=${idP}><${PodgladPracy} watek=${watek} p=${p} tyk=${tyk}/></div>`}</li>`;
}

function PasekPodagentowOmp({ klucz, watek, lista }) {
  const nazwa = useSklep((s) => nazwaRozmowcy(s.rozmowcy.find((x) => x.klucz === klucz)));
  const [otwarte, setOtwarte] = useState(false);
  const [procesyOtwarte, setProcesyOtwarte] = useState(false);
  const [wiersz, setWiersz] = useState(null);
  const przelacz = useCallback((id) => setWiersz((w) => (w === id ? null : id)), []);
  const subagenci = tylkoSubagenci(lista), reszta = lista.filter((p) => !subagenci.includes(p));
  const trwa = lista.some((p) => p.stan === "pracuje");
  const teraz = useTeraz(1000, otwarte && trwa);
  const id = `j-po-l-${klucz.replace(/[^\w-]/g, "_")}`;
  const wiersze = (l) => l.map((p) => html`<${WierszPracy} key=${idPodagenta(p)} p=${p} watek=${watek}
    teraz=${teraz} otwarty=${wiersz === idPodagenta(p)} przelacz=${przelacz}/>`);
  return html`<section class=${cx("j-po", subagenci.length > 0 && "is-pracuje", otwarte && "is-otwarte")} aria-label=${T("pod.lista", { nazwa })}>
    <button type="button" class="j-po-g" aria-expanded=${String(otwarte)} aria-controls=${id} onClick=${() => setOtwarte(!otwarte)}>
      <i class="j-po-k" aria-hidden="true"></i>
      <b class="j-po-t" aria-live="polite">${naglowekPaska(lista)}</b>
      ${otwarte ? html`<span class="j-po-zw">${T("pod.zwin")}</span>`
        : html`<span class="j-po-n">${(subagenci.length ? subagenci : reszta).map((p) => p.nazwa).join(", ")}</span>`}
      <${Ikona} n="down" r=${14} klasa="j-po-s"/>
    </button>
    ${otwarte && html`<ul class="j-po-l" id=${id}>${wiersze(subagenci)}
      ${subagenci.length > 0 && reszta.length > 0 && html`<li class="j-po-procesy"><button type="button" aria-expanded=${String(procesyOtwarte)}
        onClick=${() => setProcesyOtwarte(!procesyOtwarte)}>${naglowekPaska(reszta)}<${Ikona} n="down" r=${14} klasa="j-po-s"/></button></li>`}
      ${(procesyOtwarte || !subagenci.length) && wiersze(reszta)}</ul>`}
  </section>`;
}

Zasoby.daj({ PasekPodagentowOmp, czynnoscPodagenta, czasPodagenta, modelPodagenta });
