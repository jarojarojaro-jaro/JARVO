// Stopka bloczka wpisywania (pakiet „stopka”, ładowany przy pierwszej otwartej rozmowie albo na starcie; docs/HQ.md „Kompozytor”): dolny rząd
// białego bloczka jak w czatach z agentami. Lewo, obok „Do:”: pigułki model (skrót nazwy), wysiłek myślenia (mała
// skala i poziom) i ⚡ tryb szybki (wyciszony, gdy wyłączony). Prawo, przy spinaczu: pierścień kontekstu z procentem okna
// (kolor uwagi od 80%). Klik w pigułkę otwiera wysuwkę nad nią (23.11 właściciel: „modele podzielone na subskrypcje,
// effort jakieś fajne grafiki, to ma być zajebiste”):
// - model: szukajka i dostawcy jako subskrypcje albo klucze API (zwijane, bieżący rozwinięty), w nich rodziny
//   (Opus, Sonnet, DeepSeek…) od najnowszych, przy modelu okno kontekstu i znak myślenia;
// - wysiłek: skala słupków od „off” do „max” z opisem poziomu pod kursorem, strzałki ← → i Enter;
// - kontekst: duży pierścień, tokeny, koszt, ostatnia kompresja i „Skompresuj teraz” z polem „na czym się skupić”.
// Wybór idzie komendą (/model, /effort, /fast, /compact), więc zostaje w rozmowie jak w terminalu. Dane:
// GET /rozmowy/{id}/licznik od razu po każdej zmianie pliku sesji (zdarzenie `watek.os`: krok, kompresja, zmiana modelu
// albo myślenia w terminalu), co 2 s w trakcie pracy panelu, inaczej co 30 s; w ukrytej karcie przeglądarki nie pyta.

Object.assign(SLOWNIK.pl, {
  "limity.etykieta": "Limit planu", "limity.zuzyte": "zużyte {p}%", "tryb.lekki": "Tryb lekki", "tryb.pelny": "Pełny Jarvo",
  "tryb.auto": "Automatycznie", "tryb.tytul": "Tryb rozmowy", "tryb.opis_lekki": "Krótka instrukcja, bez narzędzi floty, szybka odpowiedź.",
  "tryb.opis_pelny": "Wszystkie narzędzia floty, pamięć i skille.",
  "tryb.opis_auto": "Lekki dla małych modeli lokalnych, pełny dla dużych i chmury.",
  "tryb.ciaglosc": "W trybie lekkim model widzi tylko tekst rozmowy (bez wyników narzędzi z trybu pełnego).",
});
Object.assign(SLOWNIK.en, {
  "limity.etykieta": "Plan limit", "limity.zuzyte": "{p}% used", "tryb.lekki": "Light mode", "tryb.pelny": "Full Jarvo",
  "tryb.auto": "Automatic", "tryb.tytul": "Conversation mode", "tryb.opis_lekki": "Short prompt, no fleet tools, fast reply.",
  "tryb.opis_pelny": "All fleet tools, memory and skills.",
  "tryb.opis_auto": "Light for small local models, full for large and cloud models.",
  "tryb.ciaglosc": "In light mode the model only sees conversation text (without tool outputs from full mode).",
});

const krotko = (n) => (n >= 1e6 ? `${(n / 1e6).toFixed(1).replace(/\.0$/, "")}M` : n >= 1e3 ? `${(n / 1e3).toFixed(n >= 1e4 ? 0 : 1)}k` : String(n || 0));
const dolary = (x) => `$${Number(x || 0).toFixed(2)}`;
const godzina = (s) => Czas.godzina(s);

// nazwy poziomów wprost (23.11 właściciel: „nie głęboko, szeroko, dokładnie, po prostu off, auto, low… max”)
const NAZWA_WYSILKU = { off: "OFF", minimal: "MINIMAL", low: "LOW", medium: "MEDIUM", high: "HIGH", xhigh: "EXTRA HIGH", max: "MAX" };
const nazwaWysilku = (p) => (p ? NAZWA_WYSILKU[p] || String(p).toUpperCase() : "AUTO");

function Pierscien({ p, r = 7, w = 16, grubosc = 2 }) {
  const o = 2 * Math.PI * r, c = r + grubosc;
  return html`<svg class="j-pier" viewBox=${`0 0 ${2 * c} ${2 * c}`} width=${w} height=${w} aria-hidden="true">
    <circle cx=${c} cy=${c} r=${r} class="j-pier-t" stroke-width=${grubosc}/>
    <circle cx=${c} cy=${c} r=${r} class="j-pier-w" stroke-width=${grubosc} transform=${`rotate(-90 ${c} ${c})`}
      stroke-dasharray=${`${(o * Math.min(100, Math.max(0, p || 0))) / 100} ${o}`}/></svg>`;
}

// mała skala w pigułce wysiłku: 5 słupków, pełnych tyle, ile poziom (off 0, max 5; domyślne = puste)
function Slupki({ poziom }) {
  const n = ["off", "minimal", "low", "medium", "high", "xhigh", "max"].indexOf(poziom);
  const pelne = n < 0 ? 0 : Math.round((n * 5) / 6);
  return html`<svg class="j-slupki" viewBox="0 0 17 12" width="17" height="12" aria-hidden="true">
    ${[0, 1, 2, 3, 4].map((i) => html`<rect key=${i} x=${i * 3.5} y=${10 - i * 2.4} width="2.2" height=${2 + i * 2.4}
      class=${i < pelne ? "is-pelny" : ""}/>`)}</svg>`;
}

// wysuwka nad pigułką: Esc i klik obok zamykają, fokus wraca do pigułki. Na telefonie (< 640 px) arkusz od dołu ekranu
// na całą szerokość z zasłoną (28.11 właściciel: „wybieranie modeli i effortu na mobile mega laggy i zbugowany”):
// bez dwóch przebiegów pomiaru, w zasięgu kciuka, stuknięcie w zasłonę tylko zamyka (nie trafia w rozmowę pod spodem).
// Model, wysiłek i limit pokazujemy razem z ramką, także w arkuszu.
// Na biurku pozycja nad pigułką liczona też po zmianie rozmiaru treści (lista dochodzi po „Wczytuję…”), a fokus wchodzi
// do środka, gdy wysuwka jest już widoczna (ukrytej przeglądarka nie daje fokusu, więc strzałki nie działały).
function Wysuwka({ kotwica, onZamknij, etykieta, klasa, children }) {
  const ref = useRef(null);
  const arkusz = useTelefon();
  useWarstwa(true, onZamknij, ref, { pulapka: false });
  const [miejsce, setMiejsce] = useState(arkusz ? null : { visibility: "hidden" });
  const [tresc, setTresc] = useState(!arkusz || klasa === "is-limit" || klasa === "is-model" || klasa === "is-wysilek");
  useEffect(() => {
    if (tresc) return undefined;
    const r = requestAnimationFrame(() => setTresc(true));
    return () => cancelAnimationFrame(r);
  }, [tresc]);
  React.useLayoutEffect(() => {
    if (arkusz) return undefined;
    const el = ref.current;
    const ustaw = () => {
      const r = kotwica.getBoundingClientRect(), w = el.offsetWidth, h = el.offsetHeight;
      const left = Math.max(8, Math.min(r.left, window.innerWidth - w - 8));
      const top = r.top - 8 - h >= 8 ? r.top - 8 - h : Math.min(r.bottom + 8, window.innerHeight - h - 8);
      setMiejsce((m) => (m && m.left === left && m.top === top ? m : { left, top }));
    };
    ustaw();
    const ro = typeof ResizeObserver === "function" ? new ResizeObserver(ustaw) : null;
    if (ro) ro.observe(el);
    return () => { if (ro) ro.disconnect(); };
  }, [arkusz]);
  const widoczna = arkusz || !(miejsce && miejsce.visibility);
  useEffect(() => {
    const el = ref.current;
    if (!widoczna || !el || arkusz || el.contains(document.activeElement)) return;
    const f = [...el.querySelectorAll("[data-fokus]")].find((x) => x.offsetParent !== null);
    (f || el).focus({ preventScroll: true });
  }, [widoczna, children]);
  useEffect(() => {
    // zasłona arkusza zamyka sama, kliknięciem: zamknięcie już na pointerdown oddałoby „click” rozmowie pod spodem
    const obok = (e) => { const c = e.target; if (ref.current && !ref.current.contains(c) && !kotwica.contains(c) && !(c.classList && c.classList.contains("j-wys-tlo"))) onZamknij(); };
    const t = setTimeout(() => document.addEventListener("pointerdown", obok), 0);
    return () => { clearTimeout(t); document.removeEventListener("pointerdown", obok); };
  }, []);
  return html`${arkusz && html`<div class="j-wys-tlo" onClick=${onZamknij}></div>`}
    <div class=${cx("j-wys", klasa, arkusz && "is-arkusz")} role="dialog" aria-label=${etykieta} ref=${ref} tabIndex="-1" style=${arkusz ? null : miejsce}>${tresc ? children : null}</div>`;
}

