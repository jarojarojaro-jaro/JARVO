// Prace w toku i w kolejce z całego wątku są w doku. Po zakończeniu zostają przy zleceniu na osi.
// Oba widoki otwierają tę samą kartę pracy albo dziennik podagenta Hermesa.

Object.assign(SLOWNIK.pl, {
  "pod.zadania": { one: "{n} zadanie", few: "{n} zadania", many: "{n} zadań", other: "{n} zadania" },
  "pod.gotowe": { one: "{n} gotowe", few: "{n} gotowe", many: "{n} gotowych", other: "{n} gotowego" },
  "pod.blokada": { one: "{n} zablokowane", few: "{n} zablokowane", many: "{n} zablokowanych", other: "{n} zablokowanego" },
  "pod.blad": { one: "{n} nieudane", few: "{n} nieudane", many: "{n} nieudanych", other: "{n} nieudanego" },
  "pod.trwa": "{n} w toku", "pod.kolejka": "{n} w kolejce", "pod.odczyt": "sprawdzam stan ({n})",
});
Object.assign(SLOWNIK.en, {
  "pod.zadania": { one: "{n} task", other: "{n} tasks" },
  "pod.gotowe": { one: "{n} done", other: "{n} done" },
  "pod.blokada": { one: "{n} blocked", other: "{n} blocked" }, "pod.blad": { one: "{n} failed", other: "{n} failed" },
  "pod.trwa": "{n} in progress", "pod.kolejka": "{n} queued", "pod.odczyt": "checking status ({n})",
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
      const stan = z.stan === "completed" ? "gotowe" : z.koniec || STAN_PODAGENTA[z.stan] ? "blad" : "pracuje";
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

const wPracy = (p) => p.stan === "pracuje" || p.stan === "kolejka";

function ZespolJarva({ grupa, ctx, delegacje, naDole }) {
  const karty = useSklep((s) => s.karty);
  const lista = zadaniaZespolu(grupa, karty, delegacje).filter((p) => !wPracy(p) && p.stan !== "odczyt");
  if (!lista.length) return null;
  return html`<${ListaPrac} klucz=${grupa.id} watek=${ctx.watek} lista=${lista} ctx=${ctx} naDole=${naDole} etykieta=${naglowekZadan(lista)}/>`;
}

function aktywneZadania(grupy, przekazane, karty, delegacje, watek) {
  const kartyWatku = new Map();
  for (const g of grupy) for (const x of g.karty) kartyWatku.set(x.karta.task_id, x);
  for (const karta of przekazane) if (!kartyWatku.has(karta.task_id)) kartyWatku.set(karta.task_id, { karta });
  const moje = delegacje.filter((d) => d.watek_id === watek && !d.koniec);
  const grupa = { karty: [...kartyWatku.values()], pidy: moje.map((d) => d.przebieg_id) };
  return kolejnoscPrac(zadaniaZespolu(grupa, karty, moje).filter(wPracy));
}

// Pierwszy odczyt może wyprzedzić zapis manifestu Hermesa. Koniec tury wymusza odczyt także po ostatnim kroku.
function useDelegacje({ watek, grupy, zleca, starsze, setDelegacje }) {
  const klucz = grupy.flatMap((g) => g.pidy).join(",");
  const trwajace = useSklep((s) => klucz.split(",").filter((pid) => s.przebiegi[pid] && !Os.KONCOWE.has(s.przebiegi[pid].stan)).join(","));
  useEffect(() => {
    if (!klucz && !zleca && !starsze) return undefined;
    let zyje = true, t = null;
    const pobierz = () => zadanie("GET", `/rozmowy/${encodeURIComponent(watek)}/podagenci`)
      .then((d) => {
        if (!zyje) return;
        const moje = d.delegacje.filter((x) => x.watek_id === watek);
        setDelegacje(moje);
        if (zleca || moje.some((x) => !x.koniec)) t = setTimeout(pobierz, 3000);
      })
      .catch(() => { if (zyje) t = setTimeout(pobierz, 10000); });
    pobierz();
    return () => { zyje = false; clearTimeout(t); };
  }, [watek, klucz, trwajace, zleca, starsze]);
}

function PasekZadan(props) {
  const { grupy, przekazane, delegacje, ctx, watek } = props;
  useDelegacje(props);
  const karty = useSklep((s) => s.karty);
  const lista = aktywneZadania(grupy, przekazane, karty, delegacje, watek);
  if (!lista.length) return null;
  return html`<${ListaPrac} klucz=${`zadania-${watek}`} watek=${watek} lista=${lista} ctx=${ctx} etykieta=${naglowekZadan(lista)}/>`;
}

Zasoby.daj({ ZespolJarva, PasekZadan });
