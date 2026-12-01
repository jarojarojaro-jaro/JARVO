// Pasek podagentów sesji omp nad kompozytorem rozmowy (pakiet „podagenci”, wejście w rdzeniu: PasekPodagentow
// w 37-podagenci.js): „3 podagentów pracuje” z nazwami, klik = lista (nazwa, stan, ostatnia czynność, model z poziomem myślenia, czas pracy).
// Widoczny także po końcu tury, dopóki podagenci pracują; po końcu wszystkich krótko „Podagenci skończyli” (serwer
// trzyma skończonych PO_KONCU_S, potem lista jest pusta i pasek znika). Zegar czasu pracy tyka tylko przy otwartej liście.

Object.assign(SLOWNIK.pl, {
  "pod.pracuje": { one: "{n} podagent pracuje", few: "{n} podagentów pracuje", many: "{n} podagentów pracuje", other: "{n} podagenta pracuje" },
  "pod.koniec": "Podagenci skończyli", "pod.lista": "Podagenci: {nazwa}", "pod.mysli": "myśli",
  "pod.gotowe_n": "gotowe {n}", "pod.przerwane_n": "przerwane {n}",
  "pod.st_pracuje": "pracuje", "pod.st_gotowe": "gotowy", "pod.st_przerwany": "przerwany", "pod.st_blad": "błąd",
});
Object.assign(SLOWNIK.en, {
  "pod.pracuje": { one: "{n} subagent working", other: "{n} subagents working" },
  "pod.koniec": "Subagents finished", "pod.lista": "Subagents: {nazwa}", "pod.mysli": "thinking",
  "pod.gotowe_n": "done {n}", "pod.przerwane_n": "interrupted {n}",
  "pod.st_pracuje": "working", "pod.st_gotowe": "done", "pod.st_przerwany": "interrupted", "pod.st_blad": "error",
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
  const dodatki = [s.pracuje && s.gotowe && T("pod.gotowe_n", { n: s.gotowe }), s.przerwane && T("pod.przerwane_n", { n: s.przerwane })].filter(Boolean);
  const pracujacy = lista.filter((p) => p.stan === "pracuje");
  const id = `j-po-l-${klucz.replace(/[^\w-]/g, "_")}`;
  return html`<section class=${cx("j-po", s.pracuje ? "is-pracuje" : "is-koniec", otwarte && "is-otwarte")} aria-label=${T("pod.lista", { nazwa })}>
    <button type="button" class="j-po-g" aria-expanded=${String(otwarte)} aria-controls=${id} onClick=${() => setOtwarte(!otwarte)}>
      <i class="j-po-k" aria-hidden="true"></i>
      <b class="j-po-t" aria-live="polite">${s.pracuje ? T("pod.pracuje", { n: s.pracuje }) : T("pod.koniec")}</b>
      ${dodatki.length > 0 && html`<small class="j-po-d">${dodatki.join(" · ")}</small>`}
      <span class="j-po-n">${(pracujacy.length ? pracujacy : lista).map((p) => p.nazwa).join(", ")}</span>
      <${Ikona} n=${otwarte ? "up" : "down"} r=${14} klasa="j-po-s"/>
    </button>
    ${otwarte && html`<ul class="j-po-l" id=${id}>${lista.map((p) => {
      const sek = czasPodagenta(p, teraz);
      return html`<li key=${p.nazwa} class=${`is-${p.stan}`}>
        <i class="j-po-k" aria-hidden="true"></i>
        <b class="j-po-nazwa">${p.nazwa}</b>
        <em class="j-po-st">${T(`pod.st_${p.stan}`)}</em>
        <span class="j-po-cz" title=${p.narzedzie || ""}>${czynnoscPodagenta(p)}</span>
        ${p.model && html`<span class="j-po-m" title=${p.model}>${modelPodagenta(p)}</span>`}
        <time class="j-po-czas">${sek == null ? "" : Czas.trwanie(sek)}</time></li>`;
    })}</ul>`}
  </section>`;
}

Zasoby.daj({ PasekPodagentowOmp, podsumowaniePodagentow, czynnoscPodagenta, czasPodagenta, modelPodagenta });