// strzałki ↑ ↓ między przyciskami listy (i z pola szukania do pierwszego)
function strzalki(e, kontener, selektor) {
  if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
  const p = [...kontener.querySelectorAll(selektor)];
  if (!p.length) return;
  e.preventDefault();
  const i = p.indexOf(document.activeElement);
  (e.key === "ArrowDown" ? p[Math.min(p.length - 1, i + 1)] : i <= 0 ? kontener.querySelector("input") || p[0] : p[i - 1]).focus();
}

const KOLEJNOSC_RODZIN = ["Opus", "Sonnet", "Fable", "Mythos", "Haiku"];
// rodzina z nazwy modelu: „Claude Opus 5.5” → Opus, „DeepSeek V4 Flash” → DeepSeek, „GPT-5.4” → GPT
const rodzina = (n) => { const s = String(n || "").split(/\s+/); return (s[0] === "Claude" && s[1] ? s[1] : s[0].split(/[-/]/)[0]) || "?"; };
const bezRodziny = (n) => String(n || "").replace(/^Claude\s+/, "");

// porównanie nazw z liczbami („Opus 4.10” po „Opus 4.9”): jeden Collator, bo localeCompare z opcjami tworzy go przy
// każdym porównaniu (sortowanie 105 modeli Command Code to ok. 700 porównań)
const PO_NAZWIE = new Intl.Collator(undefined, { numeric: true });

const czyZewnetrzny = (g) => !!(g && (g.zewnetrzny || g.rodzaj === "zewnetrzny" || /-acp$/i.test(String(g.slug || ""))));
const ZEWNETRZNY_OPIS = () => L(
  "Zewnętrzny agent: pracuje własnymi narzędziami, bez narzędzi floty (terminal Jarva, telefony, Komputer, lista zadań)",
  "External agent: works with its own tools, without fleet tools (Jarvo terminal, phones, Computer, task list)"
);

// „Dodaj model”: w rozmowie z sesją omp (`onDodaj`) formularz klucza tej sesji (pakiet „kluczomp”, 33-klucz-omp.js),
// inaczej sekcja Model w Ustawieniach (klucze floty Hermesa)
function ModelWybor({ o, onWybierz, plany, dodatek = null, onDodaj = null, onLokalny = null, onZamknij = null }) {
  const [q, setQ] = useState("");
  const [doPotwierdzenia, setPotw] = useState(null);
  const potw = doPotwierdzenia && o.modele.find((m) => tenModel(m, doPotwierdzenia) && m.grupa === doPotwierdzenia.grupa);
  const telefon = useTelefon();
  const biezacy = o.modele.find((m) => m.biezacy);
  const grupa = biezacy && o.grupy.find((g) => g.slug === biezacy.grupa);
  const konto = plany && plany[o.zaplecze || "hermes"];
  const plan = grupa && konto && konto[slugLimitu(grupa.slug)];
  const [otwarte, setOtwarte] = useState(() => new Map());
  const [wyniki, setWyniki] = useState(() => new Map());
  const ref = useRef(null);
  const fraza = q.trim().toLowerCase();
  const sekcje = useMemo(() => {
    const grupy = o.grupy.filter((g) => g.zalogowany !== false).sort((a, b) => (biezacy && b.slug === biezacy.grupa) - (biezacy && a.slug === biezacy.grupa)
      || (a.rodzaj === "klucz") - (b.rodzaj === "klucz"));
    return grupy.map((g) => {
      const lista = o.modele.filter((m) => m.grupa === g.slug && (!fraza || `${m.nazwa} ${m.model}`.toLowerCase().includes(fraza)));
      const rodziny = new Map();
      for (const m of lista) { const r = rodzina(m.nazwa); if (!rodziny.has(r)) rodziny.set(r, []); rodziny.get(r).push(m); }
      const pozycja = (r) => { const i = KOLEJNOSC_RODZIN.indexOf(r); return i < 0 ? 99 : i; };
      const pierwsza = biezacy && g.slug === biezacy.grupa ? rodzina(biezacy.nazwa) : null;
      const posortowane = [...rodziny.entries()].sort((a, b) => (b[0] === pierwsza) - (a[0] === pierwsza)
        || pozycja(a[0]) - pozycja(b[0]) || a[0].localeCompare(b[0]))
        .map(([r, ms]) => [r, ms.sort((a, b) => (b === biezacy) - (a === biezacy) || PO_NAZWIE.compare(b.nazwa, a.nazwa))]);
      return { g, lista, rodziny: posortowane };
    }).filter((s) => s.lista.length);
  }, [o, fraza]);
  // niezalogowani dostawcy tylko wtedy, gdy na nim stoi ta rozmowa (11.12 właściciel: lista ma pokazywać to, co działa;
  // logowanie i klucze są pod „Dodaj model”)
  const niezalogowane = useMemo(() => o.grupy.filter((g) => g.zalogowany === false && g.biezacy
    && (!fraza || `${g.nazwa} ${g.slug}`.toLowerCase().includes(fraza))), [o, fraza]);
  const rozwinieta = (g) => fraza ? (wyniki.get(g.slug) ?? true)
    : (otwarte.get(g.slug) ?? (g === grupa || g.rodzaj === "lokalny" || sekcje.length === 1));
  const przelacz = (slug, rozwin) => (fraza ? setWyniki : setOtwarte)((s) => new Map(s).set(slug, rozwin));
  const idzDoModelu = () => { if (onZamknij) onZamknij(); Trasa.idz({ widok: "ustawienia", sekcja: "model" }); };
  const agentFloty = o.agent_floty !== false && o.zaplecze !== "omp";
  const klikModel = (m, g) => {
    if (!m.biezacy && agentFloty && czyZewnetrzny(g)) { setPotw(m); return; }
    setPotw(null);
    onWybierz(m);
  };
  return html`<div class="j-wm" ref=${ref} onKeyDown=${(e) => strzalki(e, ref.current, ".j-wm-m, .j-wm-g:not(.is-niezal)")}>
    <div class="j-wys-g j-wm-wybrany"><span class="j-wys-t">${L("Wybrany model", "Selected model")}</span>
      <strong>${biezacy ? bezRodziny(biezacy.nazwa) : o.model}</strong>
      ${grupa && html`<span>${grupa.nazwa} · ${o.zaplecze === "omp" ? "omp" : "Hermes"}${plan ? ` · ${plan}`
        : grupa.rodzaj === "subskrypcja" ? L(" · plan niepotwierdzony", " · plan unconfirmed") : ""}</span>`}</div>
    ${dodatek}
    <label class="j-wm-szukaj"><${Ikona} n="search" r=${14}/>
      <input type="search" data-fokus=${telefon ? undefined : ""} value=${q} placeholder=${L("Szukaj modelu…", "Search models…")}
        aria-label=${L("Szukaj modelu", "Search models")} onInput=${(e) => { setQ(e.currentTarget.value); if (wyniki.size) setWyniki(new Map()); }}
        onKeyDown=${(e) => { if (e.key === "Enter") { const s0 = sekcje.find(({ g }) => rozwinieta(g)); if (s0) klikModel(s0.rodziny[0][1][0], s0.g); } }}/></label>
    ${potw && html`<div class="j-wm-potw" role="alertdialog" aria-label=${L("Potwierdzenie zewnętrznego agenta", "External agent confirmation")}>
      <p class="j-wm-potw-t">${L(`Przełączyć ${o.agent_nazwa || "agenta"} na ${bezRodziny(potw.nazwa)}?`, `Switch ${o.agent_nazwa || "agent"} to ${bezRodziny(potw.nazwa)}?`)}</p>
      <p class="j-wm-potw-o">${ZEWNETRZNY_OPIS()}</p>
      <div class="j-wm-potw-b">
        <button type="button" class="j-wm-potw-tak" data-potwierdz-zewn="" onClick=${() => { setPotw(null); onWybierz(potw); }}>${L("Tak, przełącz", "Yes, switch")}</button>
        <button type="button" class="j-wm-potw-nie" onClick=${() => setPotw(null)}>${L("Anuluj", "Cancel")}</button>
      </div>
    </div>`}
    <div class="j-wm-lista">
      ${sekcje.map(({ g, lista, rodziny }) => {
        const rozw = rozwinieta(g);
        const zewn = czyZewnetrzny(g);
        return html`<section key=${g.slug} class=${cx("j-wm-sek", rozw && "is-rozw", zewn && "is-zewn")}>
          <button type="button" class="j-wm-g" aria-expanded=${String(rozw)} onClick=${() => przelacz(g.slug, !rozw)}>
            <${Ikona} n="right" r=${12}/><span class="j-wm-gn">${g.nazwa}</span>
            <span class=${cx("j-wm-rodzaj", g.rodzaj === "klucz" && "is-klucz", g.rodzaj === "lokalny" && "is-lokalny", zewn && "is-zewn")}>${zewn
              ? L("zewnętrzny agent", "external agent") : g.rodzaj === "klucz"
              ? L("klucz API · za tokeny", "API key · per token") : g.rodzaj === "lokalny" ? L("bez opłat", "free")
              : g === grupa && plan ? plan : g === grupa ? L("wybrany", "selected") : L("subskrypcja", "subscription")}</span>
            <span class="j-rozpych"></span><span class="j-wm-ile">${lista.length}</span></button>
          ${rozw && zewn && html`<p class="j-wm-uwaga" role="note">${ZEWNETRZNY_OPIS()}</p>`}
          ${rozw && rodziny.map(([r, ms]) => html`<div key=${r} class="j-wm-rod">
            <div class="j-wm-rn">${r}</div>
            ${ms.map((m) => html`<button key=${m.model} type="button" class=${cx("j-wm-m", m.biezacy && "is-biez")}
              aria-current=${m.biezacy ? "true" : undefined} title=${m.model} onClick=${() => klikModel(m, g)}>
              <span class="j-wm-mn">${bezRodziny(m.nazwa)}</span><span class="j-rozpych"></span>
              ${m.okno > 0 && html`<span class="j-wm-okno">${krotko(m.okno)}</span>`}
              <span class="j-wm-ok">${m.biezacy ? html`<${Ikona} n="check" r=${14}/>` : null}</span></button>`)}
          </div>`)}
        </section>`;
      })}
      ${niezalogowane.map((g) => html`<div key=${g.slug} class="j-wm-sek is-niezal" data-niezalogowany=${g.slug}>
        <div class="j-wm-g is-niezal" aria-disabled="true">
          <span class="j-wm-gn">${g.nazwa}</span>
          <span class="j-wm-rodzaj is-niezal">${g.powod === "serwer" ? L("serwer nie odpowiada", "server offline") : L("zaloguj się", "sign in")}</span>
          <span class="j-rozpych"></span>
          <button type="button" class="j-wm-zaloguj" onClick=${idzDoModelu}>${L("Zaloguj", "Sign in")}</button>
        </div>
      </div>`)}
      ${!sekcje.length && !niezalogowane.length && html`<p class="j-wm-pusto">${fraza
        ? L("Nie ma takiego modelu.", "No such model.")
        : L("Brak modeli do wyboru. Podłącz dostawcę albo zainstaluj model lokalny.", "No models available. Connect a provider or install a local model.")}</p>`}
      ${o.niepelne && html`<p class="j-wm-pusto is-uwaga" role="status">${L("Brama Hermesa teraz nie odpowiada, więc lista jest niepełna. Otwórz okno za chwilę.",
        "The Hermes gateway does not answer right now, so the list is incomplete. Open the window again shortly.")}</p>`}
    </div>
    ${onLokalny && html`<button type="button" class="j-wm-dodaj" data-lokalny="" onClick=${onLokalny}>
      <${Ikona} n="cpu" r=${14}/><span>${L("Zainstaluj model lokalny", "Install local model")}</span></button>`}
    <button type="button" class="j-wm-dodaj is-glowny" data-dodaj-model="" onClick=${() => (onDodaj ? onDodaj() : idzDoModelu())}>
      <${Ikona} n="plus" r=${14}/><span>${L("Dodaj model", "Add model")}</span></button></div>`;
}

