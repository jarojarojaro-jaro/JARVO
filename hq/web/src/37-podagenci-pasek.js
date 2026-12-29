// Pasek podagentów sesji omp nad kompozytorem rozmowy (pakiet „podagenci”, wejście w rdzeniu: PasekPodagentow
// w 37-podagenci.js): „3 podagentów pracuje” z nazwami, klik = lista (nazwa, stan, ostatnia czynność, model z poziomem myślenia, czas pracy).
// Po końcu zadania wynik zostaje na osi rozmowy. Zegar czasu pracy tyka tylko przy otwartej liście.

Object.assign(SLOWNIK.pl, {
  "pod.pracuje": { one: "{n} podagent pracuje", few: "{n} podagentów pracuje", many: "{n} podagentów pracuje", other: "{n} podagenta pracuje" },
  "pod.lista": "Praca w tle: {nazwa}", "pod.mysli": "myśli",
  "pod.st_pracuje": "pracuje", "pod.st_czeka": "czeka", "pod.tlo": "W tle: {n}",
});
Object.assign(SLOWNIK.en, {
  "pod.pracuje": { one: "{n} subagent working", other: "{n} subagents working" },
  "pod.lista": "Background work: {nazwa}", "pod.mysli": "thinking",
  "pod.st_pracuje": "working", "pod.st_czeka": "waiting", "pod.tlo": "Background: {n}",
});

// narzędzia omp słowem (ostatnia czynność); nieznane zostają nazwą narzędzia
const NARZEDZIA_PODAGENTA = {
  bash: ["terminal", "terminal"], read: ["czyta", "reading"], edit: ["edytuje", "editing"], ast_edit: ["edytuje", "editing"],
  write: ["zapisuje", "writing"], grep: ["szuka w plikach", "searching files"], glob: ["szuka plików", "finding files"],
  find: ["szuka plików", "finding files"], eval: ["liczy", "evaluating"], task: ["zleca podagentom", "delegating"],
  wait: ["czeka", "waiting"], web_search: ["szuka w sieci", "searching the web"], fetch: ["czyta stronę", "fetching"],
  lsp: ["lsp", "lsp"], browser: ["przeglądarka", "browser"], ask: ["pyta", "asking"], todo_write: ["plan", "plan"],
};

function podsumowaniePodagentow(lista) {
  const s = { pracuje: 0, gotowe: 0, przerwane: 0, razem: (lista || []).length };
  for (const p of lista || []) {
    if (p.stan === "pracuje") s.pracuje += 1;
    else if (p.stan === "gotowe") s.gotowe += 1;
    else s.przerwane += 1;
  }
  return s;
}

// ostatnia czynność jednym słowem: narzędzie w toku, „myśli” między narzędziami; skończony: ostatnie narzędzie
function czynnoscPodagenta(p) {
  if (p.teraz) return p.teraz;
  if (p.rodzaj === "program") return "";
  if (p.faza === "czeka") return T("pod.st_czeka");
  if (p.stan === "pracuje" && p.faza !== "narzedzie") return T("pod.mysli");
  const n = NARZEDZIA_PODAGENTA[p.narzedzie];
  return n ? L(n[0], n[1]) : String(p.narzedzie || "").replace(/^mcp__/, "").replace(/_/g, " ");
}

// model podagenta krótko: bez dostawcy i przedrostka „claude-”, z poziomem myślenia („opus-5-5 · medium”)
const modelPodagenta = (p) => (p.model ? [String(p.model).split("/").pop().replace(/^claude-/, ""), p.poziom].filter(Boolean).join(" · ") : "");

// czas pracy w sekundach: do teraz albo do końca; bez czasu startu null
const czasPodagenta = (p, teraz) => (p.od ? Math.max(0, (p.koniec || teraz) - p.od) : null);

function PasekPodagentowOmp({ klucz, lista }) {
  const nazwa = useSklep((s) => nazwaRozmowcy(s.rozmowcy.find((x) => x.klucz === klucz)));
  const [otwarte, setOtwarte] = useState(false);
  const s = podsumowaniePodagentow(lista);
  const teraz = useTeraz(1000, otwarte && s.pracuje > 0);
  const agenci = pracujacychPodagentow(lista);
  const tlo = lista.length - agenci;
  const id = `j-po-l-${klucz.replace(/[^\w-]/g, "_")}`;
  return html`<section class=${cx("j-po", s.pracuje && "is-pracuje", otwarte && "is-otwarte")} aria-label=${T("pod.lista", { nazwa })}>
    <button type="button" class="j-po-g" aria-expanded=${String(otwarte)} aria-controls=${id} onClick=${() => setOtwarte(!otwarte)}>
      <i class="j-po-k" aria-hidden="true"></i>
      <b class="j-po-t" aria-live="polite">${agenci ? T("pod.pracuje", { n: agenci }) : T("pod.tlo", { n: tlo })}</b>
      ${agenci > 0 && tlo > 0 && html`<small class="j-po-d">${T("pod.tlo", { n: tlo })}</small>`}
      <span class="j-po-n">${lista.map(nazwaPracyOmp).join(", ")}</span>
      <${Ikona} n=${otwarte ? "up" : "down"} r=${14} klasa="j-po-s"/>
    </button>
    ${otwarte && html`<ul class="j-po-l" id=${id}>${lista.map((p) => {
      const sek = czasPodagenta(p, teraz);
      const opis = [metrykiPracyOmp(p), czynnoscPodagenta(p)].filter(Boolean).join(" · ");
      return html`<li key=${p.id || p.nazwa} class=${`is-${p.stan}`}>
        <i class="j-po-k" aria-hidden="true"></i>
        <b class="j-po-nazwa" title=${nazwaPracyOmp(p)}>${nazwaPracyOmp(p)}</b>
        <em class="j-po-st">${T(`pod.st_${p.stan}`)}</em>
        <span class="j-po-cz" title=${opis}>${opis}</span>
        ${p.model && html`<span class="j-po-m" title=${p.model}>${modelPodagenta(p)}</span>`}
        <time class="j-po-czas">${sek == null || p.stan === "czeka" ? "" : Czas.trwanie(sek)}</time>
        ${(p.dziennik || p.koszt != null || p.kroki > 0) && html`<details style=${{ gridColumn: "2 / -1", overflowWrap: "anywhere" }}>
          <summary>${L("Postęp", "Progress")}</summary>
          ${metrykiPracyOmp(p)}${p.koszt != null && html`<small> · ${L("Koszt według cen API", "Cost at API prices")}</small>`}
          ${p.dziennik && html`<div style=${{ whiteSpace: "pre-wrap" }}>${p.dziennik}</div>`}</details>`}</li>`;
    })}</ul>`}
  </section>`;
}

Zasoby.daj({ PasekPodagentowOmp, podsumowaniePodagentow, czynnoscPodagenta, czasPodagenta, modelPodagenta });
