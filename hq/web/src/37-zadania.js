// Zadania zlecone w rozmowie (pakiet „podagenci”): karty przekazane przez Jarva i podagenci Hermesa z jednej tury stoją
// w jednym zwijanym bloku pod wiadomością, która je zapowiada (Os.widok, rodzaj „zespol”). Wiersz otwiera kartę pracy
// (35-karty.js) albo dziennik podagenta. Lista i wiersz są te same co w pasku prac (37-podagenci-pasek.js). Gdy bloku
// z trwającym zadaniem nie widać, nad polem wiadomości stoi „Wróć do zadań” i prowadzi do najnowszego takiego bloku.

Object.assign(SLOWNIK.pl, {
  "pod.zadania": { one: "{n} zadanie", few: "{n} zadania", many: "{n} zadań", other: "{n} zadania" },
  "pod.gotowe": { one: "{n} gotowe", few: "{n} gotowe", many: "{n} gotowych", other: "{n} gotowego" },
  "pod.blokada": { one: "{n} zablokowane", few: "{n} zablokowane", many: "{n} zablokowanych", other: "{n} zablokowanego" },
  "pod.blad": { one: "{n} nieudane", few: "{n} nieudane", many: "{n} nieudanych", other: "{n} nieudanego" },
  "pod.trwa": "{n} w toku", "pod.kolejka": "{n} w kolejce", "pod.odczyt": "sprawdzam stan ({n})",
  "pod.powrot": "Wróć do zadań",
});
Object.assign(SLOWNIK.en, {
  "pod.zadania": { one: "{n} task", other: "{n} tasks" },
  "pod.gotowe": { one: "{n} done", other: "{n} done" },
  "pod.blokada": { one: "{n} blocked", other: "{n} blocked" }, "pod.blad": { one: "{n} failed", other: "{n} failed" },
  "pod.trwa": "{n} in progress", "pod.kolejka": "{n} queued", "pod.odczyt": "checking status ({n})",
  "pod.powrot": "Back to tasks",
});

// Hermes: identyfikator karty przeżywa ponowienie; podagent w tle ma numer tylko w obrębie delegacji.
const STAN_PODAGENTA = { completed: ["gotowe", "done"], interrupted: ["przerwane", "interrupted"], failed: ["błąd", "failed"],
  error: ["błąd", "error"], timeout: ["za długo", "timed out"], cancelled: ["anulowane", "cancelled"], stopped: ["zatrzymane", "stopped"] };

function zadaniaZespolu(grupa, karty, delegacje) {
  const lista = grupa.karty.map((x) => {
    const id = x.karta.task_id, k = kartaZadania(x, karty[id]) || x.karta, etap = k.etap;
    const stan = !etap ? "odczyt" : etap === "czeka" ? "kolejka"
      : etap === "gotowe" ? etap : etap === "porzucona" ? "blad" : etap === "zablokowana"
      ? "blokada" : "pracuje";
    const koniec = k.koniec || (stan !== "pracuje" && stan !== "kolejka" && stan !== "odczyt" && k.ostatnio);
    const teraz = stan === "gotowe" ? bezZnakowMd(k.podsumowanie || x.wynik) : stan === "pracuje" ? terazKarty(k) : powodKarty(k);
    return { id, x, stan, nazwa: nazwaAgenta(k.agent || x.karta.agent), opis: tytulKarty(k.tytul || x.karta.tytul || x.tekst),
      etap: etap ? opisEtapu(k) : L("Wczytuję…", "Loading…"),
      od: stan === "pracuje" ? k.od : null,
      czas_s: k.od && koniec ? Math.max(0, koniec - k.od) : null,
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
        teraz: z.koniec ? bezZnakowMd(z.wynik) : z.czynnosc || L("zaczyna…", "starting…") });
    }
  }
  return lista;
}

// Kolor grupy mówi jej najpilniejszy stan: błąd, przeszkoda, praca, a gdy nic nie trwa, wynik.
// Klasa stanu jest ta sama co u rozmówcy (praca zleconego zadania to „w tle”), więc czerwień zostaje błędom.
const PILNOSC_ZADAN = ["blad", "blokada", "pracuje", "kolejka", "odczyt", "gotowe"];
const klasaZadania = (stan) => `is-${stan === "pracuje" ? "w_tle" : stan}`;
const klasaZadan = (lista) => klasaZadania(PILNOSC_ZADAN.find((s) => lista.some((p) => p.stan === s)));

function naglowekZadan(lista) {
  const ile = { pracuje: 0, kolejka: 0, gotowe: 0, blokada: 0, blad: 0, odczyt: 0 };
  for (const p of lista) ile[p.stan]++;
  const stany = Object.keys(ile).filter((s) => ile[s]).map((s) => T(`pod.${s === "pracuje" ? "trwa" : s}`, { n: ile[s] }));
  return `${T("pod.zadania", { n: lista.length })}: ${stany.join(", ")}`;
}

const dziennikiPodagentow = new Map();
const kluczDziennika = (watek, p) => `${watek}|${p.did}|${p.z.nr}`;
const pobierzDziennik = (watek, p) => czytajRaz(dziennikiPodagentow, kluczDziennika(watek, p),
  () => zadanie("GET", `/rozmowy/${encodeURIComponent(watek)}/podagenci/${p.did}/${p.z.nr}`));

function DziennikPodagenta({ watek, p }) {
  const [linie, setLinie] = useState(() => dziennikiPodagentow.get(kluczDziennika(watek, p))?.dane?.linie || null);
  const { did, z } = p;
  useEffect(() => {
    let zyje = true, t = null;
    const pobierz = () => pobierzDziennik(watek, p)
      .then((d) => { if (zyje) setLinie(d.linie || []); }).catch(() => { if (zyje) setLinie([]); })
      .finally(() => { if (zyje && !z.koniec) t = setTimeout(pobierz, 3000); });
    pobierz();
    return () => { zyje = false; clearTimeout(t); };
  }, [watek, did, z.nr, z.koniec]);
  return html`<div class="j-po-p">
    ${p.opis && html`<p>${p.opis}</p>`}
    ${z.wynik && html`<${TrescMd} tekst=${z.wynik} klasa="j-msg-t"/>`}
    ${z.bledy > 0 && html`<p class="j-po-zastoj">${L("Błędy", "Errors")}: ${z.bledy}</p>`}
    <pre class="j-po-log" style=${{ minHeight: "4em" }}>${linie == null ? html`<${Spinner}/> ${L("Wczytuję…", "Loading…")} ${p.nazwa}` : linie.length ? linie.join("\n") : L("Dziennik jest pusty.", "The log is empty.")}</pre>
  </div>`;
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

// Jeden odczyt delegacji dla wszystkich zleceń wątku. Kartami, także w zwiniętych grupach, zajmuje się useKartyWatku.
// Pasek jest tylko wtedy, gdy zadanie trwa, a jego bloku nie widać (27.12 właściciel: „jest
// jakiś dziwny wróć do zadań, po co to”). Prowadzi do najnowszego takiego bloku; listy pozostałych zleceń nie ma
// (28.12 właściciel: „co to są za inne zadania, do wywalenia”).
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
    .filter((g) => g.zadania.some((p) => p.stan === "pracuje"));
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
  </div>`;
}

Zasoby.daj({ ZespolJarva, PowrotDoZadan });