// wysiłek jako obrotomierz (23.11 właściciel: kolorowa tęcza „do poprawy”, wcześniej „męsko, 007 Bond”): czarna
// tarcza w stalowym pierścieniu, stalowa podziałka, czerwone pole ostatnich dwóch poziomów jak redline, cienki
// bursztynowy łuk do wybranego poziomu i czerwona wskazówka ze sprężystym ruchem za kursorem albo strzałkami.
// Na tarczy nazwa poziomu i jego kod. Klik w tarczę, puszczenie suwaka albo Enter ustawia poziom (cicho, bez wpisu
// w rozmowie); bez kursora wskazówka stoi na bieżącym poziomie. Palcem: przeciągnięcie po tarczy i puszczenie ustawia
// poziom (wcześniej wskazówka wracała, bo dotyk nie daje „click” po ruchu), stuknięcie jak klik.
// Tarcza to trzy warstwy SVG jednej wielkości: tło (podziałka, łuki, opisy, przerysowywane tylko przy zmianie poziomu),
// wskazówka (osobny element obracany transformacją CSS: kompozytor animuje ją bez przerysowania tarczy z filtrami)
// i oś z nazwą poziomu na wierzchu, w tej samej kolejności rysowania co jeden SVG.
const ZEGAR = { cx: 140, cy: 124, r: 88, od: 210, luk: 240 };
const katPoziomu = (i, n) => ZEGAR.od - (ZEGAR.luk * i) / Math.max(1, n - 1);
const punkt = (kat, r) => [ZEGAR.cx + r * Math.cos((kat * Math.PI) / 180), ZEGAR.cy - r * Math.sin((kat * Math.PI) / 180)];
const lukMiedzy = (a, b, r) => { const [x0, y0] = punkt(a, r), [x1, y1] = punkt(b, r); return `M${x0} ${y0} A${r} ${r} 0 ${a - b > 180 ? 1 : 0} 1 ${x1} ${y1}`; };

function TarczaTlo({ n, czerwone }) {
  return html`<defs>
      <radialGradient id="j-ww-tarcza" cx="50%" cy="45%" r="60%"><stop offset="0" stop-color="#1b1c20"/><stop offset="1" stop-color="#050506"/></radialGradient>
      <linearGradient id="j-ww-stal" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#e4e4e8"/>
        <stop offset=".45" stop-color="#4a4b52"/><stop offset=".7" stop-color="#9a9ba3"/><stop offset="1" stop-color="#2a2b30"/></linearGradient>
      <radialGradient id="j-ww-os" cx="35%" cy="30%" r="80%"><stop offset="0" stop-color="#f2f2f4"/><stop offset="1" stop-color="#3a3b40"/></radialGradient>
    </defs>
    <circle cx=${ZEGAR.cx} cy=${ZEGAR.cy} r=${ZEGAR.r + 30} class="j-ww-ramka"/>
    <circle cx=${ZEGAR.cx} cy=${ZEGAR.cy} r=${ZEGAR.r + 27} fill="url(#j-ww-tarcza)"/>
    <path d=${lukMiedzy(katPoziomu(czerwone, n), ZEGAR.od - ZEGAR.luk, ZEGAR.r + 4)} class="j-ww-redline"/>
    <path d=${lukMiedzy(ZEGAR.od, ZEGAR.od - ZEGAR.luk, ZEGAR.r - 6)} class="j-ww-tor"/>`;
}

function TarczaPodzialka({ n, czerwone }) {
  return Array.from({ length: 49 }, (_, k) => {
    const kat = ZEGAR.od - (ZEGAR.luk * k) / 48, [ax, ay] = punkt(kat, ZEGAR.r + 1), [bx, by] = punkt(kat, ZEGAR.r + (k % 4 ? 6 : 9));
    return html`<line key=${k} class=${cx("j-ww-drob", kat <= katPoziomu(czerwone, n) + 0.01 && "is-red")} x1=${ax} y1=${ay} x2=${bx} y2=${by}/>`;
  });
}

function WysilekWybor({ poziomy, biezacy, onWybierz }) {
  const n = poziomy.length;
  const i0 = poziomy.indexOf(biezacy);
  const [pod, setPod] = useState(null);
  const dotyk = useRef(null);                         // {x, y, ruch}: palec na tarczy od pointerdown
  const wybrany = useRef(null);                       // jeden wybór na gest (puszczenie suwaka i Enter to ten sam)
  const i = pod != null ? pod : i0;
  const p = i >= 0 ? poziomy[i] : null;
  const tytul = nazwaWysilku(p);
  const czerwone = Math.max(1, n - 2);                // od tego poziomu pole czerwone (xhigh, max)
  const tlo = useMemo(() => html`<${TarczaTlo} n=${n} czerwone=${czerwone}/><${TarczaPodzialka} n=${n} czerwone=${czerwone}/>`, [n, czerwone]);
  const wybierz = (q) => { if (q && wybrany.current !== q) { wybrany.current = q; onWybierz(q); } };
  // kąt kursora nad tarczą → najbliższy poziom
  const zKursora = (e) => {
    const r = e.currentTarget.getBoundingClientRect(), s = r.width / 280;
    const dx = (e.clientX - r.left) / s - ZEGAR.cx, dy = ZEGAR.cy - (e.clientY - r.top) / s;
    let kat = (Math.atan2(dy, dx) * 180) / Math.PI;
    if (kat < -90) kat += 360;
    const k = Math.round(((ZEGAR.od - Math.max(ZEGAR.od - ZEGAR.luk, Math.min(ZEGAR.od, kat))) / ZEGAR.luk) * (n - 1));
    return Math.max(0, Math.min(n - 1, k));
  };
  const naDol = (e) => {
    if (e.pointerType === "mouse") return;
    dotyk.current = { x: e.clientX, y: e.clientY, ruch: false };
    try { e.currentTarget.setPointerCapture(e.pointerId); } catch (_) { /* bez przechwytu: ruch tylko nad tarczą */ }
    setPod(zKursora(e));
  };
  const ruch = (e) => {
    const d = dotyk.current;
    if (d && !d.ruch && Math.abs(e.clientX - d.x) + Math.abs(e.clientY - d.y) > 8) d.ruch = true;
    setPod(zKursora(e));
  };
  // palec po ruchu: wybór przy puszczeniu (po ruchu nie ma „click”); stuknięcie bez ruchu wybiera „click”
  const naGore = (e) => { const d = dotyk.current; dotyk.current = null; if (d && d.ruch) wybierz(poziomy[zKursora(e)]); };
  const katW = i >= 0 ? katPoziomu(i, n) : ZEGAR.od;
  return html`<div class=${cx("j-ww", i >= czerwone && "is-red")}>
    <div class="j-wys-g"><span class="j-wys-t">${L("Wysiłek myślenia", "Thinking effort")}</span>
      <span class="j-wys-teraz">${biezacy || "auto"}</span></div>
    <div class="j-ww-zegar" aria-hidden="true" onPointerDown=${naDol} onPointerMove=${ruch} onPointerUp=${naGore}
      onPointerCancel=${() => { dotyk.current = null; setPod(null); }}
      onPointerLeave=${() => { if (!dotyk.current) setPod(null); }} onClick=${(e) => wybierz(poziomy[zKursora(e)])}>
      <svg viewBox="0 0 280 228">
        ${tlo}
        ${i > 0 && html`<path d=${lukMiedzy(ZEGAR.od, katW, ZEGAR.r - 6)} class="j-ww-pelny"/>`}
        ${poziomy.map((q, k) => {
          const kat = katPoziomu(k, n), [ax, ay] = punkt(kat, ZEGAR.r - 1), [bx, by] = punkt(kat, ZEGAR.r + 13), [lx, ly] = punkt(kat, ZEGAR.r - 20);
          return html`<g key=${q} class=${cx("j-ww-tik", k === i && "is-on", k >= czerwone && "is-red")}>
            <line x1=${ax} y1=${ay} x2=${bx} y2=${by}/>
            <text x=${lx} y=${ly + 3.5} text-anchor="middle">${q === "minimal" ? "min" : q === "medium" ? "med" : q}</text></g>`;
        })}
      </svg>
      <svg viewBox="0 0 280 228" class="j-ww-wsk" style=${{ transform: `rotate(${90 - katW}deg)` }}>
        <path d=${`M${ZEGAR.cx - 3} ${ZEGAR.cy + 16} L${ZEGAR.cx} ${ZEGAR.cy - ZEGAR.r + 4} L${ZEGAR.cx + 3} ${ZEGAR.cy + 16} Z`}/></svg>
      <svg viewBox="0 0 280 228">
        <circle cx=${ZEGAR.cx} cy=${ZEGAR.cy} r="9" fill="url(#j-ww-os)"/><circle cx=${ZEGAR.cx} cy=${ZEGAR.cy} r="3" class="j-ww-os2"/>
        <text x=${ZEGAR.cx} y=${ZEGAR.cy + 50} text-anchor="middle" class="j-ww-tytul">${tytul}</text></svg>
    </div>
    <input type="range" class="j-ww-suwak" data-fokus min="0" max=${n - 1} step="1" value=${Math.max(0, i)}
      aria-label=${L("Wysiłek myślenia", "Thinking effort")} aria-valuetext=${p || "auto"}
      onInput=${(e) => setPod(Number(e.currentTarget.value))}
      onPointerUp=${(e) => wybierz(poziomy[Number(e.currentTarget.value)])}
      onKeyDown=${(e) => { if (e.key === "Enter") { e.preventDefault(); wybierz(poziomy[Math.max(0, i)]); } }}/>
  </div>`;
}

function KontekstWybor({ d, onKomenda }) {
  const [skup, setSkup] = useState("");
  const telefon = useTelefon();                       // na telefonie bez fokusu w polu: klawiatura nie wyskakuje sama
  const zaj = d.okno ? Math.round(d.procent) : null;
  const k = d.kompresja;
  return html`<div class="j-wk">
    <div class="j-wys-g"><span class="j-wys-t">${L("Kontekst", "Context")}</span>
      <span class="j-wys-teraz">${krotkiModel(d.model)}</span></div>
    <div class="j-wk-gora">
      <div class=${cx("j-wk-pier", zaj >= 80 && "is-duzo")}><${Pierscien} p=${d.procent} r=${30} w=${76} grubosc=${5}/>
        <span class="j-wk-proc">${zaj != null ? `${zaj}%` : "?"}</span></div>
      <div class="j-wk-liczby">
        <div class="j-wk-duza">${d.szacunek ? "≈" : ""}${krotko(d.kontekst)}<small>${d.okno ? ` / ${krotko(d.okno)}` : ""}</small></div>
        <div class="j-wk-pod">${L("tokenów w oknie modelu", "tokens in the model window")}</div>
        ${k && k.po > 0 && html`<div class="j-wk-komp"><${Ikona} n="repeat" r=${12}/>
          ${L(`kompresja ${godzina(k.czas)}: ${krotko(k.przed)} → ${krotko(k.po)}`, `compacted ${godzina(k.czas)}: ${krotko(k.przed)} → ${krotko(k.po)}`)}</div>`}
      </div>
    </div>
    <dl class="j-wk-tab">
      <dt>${L("Wejście", "Input")}</dt><dd>${krotko(d.wejscie)}</dd>
      <dt>${L("Wyjście", "Output")}</dt><dd>${krotko(d.wyjscie)}</dd>
      ${(d.cache_odczyt || d.cache_zapis) ? html`<dt>Cache</dt><dd>${krotko(d.cache_odczyt)} / ${krotko(d.cache_zapis)}</dd>` : null}
      ${d.koszt > 0 && html`<dt>${L("Koszt", "Cost")}</dt><dd>${d.koszt_dzis > 0 ? L(`dziś ${dolary(d.koszt_dzis)} · sesja ${dolary(d.koszt)}`, `today ${dolary(d.koszt_dzis)} · session ${dolary(d.koszt)}`) : dolary(d.koszt)}</dd>`}
    </dl>
    ${d.koszt > 0 && html`<p class="j-wk-uw">${L("Ceny API jako równoważnik; przy subskrypcji to nie jest rachunek.", "API prices as an equivalent; not a bill on a subscription.")}</p>`}
    ${d.zaplecze === "omp" ? html`<form class="j-wk-komp-f" onSubmit=${(e) => { e.preventDefault(); onKomenda(`/compact${skup.trim() ? ` ${skup.trim()}` : ""}`); }}>
        <input type="text" data-fokus=${telefon ? undefined : ""} value=${skup} onInput=${(e) => setSkup(e.currentTarget.value)}
          placeholder=${L("Na czym się skupić (opcjonalnie)", "What to focus on (optional)")} aria-label=${L("Na czym się skupić", "What to focus on")}/>
        <button type="submit" class="j-wk-btn"><${Ikona} n="repeat" r=${14}/><span>${L("Skompresuj teraz", "Compact now")}</span></button></form>`
      : html`<button type="button" class="j-wk-btn is-cichy" onClick=${() => onKomenda("/context")}>${L("Szczegóły (/context)", "Details (/context)")}</button>`}
  </div>`;
}

// Limit planu rozmówcy (GET /limity): konto dostawcy z licznika, dwa paski (5 h, tydzień) z procentem; klik = wysuwka
// z planem i odnowieniem. Na widoku odświeżany co minutę, a od razu po końcu tury dowolnego rozmówcy, po otwarciu
// wysuwki i po powrocie do karty ze stanem starszym niż 30 s (limit zresetowany u dostawcy w innej karcie). Te dwa
// ostatnie pytają samego dostawcę (`NA_ZYWO`): omp trzyma raport ok. 5 min i po resecie pokazywał starą liczbę (24.12).
const NA_ZYWO = 2;
const LIMITY_CO_MS = 50 * 1000;                 // próg dla odpytania co minutę
const LIMITY_PO_POWROCIE_MS = 30 * 1000;
const LIMITY = { t: 0, d: null, w: null, sluchacze: new Set(), stany: {}, brudne: false, timerKonca: 0 };
function limityWczytaj(teraz) {
  if (document.hidden || LIMITY.w) { if (teraz) LIMITY.brudne = Math.max(+teraz, +LIMITY.brudne); return; }
  if (!teraz && !LIMITY.brudne && Date.now() - LIMITY.t < LIMITY_CO_MS) return;
  const swieze = Math.max(+teraz, +LIMITY.brudne);
  LIMITY.brudne = false;
  const zmiana = LIMITY.zmiana;
  const pokaz = (x) => {
    if (LIMITY.zmiana !== zmiana || !x) return;
    LIMITY.d = x;
    LIMITY.t = Date.now();
    LIMITY.sluchacze.forEach((f) => f());
  };
  LIMITY.w = api.limity(swieze, pokaz).then(pokaz, () => {}).finally(() => {
    LIMITY.w = null;
    if (LIMITY.brudne && !document.hidden) limityWczytaj(LIMITY.brudne);
  });
}
function limityPoTurze() {
  if (document.hidden) { LIMITY.brudne = true; return; }
  if (!LIMITY.timerKonca) LIMITY.timerKonca = setTimeout(() => { LIMITY.timerKonca = 0; limityWczytaj(true); }, 300);
}
function useLimity() {
  const [d, setD] = useState(LIMITY.d);
  useEffect(() => {
    const pokaz = () => setD(LIMITY.d);
    LIMITY.sluchacze.add(pokaz);
    pokaz();
    const r0 = (typeof sklep !== "undefined" && sklep.stan && sklep.stan().rozmowcy) || [];
    for (const r of r0) if (r && r.klucz && !(r.klucz in LIMITY.stany)) LIMITY.stany[r.klucz] = r.stan;
    const tik = () => limityWczytaj(false);
    const wrocil = () => limityWczytaj(!document.hidden && Date.now() - LIMITY.t > LIMITY_PO_POWROCIE_MS && NA_ZYWO);
    tik();
    const t = setInterval(tik, 60 * 1000);
    const haki = typeof Strumien !== "undefined" && Strumien.naZdarzenie ? [
      Strumien.naZdarzenie("przebieg.koniec", () => limityPoTurze()),
      Strumien.naZdarzenie("rozmowca.stan", (z) => {
        if (!z || !z.klucz) return;
        const pop = LIMITY.stany[z.klucz];
        LIMITY.stany[z.klucz] = z.stan;
        if (pop === "pracuje" && z.stan !== "pracuje") limityPoTurze();
      }),
    ] : [];
    document.addEventListener("visibilitychange", wrocil);
    return () => {
      LIMITY.sluchacze.delete(pokaz);
      if (!LIMITY.sluchacze.size && LIMITY.timerKonca) { clearTimeout(LIMITY.timerKonca); LIMITY.timerKonca = 0; }
      clearInterval(t);
      haki.forEach((f) => f && f());
      document.removeEventListener("visibilitychange", wrocil);
    };
  }, []);
  return d;
}
const slugLimitu = (d) => String(d || "").startsWith("commandcode") ? "commandcode" : d;
const kontoLimitu = (limity, d) => limity?.paski?.[d.zaplecze === "omp" ? "omp" : "hermes"]?.find((x) => x.id === slugLimitu(d.dostawca));
const poziomLimitu = (p) => (p >= 95 ? "is-blad" : p >= 80 ? "is-duzo" : "");

function otworzLimit() {
  if (!LIMITY.w && Date.now() - LIMITY.t >= LIMITY_PO_POWROCIE_MS) limityWczytaj(NA_ZYWO);
}

function LimitWybor({ konto }) {
  return html`<div class="j-wl">
    <div class="j-wys-g"><span class="j-wys-t">${konto.nazwa}</span>${konto.plan && html`<span class="j-wys-teraz">${konto.plan}</span>`}</div>
    ${konto.okna.map((o) => {
      const p = Math.round(o.procent);
      return html`<div key=${o.id} class=${cx("j-wl-o", poziomLimitu(p))}>
        <span class="j-wl-n">${T(`limity.${o.id}_pelna`)}</span><b>${p}%</b>
        <span class="j-wl-pasek" role="meter" aria-label=${T(`limity.${o.id}_pelna`)} aria-valuemin="0" aria-valuemax="100" aria-valuenow=${p}><i style=${{ width: `${Math.min(100, p)}%` }}></i></span>
        <small>${o.reset ? T("limity.reset", { kiedy: `${Czas.data(o.reset)}, ${Czas.godzina(o.reset)}` }).replace(/^, /, "") : ""}</small></div>`;
    })}
    ${konto.reset_uzyty && html`<small class="j-wl-reset">${Czas.resetUzyty(konto.reset_uzyty)}</small>`}
  </div>`;
}

// Lista w pamięci karty zostaje widoczna podczas odświeżania. Model i dostawca z licznika
// identyfikują zestaw poziomów wysiłku, także gdy poprzednie zapytanie jeszcze trwa.
const OPCJE_MS = 30 * 1000;                        // 12.12: model dodany do serwera lokalnego ma być widać od razu
const OPCJE = new Map();
function listaOpcji(klucz, model, pobierz) {
  const x = OPCJE.get(klucz);
  if (x && x.model === model) {
    if (x.w) return x.w;
    if (x.t && Date.now() - x.t < OPCJE_MS) return Promise.resolve(x.o);
  }
  // Lista modeli może zostać z poprzedniej odpowiedzi, ale jej skala wysiłku należy do oModel.
  const wpis = { model, t: 0, o: x?.o, oModel: x?.oModel };
  OPCJE.set(klucz, wpis);
  wpis.w = pobierz().then((r) => {
    wpis.w = null;
    wpis.o = r.opcje;
    wpis.oModel = model;
    wpis.odswiezana = r.odswiezana;
    // Lista niepełna, pusta albo odświeżana na serwerze: następne otwarcie pyta na nowo.
    if (!r.odswiezana && !r.opcje.niepelne && r.opcje.modele?.length) wpis.t = Date.now();
    return wpis.o;
  }, (e) => { wpis.w = null; throw e; });
  return wpis.w;
}
function opcjeWatku(watek, model = "") {
  return listaOpcji(watek, model, () => api.rozmowy.opcje(watek));
}
const opcjeZPamieci = (klucz) => OPCJE.get(klucz)?.o || null;
// Odświeżenie mogło wycofać model lub zmienić adres podłączenia między wyświetleniem a kliknięciem.
function nadalDostepny(klucz, m) {
  const o = opcjeZPamieci(klucz);
  if (o?.modele.some((x) => tenModel(x, m) && x.grupa === m.grupa && x.podlacz === m.podlacz)
      && !o.grupy?.some((g) => g.slug === m.grupa && g.zalogowany === false)) return true;
  Komunikaty.pokaz(L("Lista modeli się zmieniła. Wybierz model ponownie.", "The model list changed. Choose a model again."), { rodzaj: "blad" });
  return false;
}

// Jedno przygotowanie po pokazaniu pigułki. Zmiana rozmowy lub ukrycie karty
// przed wolną chwilą odwołuje pracę. Nie ma zegara odpytywania w tle.
function usePrzygotujOpcje(klucz, model, pobierz) {
  const ref = useRef(null);
  useEffect(() => {
    const el = ref.current;
    if (!el || model == null) return;
    let anuluj, widoczna = typeof IntersectionObserver !== "function";
    const sprawdz = () => {
      if (anuluj) { anuluj(); anuluj = null; }
      if (!widoczna || document.hidden) return;
      const start = () => {
        if (document.hidden || !el.getClientRects().length) return;
        koniec();
        pobierz();
      };
      if (window.requestIdleCallback) {
        const id = window.requestIdleCallback(start, { timeout: 500 });
        anuluj = () => window.cancelIdleCallback(id);
      } else {
        const id = setTimeout(start, 50);
        anuluj = () => clearTimeout(id);
      }
    };
    const obserwator = widoczna ? null : new IntersectionObserver((wpisy) => { widoczna = wpisy.at(-1).isIntersecting; sprawdz(); });
    const koniec = () => {
      obserwator?.disconnect();
      document.removeEventListener("visibilitychange", sprawdz);
      anuluj?.();
    };
    document.addEventListener("visibilitychange", sprawdz);
    if (obserwator) obserwator.observe(el);
    else sprawdz();
    return koniec;
  }, [klucz, model]);
  return ref;
}
// serwer modeli na tym komputerze do profili (lokalne.rs); po nim opcje wszystkich rozmów pytane na nowo
const podlaczLokalny = (adres) => zadanie("POST", "/app/lokalne", { adres }).then((r) => {
  OPCJE.clear();
  return r;
});
// stan z licznika (zmiana z terminala albo przed chwilą z panelu) wygrywa z zapamiętanymi opcjami
function zLicznikiem(o, d) {
  if (!o) return o;
  const slug = (v) => String(v || "").replace(/^custom:/, "");
  const pasuje = (m) => m.model === d.model && (!d.dostawca || slug(m.provider || m.grupa) === slug(d.dostawca));
  const wybrany = o.modele.find((m) => m.biezacy && pasuje(m)) || o.modele.find(pasuje);
  if (o.model === d.model && o.wysilek === d.wysilek && o.fast === d.fast
      && o.modele.every((m) => !!m.biezacy === (m === wybrany))) return o;
  return { ...o, model: d.model, wysilek: d.wysilek, fast: d.fast,
    modele: o.modele.map((m) => (!!m.biezacy === (m === wybrany) ? m : { ...m, biezacy: m === wybrany })) };
}
// Model Local AI (llama-swap na serwerze GPU, rust/jarvo-logika-instalacji/src/local_ai.rs): Hermes podaje dostawcę `custom:local-ai` (albo
// `local-ai`), omp model `local-ai/<id>`. Wynik: id modelu w llama-swap albo "" (inny dostawca)
function modelLokalny(dostawca, model) {
  const d = String(dostawca || "").trim().toLowerCase().replace(/^custom:/, "").replace(/\s+/g, "-");
  const m = String(model || "").trim();
  return (d ? d === "local-ai" : /^local-ai\//i.test(m)) ? m.replace(/^local-ai\//i, "") : "";
}
// sklep `lokalne` (wątek → model Local AI) z licznika stopki: 90-app.js WidokRozmowcy stawia obok rozmowy REACTOR
function zLokalnym(s, watek, d) {
  const m = modelLokalny(d.dostawca, d.model);
  return !watek || ((s.lokalne || {})[watek] || "") === m ? s : { ...s, lokalne: { ...s.lokalne, [watek]: m } };
}
// sklep `tryby` (wątek → tryb_info z licznika stopki): 31-watek.js BanerTrybu pokazuje plakietkę i ostrzeżenie
function zTrybem(s, watek, tryb) {
  if (!watek) return s;
  const byl = (s.tryby || {})[watek] || null;
  if (JSON.stringify(byl) === JSON.stringify(tryb || null)) return s;
  return { ...s, tryby: { ...(s.tryby || {}), [watek]: tryb || null } };
}

function TrybWybor({ info, onWybierz }) {
  const powod = (isPL() ? info.powod : info.powod_en || info.powod) || "";
  const wybor = info.wybor || "auto";
  const opcje = [
    ["auto", T("tryb.auto"), T("tryb.opis_auto")],
    ["lekki", T("tryb.lekki"), T("tryb.opis_lekki")],
    ["pelny", T("tryb.pelny"), T("tryb.opis_pelny")],
  ];
  return html`<div class="j-wys-g"><span class="j-wys-t">${T("tryb.tytul")}</span>
      <span class="j-wys-teraz">${info.tryb === "lekki" ? T("tryb.lekki") : T("tryb.pelny")}</span></div>
    ${powod && html`<p class="j-tryb-powod">${powod}</p>`}
    <div class="j-tryb-lista">${opcje.map(([k, naz, opis]) => html`<button key=${k} type="button"
      class=${cx("j-tryb-opcja", wybor === k && "is-akt")} onClick=${() => onWybierz(k)}>
      <b>${naz}</b><span>${opis}</span></button>`)}</div>
    <p class="j-tryb-nota">${T("tryb.ciaglosc")}</p>`;
}

function Stopka({ watek }) {
  const praca = useSklep((s) => Os.doZatrzymania(Object.values(s.przebiegi).filter((p) => p.watek_id === watek)).length > 0);
  const [d, setD] = useState(null);
  const [nr, setNr] = useState(0);
  const [zmianyModelu, setZmianyModelu] = useState(0);
  const [menu, setMenu] = useState(null);           // {co: model|wysilek|kontekst|limit, kotwica, o}
  const limity = useLimity();
  const telefon = useTelefon();
  useEffect(() => {
    let zywy = true, t = 0, w = 0, ostatnio = 0;
    const tik = async () => {
      clearTimeout(t);
      if (!document.hidden) {
        ostatnio = Date.now();
        // ta sama odpowiedź nie rysuje stopki na nowo
        try { const r = await api.rozmowy.licznik(watek); if (zywy) setD((s) => (JSON.stringify(s) === JSON.stringify(r.licznik) ? s : r.licznik)); } catch (_) { /* bez stopki */ }
      }
      if (zywy) t = setTimeout(tik, praca ? 2000 : 30000);
    };
    // plik sesji się zmienił (terminal: krok, /compact, model, myślenie): licznik od razu, najwyżej raz na sekundę
    const zmiana = (x) => {
      if (x.watek_id !== watek || w) return;
      w = setTimeout(() => { w = 0; tik(); }, Math.max(150, 1000 - (Date.now() - ostatnio)));
    };
    const haki = [
      Strumien.naZdarzenie("watek.os", zmiana),
      Strumien.naZdarzenie("przebieg.koniec", zmiana),
      Strumien.naZdarzenie("watek.wpis", (x) => {
        const typ = x && x.wpis && x.wpis.dane && x.wpis.dane.typ;
        if (typ === "komenda" || typ === "tryb_zmiana") zmiana(x);
      }),
    ];
    const widok = () => { if (!document.hidden) tik(); };
    document.addEventListener("visibilitychange", widok);
    tik();
    return () => { zywy = false; clearTimeout(t); clearTimeout(w); haki.forEach((f) => f()); document.removeEventListener("visibilitychange", widok); };
  }, [watek, praca, nr]);
  const jest = !!(d && (d.model || d.kontekst || d.wejscie));
  // model Local AI dla REACTORA obok rozmowy (90-app.js) oraz tryb lekki/pełny dla paska w 31-watek.js
  const dModel = d ? d.model : "", dDostawca = d ? d.dostawca : "", dTryb = d ? d.tryb : null;
  useEffect(() => { if (dModel) sklep.ustaw((s) => zLokalnym(s, watek, { model: dModel, dostawca: dDostawca })); }, [watek, dModel, dDostawca]);
  useEffect(() => { sklep.ustaw((s) => zTrybem(s, watek, dTryb)); }, [watek, dTryb]);
  const modelOpcji = `${dDostawca}:${dModel}`;
  const odswiezOpcje = (naZyczenie = false) => {
    if (zmianyModelu) return;
    const wynik = opcjeWatku(watek, modelOpcji);
    const wpis = OPCJE.get(watek);
    wynik.then((o) => {
      if (wpis !== OPCJE.get(watek)) return;
      if (o.model !== dModel) wpis.t = 0;
      setMenu((m) => m?.watek === watek && (m.o !== o || o.model !== dModel)
        ? { ...m, o, oModel: wpis.oModel, blad: o.model !== dModel ? modelOpcji : null } : m);
    }, (e) => {
      if (wpis !== OPCJE.get(watek)) return;
      if (naZyczenie) akcje._blad(e);
      setMenu((m) => m?.watek === watek ? { ...m, blad: modelOpcji } : m);
    });
  };
  const pigulki = usePrzygotujOpcje(watek, jest && !zmianyModelu ? modelOpcji : null, odswiezOpcje);
  if (!jest) return html`<span class="j-rozpych"></span>`;
  // model, wysiłek i tryb szybki cicho (stan widać w stopce, bez wpisu w rozmowie); odmowa jako komunikat. Pigułka
  // pokazuje wybór od razu (licznik po komendzie potwierdza albo cofa), opcje po zmianie modelu trzeba pobrać na nowo
  const kom = async (t) => {
    setMenu(null);
    const [, nazwa, arg] = /^\/(\w+)\s*(\S*)/.exec(t) || [];
    const cicho = /^(model|effort|fast)$/.test(nazwa || "");
    // wybór z wysuwki: Hermes „/model <id> --provider <slug>”, omp „/model <dostawca>/<id>” (dostawca od razu, REACTOR)
    const prov = (/\s--provider\s+(\S+)/.exec(t) || [])[1];
    if (nazwa === "model" && arg) setD((s) => {
      if (!s) return s;
      const dost = prov || (s.zaplecze === "omp" ? (/^([^/]+)\//.exec(arg) || [])[1] || "" : s.dostawca);
      return { ...s, model: arg, dostawca: dost, tryb: modelLokalny(dost, arg) ? s.tryb : null };
    });
    if (nazwa === "effort" && arg) setD((s) => s && { ...s, wysilek: arg });
    if (nazwa === "fast" && arg) setD((s) => s && { ...s, fast: arg === "on" });
    // Nie pytaj o poziomy dla optymistycznego wyboru przed wykonaniem komendy.
    if (nazwa === "model") setZmianyModelu((n) => n + 1);
    let udane = false;
    try {
      const odp = await Komendy.wykonaj({ watek, tekst: t, cicho });
      const w = odp && odp.wynik;
      if (cicho && w && w.ok === false) Komunikaty.pokaz(String((isPL() ? w.wynik : w.wynik_en || w.wynik) || "").replace(/[`*]/g, ""), { rodzaj: "blad" });
      else udane = true;
    } catch (e) { akcje._blad(e); }
    if (nazwa === "model") {
      const wpis = OPCJE.get(watek);
      if (wpis) OPCJE.set(watek, { o: wpis.o });
      setZmianyModelu((n) => n - 1);
    }
    setNr((n) => n + 1);
    return udane;
  };
  const otworz = (co, e) => {
    const kotwica = e.currentTarget;
    if (menu && menu.kotwica === kotwica) { setMenu(null); return; }
    if (co === "fast") { kom(`/fast ${d.fast ? "off" : "on"}`); return; }
    if (co === "limit") otworzLimit();
    else if (co === "model" && !zmianyModelu && Date.now() - LIMITY.t > LIMITY_PO_POWROCIE_MS) limityWczytaj(true);
    if (co === "kontekst" || co === "limit" || co === "tryb") { setMenu({ co, kotwica }); return; }
    const wpis = OPCJE.get(watek);
    setMenu({ co, kotwica, watek, o: wpis?.o, oModel: wpis?.oModel });
    odswiezOpcje(true);
  };
  const poZapisie = () => {
    OPCJE.clear();
    odswiezOpcje(true);
  };
  const wrocDoModeli = () => {
    const wpis = OPCJE.get(watek);
    setMenu((m) => m && { ...m, co: "model", o: wpis?.o, oModel: wpis?.oModel, blad: null });
    if (!wpis?.o) odswiezOpcje();
  };
  const zaj = d.okno ? Math.round(d.procent) : null;
  const konto = kontoLimitu(limity, d);
  const dymek = `${L("Kontekst", "Context")}: ${d.szacunek ? "≈" : ""}${krotko(d.kontekst)}${d.okno ? ` / ${krotko(d.okno)} (${zaj}%)` : ""}`;
  // dotknięcie pigułki (pointerdown przed „click”) już pyta o opcje, jeśli pamięć jest pusta albo stara
  const pig = (co, tresc, tip, klasa) => html`<button type="button" class=${cx("j-pig", klasa, menu && menu.co === co && "is-otw")} title=${tip}
    aria-haspopup=${co === "fast" ? undefined : "dialog"} aria-expanded=${co === "fast" ? undefined : String(!!(menu && menu.co === co))}
    onPointerDown=${!zmianyModelu && (co === "model" || co === "wysilek") ? () => opcjeWatku(watek, modelOpcji).catch(() => {}) : undefined}
    onClick=${(e) => otworz(co, e)}>${tresc}</button>`;
  const zamknij = () => setMenu(null);
  // model z serwera na tym komputerze, którego profile jeszcze nie znają (`podlacz`): najpierw podpięcie
  // (POST /app/lokalne, rust/jarvo-logika-instalacji/src/local_ai.rs), potem zwykłe /model
  const wybierz = async (m) => {
    if (!nadalDostepny(watek, m)) { wrocDoModeli(); return; }
    if (m.biezacy) { zamknij(); return; }
    if (m.podlacz) {
      zamknij();
      try {
        const r = await podlaczLokalny(m.podlacz);
        Komunikaty.pokaz(isPL() ? r.uwaga : r.uwaga_en || r.uwaga);
      } catch (e) { akcje._blad(e); return; }
    }
    kom(Komendy.komendaModelu(m));
  };
  const o = menu && zLicznikiem(menu.o, d);
  const wczytuje = (tytul, teraz) => html`<div class="j-wys-g"><span class="j-wys-t">${tytul}</span><span class="j-wys-teraz">${teraz}</span></div>
    <p class="j-wm-pusto" role="status">${menu.blad === modelOpcji
      ? L("Nie udało się pobrać listy. Otwórz okno ponownie.", "Could not load choices. Reopen this window to try again.")
      : L("Wczytuję…", "Loading…")}</p>`;
  const trybPowod = dTryb ? ((isPL() ? dTryb.powod : dTryb.powod_en || dTryb.powod) || "") : "";
  const trybKlasa = dTryb && dTryb.tryb === "lekki" ? "is-lekki" : "";
  return html`<span class="j-pig-w" ref=${pigulki}>
      ${pig("model", krotkiModel(d.model), `${d.model}: ${L("kliknij, żeby zmienić model", "click to change the model")}`)}
      ${dTryb && dTryb.lokalny && pig("tryb", dTryb.tryb === "lekki" ? T("tryb.lekki") : T("tryb.pelny"),
        trybPowod || T("tryb.tytul"), cx("j-pig-tryb", trybKlasa))}
      ${pig("wysilek", html`<${Slupki} poziom=${d.wysilek}/><span>${d.wysilek || L("domyślne", "default")}</span>`,
        L("Wysiłek myślenia: kliknij, żeby zmienić", "Thinking effort: click to change"), "is-zb")}
      ${d.fast_dostepny && pig("fast", html`<${Ikona} n="bolt" r=${14}/><span class="j-sr">${L("Tryb szybki", "Fast mode")}</span>`,
        L(`Tryb szybki ${d.fast ? "włączony" : "wyłączony"}: kliknij, żeby przełączyć`, `Fast mode ${d.fast ? "on" : "off"}: click to toggle`),
        cx("is-zb", "is-fast", !d.fast && "is-wyc"))}
    </span><span class="j-rozpych"></span>
    ${konto && pig("limit", html`<span class="j-lim" aria-hidden="true">${konto.okna.map((o) => html`<i key=${o.id}
        class=${poziomLimitu(o.procent)}><b style=${{ width: `${Math.min(100, o.procent)}%` }}></b></i>`)}</span>
      <span>${konto.okna.map((o) => `${Math.round(o.procent)}%`).join(" · ")}</span>`,
      `${konto.nazwa}${konto.plan ? ` ${konto.plan}` : ""}: ${konto.okna.map((o) => `${T(`limity.${o.id}_pelna`)} ${T("limity.zuzyte", { p: Math.round(o.procent) })}`).join(", ")}`,
      cx("j-pig-l", poziomLimitu(Math.max(...konto.okna.map((o) => o.procent)))))}
    ${pig("kontekst", html`<${Pierscien} p=${d.procent}/><span>${zaj != null ? `${zaj}%` : krotko(d.kontekst)}</span>`,
      dymek, cx("j-pig-k", zaj >= 80 && "is-duzo"))}
    ${menu && menu.co === "limit" && konto && html`<${Wysuwka} kotwica=${menu.kotwica} onZamknij=${zamknij} etykieta=${T("limity.etykieta")} klasa="is-limit">
      <${LimitWybor} konto=${konto}/></${Wysuwka}>`}
    ${menu && menu.co === "model" && html`<${Wysuwka} kotwica=${menu.kotwica} onZamknij=${zamknij} etykieta=${L("Wybór modelu", "Model picker")} klasa="is-model">
      ${o ? html`<${ModelWybor} o=${o} plany=${limity?.plany} onWybierz=${wybierz} onZamknij=${zamknij}
          onDodaj=${o.sesja ? () => setMenu((m) => m && { ...m, co: "klucz" }) : null}
          onLokalny=${o.zaplecze === "omp" ? null : () => setMenu((m) => m && { ...m, co: "lokalny" })}
          dodatek=${telefon && html`<button type="button" class="j-wm-wys" onClick=${() => setMenu((m) => m && { ...m, co: "wysilek" })}>
            <${Slupki} poziom=${d.wysilek}/><span>${L("Wysiłek myślenia", "Thinking effort")}</span><span class="j-rozpych"></span>
            <b>${nazwaWysilku(d.wysilek)}</b><${Ikona} n="right" r=${12}/></button>`}/>`
        : wczytuje(L("Wybrany model", "Selected model"), [d.dostawca, krotkiModel(d.model)].filter(Boolean).join(" · "))}</${Wysuwka}>`}
    ${menu && menu.co === "klucz" && o && o.sesja && html`<${Wysuwka} kotwica=${menu.kotwica} onZamknij=${zamknij} etykieta=${L("Klucz API sesji", "Session API key")} klasa="is-model is-klucz">
      <${Leniwy} pakiet="kluczomp" nazwa="KluczOmp" sesja=${o.sesja} zastepczy=${wczytuje(L("Klucz API", "API key"), o.sesja.nazwa)}
        onWroc=${wrocDoModeli}
        onZapisano=${poZapisie}/></${Wysuwka}>`}
    ${menu && menu.co === "lokalny" && html`<${Wysuwka} kotwica=${menu.kotwica} onZamknij=${zamknij} etykieta=${L("Model na tym komputerze", "Model on this computer")} klasa="is-model is-klucz">
      <${Leniwy} pakiet="kluczomp" nazwa="ModelLokalny" zastepczy=${wczytuje(L("Na tym komputerze", "On this computer"), "")}
        onWroc=${wrocDoModeli}
        onRozmawiaj=${async (m) => {
          const udane = await kom(Komendy.komendaModelu({ model: m.model, provider: m.provider || "local-ai" }));
          if (udane) Komunikaty.pokaz(L(`Rozmawiasz teraz z modelem ${m.nazwa || m.model}.`, `Now chatting with ${m.nazwa || m.model}.`));
        }}
        onZapisano=${poZapisie}/></${Wysuwka}>`}
    ${menu && menu.co === "tryb" && dTryb && html`<${Wysuwka} kotwica=${menu.kotwica} onZamknij=${zamknij} etykieta=${T("tryb.tytul")} klasa="is-tryb">
      <${TrybWybor} info=${dTryb} onWybierz=${(t) => kom(`/tryb ${t}`)}/></${Wysuwka}>`}
    ${menu && menu.co === "wysilek" && html`<${Wysuwka} kotwica=${menu.kotwica} onZamknij=${zamknij} etykieta=${L("Wysiłek myślenia", "Thinking effort")} klasa="is-wysilek">
      ${!zmianyModelu && menu.oModel === modelOpcji && menu.o?.model === dModel
        ? html`<${WysilekWybor} poziomy=${o.poziomy} biezacy=${o.wysilek} onWybierz=${(p) => kom(`/effort ${p}`)}/>`
        : wczytuje(L("Wysiłek myślenia", "Thinking effort"), d.wysilek || "auto")}</${Wysuwka}>`}
    ${menu && menu.co === "kontekst" && html`<${Wysuwka} kotwica=${menu.kotwica} onZamknij=${zamknij} etykieta=${L("Kontekst rozmowy", "Conversation context")} klasa="is-kontekst">
      <${KontekstWybor} d=${d} onKomenda=${kom}/></${Wysuwka}>`}`;
}

// Wybór modelu na starcie i w #/nowa (1.12 właściciel: „chcę wysłać lokalnemu modelowi, a nie mogę wybrać”): ta sama
// lista (GET /opcje?agent=, Wykonawca.opcje jak stopka) i ten sam ModelWybor dla koordynatora zakładanej rozmowy, zanim
// rozmowa powstanie. Pigułka pokazuje model, na którym rozmowa i tak by poszła (domyślny agenta); inny wybór czeka
// w sklepie (`model_startu`) i idzie z POST /rozmowy (16-akcje.js), więc pierwsza tura już na nim (trasy_rozmow.model_startu).
const tenModel = (m, x) => m.model === x.model && m.provider === x.provider;
// wybór w liście startu: null = domyślny agenta (bez wyboru rozmowy), inaczej {model, provider} do POST /rozmowy
const wyborStartu = (o, m) => (o.modele.some((x) => x.biezacy && tenModel(x, m)) ? null : { model: m.model, provider: m.provider });
// Odczyt nazwy nie podaje dostawcy. Jeśli model się nie zmienił, zachowaj oznaczenie z listy.
function zDomyslnym(lista, profil) {
  const model = profil?.model;
  if (model && lista.model === model) return lista;
  let wybrany;
  if (model) {
    for (const m of lista.modele) {
      if (m.model !== model) continue;
      if (wybrany) { wybrany = null; break; }
      wybrany = m;
    }
  }
  return { ...lista, model, modele: lista.modele.map((m) => !!m.biezacy === (m === wybrany) ? m : { ...m, biezacy: m === wybrany }) };
}
// lista do ModelWybor z zaznaczonym wyborem startu (bez wyboru: domyślny z opcji)
const listaStartu = (o, wybor) => (wybor ? { ...o, modele: o.modele.map((m) => ({ ...m, biezacy: tenModel(m, wybor) })) } : o);

function ModelStartu({ agent }) {
  const limity = useLimity();
  const [o, setO] = useState(null);
  const [menu, setMenu] = useState(null);              // {kotwica, co: "model"|"lokalny"}
  const [blad, setBlad] = useState(false);
  const wybor = useSklep((s) => s.model_startu || null);
  // Zamknięcie lub awaria listy nie przerywa sprawdzania nazwy. Dopiero gotowa lista zastępuje odczyt pigułki.
  const kolejnosc = useRef({ nazwa: 0, lista: 0 });
  const url = `/opcje?agent=${encodeURIComponent(agent || "")}`;
  const listaStartowa = () => listaOpcji(url, "", () => zadanie("GET", url));
  const pokazListe = (dane) => {
    if (dane === opcjeZPamieci(url)) setMenu((m) => m?.url === url && m.lista !== dane ? { ...m, lista: dane } : m);
  };
  const wczytaj = (lista, ponownie = 0) => {
    const rodzaj = lista ? "lista" : "nazwa";
    const nr = ++kolejnosc.current[rodzaj];
    const poprzednia = lista && opcjeZPamieci(url);
    const wynik = lista ? listaStartowa() : zadanie("GET", `${url}&tylko=model`).then((r) => r.opcje);
    wynik.then((dane) => {
      if (nr !== kolejnosc.current[rodzaj]) return;
      const wpis = OPCJE.get(url);
      if (lista && (dane === poprzednia || wpis?.odswiezana)) {
        // Wynik z pamięci karty lub serwera nie zastępuje odczytu domyślnego modelu.
        pokazListe(dane);
      } else {
        if (lista) kolejnosc.current.nazwa++;
        else if (wpis?.o && wpis.o.model !== dane.model) wpis.t = 0;
        setO(dane);
        setBlad(false);
      }
      // Tylko otwarty wybierak dopytuje o wynik odświeżenia na serwerze.
      if (lista && wpis?.odswiezana && ponownie < 3) setTimeout(() => { if (nr === kolejnosc.current.lista) wczytaj(true, ponownie + 1); }, 1000);
    }, (e) => {
      if (nr !== kolejnosc.current[rodzaj] || ponownie) return;
      if (lista) {
        akcje._blad(e);
        if (!opcjeZPamieci(url)) setMenu((m) => m?.co === "model" ? null : m);
        return;
      }
      setBlad(true);
      if (!e.status || e.status >= 500) setTimeout(() => { if (nr === kolejnosc.current.nazwa) wczytaj(false); }, 5000);
    });
  };
  const pigulki = usePrzygotujOpcje(url, o?.model && !o.modele ? o.model : null,
    () => listaStartowa().then(pokazListe, () => {}));
  useEffect(() => {
    setO(null);
    setMenu(null);
    setBlad(false);
    wczytaj(false);
    return () => { kolejnosc.current.nazwa++; kolejnosc.current.lista++; sklep.ustaw({ model_startu: null }); };
  }, [agent]);
  // Bez wyboru wiadomość idzie na domyślnym modelu z serwera, który mógł się zmienić na innym urządzeniu: do odpowiedzi
  // pigułka nie podaje żadnej nazwy, także tej z ostatniego wejścia.
  const model = wybor ? wybor.model : o ? o.model : "";
  if (o && !model) return html`<span class="j-rozpych"></span>`;
  const napis = model ? krotkiModel(model) : blad ? L("Model niepotwierdzony", "Model not confirmed") : L("Sprawdzam model…", "Checking model…");
  const podpowiedz = model || !blad ? `${model || napis}: ${L("kliknij, żeby zmienić model", "click to change the model")}`
    : L("Nie udało się sprawdzić, który model odpowie. Kliknij, żeby spróbować ponownie.", "Could not check which model will reply. Click to try again.");
  // Zamknięty wybierak nie dopytuje już o wynik odświeżenia.
  const zamknij = () => { kolejnosc.current.lista++; setMenu(null); };
  const zapamietana = menu && (opcjeZPamieci(url) || menu.lista);
  const lista = zapamietana && zDomyslnym(zapamietana, o);
  const wrocDoModeli = () => {
    const aktualna = opcjeZPamieci(url);
    setMenu((m) => m && { ...m, co: "model", lista: aktualna });
    if (!aktualna) wczytaj(true);
  };
  const wybierz = async (m) => {
    if (!nadalDostepny(url, m)) { wrocDoModeli(); return; }
    zamknij();
    if (m.podlacz) {
      try { const r = await podlaczLokalny(m.podlacz); Komunikaty.pokaz(isPL() ? r.uwaga : r.uwaga_en || r.uwaga); } catch (e) { akcje._blad(e); return; }
    }
    sklep.ustaw({ model_startu: wyborStartu(lista, m) });
  };
  const wczytuje = (tytul) => html`<div class="j-wys-g"><span class="j-wys-t">${tytul}</span></div>
    <p class="j-wm-pusto" role="status">${L("Wczytuję…", "Loading…")}</p>`;
  return html`<span class="j-pig-w" ref=${pigulki}><button type="button" class=${cx("j-pig", menu && "is-otw")} aria-haspopup="dialog"
      aria-expanded=${String(!!menu)} title=${podpowiedz}
      onClick=${(e) => {
        if (menu) { zamknij(); return; }
        if (blad) wczytaj(false);
        setMenu({ kotwica: e.currentTarget, co: "model", url, lista: opcjeZPamieci(url) });
        wczytaj(true);
      }}>${napis}</button></span><span class="j-rozpych"></span>
    ${menu && menu.co === "model" && html`<${Wysuwka} kotwica=${menu.kotwica} onZamknij=${zamknij} etykieta=${L("Wybór modelu", "Model picker")} klasa="is-model">
      ${lista ? html`<${ModelWybor} o=${listaStartu(lista, wybor)} plany=${limity?.plany} onWybierz=${wybierz} onZamknij=${zamknij}
        onLokalny=${lista.zaplecze === "omp" ? null : () => setMenu((m) => m && { ...m, co: "lokalny" })}/>` : wczytuje(L("Wybór modelu", "Model picker"))}</${Wysuwka}>`}
    ${menu && menu.co === "lokalny" && html`<${Wysuwka} kotwica=${menu.kotwica} onZamknij=${zamknij} etykieta=${L("Model na tym komputerze", "Model on this computer")} klasa="is-model is-klucz">
      <${Leniwy} pakiet="kluczomp" nazwa="ModelLokalny" zastepczy=${wczytuje(L("Na tym komputerze", "On this computer"))}
        onWroc=${wrocDoModeli}
        onRozmawiaj=${(m) => {
          zamknij();
          sklep.ustaw({ model_startu: { model: m.model, provider: m.provider || "local-ai" } });
          OPCJE.clear();
          wczytaj(false);
          Komunikaty.pokaz(L(`Wybrano model ${m.nazwa || m.model} na pierwszą wiadomość.`, `Selected ${m.nazwa || m.model} for your next message.`));
        }}
        onZapisano=${() => { OPCJE.clear(); wczytaj(true); }}/></${Wysuwka}>`}`;
}

function limityPoZapisie(wynik) {
  LIMITY.zmiana = {};
  LIMITY.d = wynik;
  LIMITY.t = wynik ? Date.now() : 0;
  LIMITY.sluchacze.forEach((f) => f());
  OPCJE.clear();
}
Zasoby.daj({ Stopka, ModelStartu, limityPoZapisie, ostatnieLimity: () => LIMITY.d });
