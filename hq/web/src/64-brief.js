// Poranny brief: kolejno agenci albo cała gazeta. Data w adresie i granice dnia w strefie panelu jak w Historii.
Object.assign(SLOWNIK.pl, {
  "brief.sprawy": "Czeka na Ciebie", "brief.wyniki": "Rozstrzygnięte", "brief.jutro": "Na jutro",
  "brief.archiwum": "Wcześniejsze odpowiedzi z tego dnia",
  "brief.zamknij": "Zamknij sprawę", "brief.zamkniete": "Zamknięte", "brief.pilne": "Pilne",
  "brief.powrot": "Z poprzednich dni", "brief.w_toku": "W toku", "brief.przekazano": "Przekazano, czekam na wynik", "brief.ponow": "Ponów przekazanie",
  "brief.brak": "Brak potwierdzenia przekazania", "brief.niedokonczone": "Jeszcze nieskończone",
  "brief.lista": "Pokaż jako listę", "brief.kolejno": "Po kolei", "brief.dalej": "Dalej", "brief.wstecz": "Wstecz",
  "brief.zrodlo": "Pełny raport", "brief.pusto": "Tego dnia nie było spraw ani raportów.", "brief.dzis": "Dzisiejszy brief",
  "brief.wydanie": "Wydanie z {data}", "brief.zlecono": "Twoja odpowiedź", "brief.formularz": "Odpowiedź: {co}",
});
Object.assign(SLOWNIK.en, {
  "brief.sprawy": "Waiting for you", "brief.wyniki": "Resolved", "brief.jutro": "For tomorrow",
  "brief.archiwum": "Earlier replies from this day",
  "brief.zamknij": "Close item", "brief.zamkniete": "Closed", "brief.pilne": "Urgent",
  "brief.powrot": "From earlier days", "brief.w_toku": "In progress", "brief.przekazano": "Sent, awaiting the result", "brief.ponow": "Retry delivery",
  "brief.brak": "Delivery not confirmed", "brief.niedokonczone": "Not finished yet",
  "brief.lista": "Show as a list", "brief.kolejno": "One at a time", "brief.dalej": "Next", "brief.wstecz": "Back",
  "brief.zrodlo": "Full report", "brief.pusto": "No items or reports on this day.", "brief.dzis": "Today’s brief",
  "brief.wydanie": "Edition for {data}", "brief.zlecono": "Your reply", "brief.formularz": "Reply: {co}",
});

const kiedyBrief = (ts) => `${Czas.data(ts)}, ${Czas.godzina(ts)}`;
const tekstBleduBriefu = (e) => e.tekst ? e.tekst() : T("blad.ogolny");

function KrokBriefu({ k }) {
  const opis = { w_toku: "brief.przekazano", nieprzekazane: "brief.brak", niedokonczone: "brief.niedokonczone" };
  return html`<div class="j-brief-krok">
    <small>${kiedyBrief(k.ts)} · ${T(k.akcja === "wyslij" ? "brief.zlecono" : k.akcja === "jutro" ? "brief.jutro" : "brief.zamkniete")}</small>
    ${k.tekst && html`<p>${k.tekst}</p>`}
    ${k.stan && html`<b>${T(opis[k.stan] || `przebieg.${k.stan}`)}</b>`}
    ${k.koniec && html` <time>${kiedyBrief(k.koniec)}</time>`}
    ${k.wynik && html`<p>${k.wynik}</p>`}
  </div>`;
}

function ZrodloBriefu({ r, skrot }) {
  const [otwarte, ustaw] = useState(false);
  return html`<details onToggle=${(e) => ustaw(e.currentTarget.open)}>
    <summary>${skrot ? html`<small>${nazwaRaportu(r.profil, r.rodzaj)} · ${Czas.godzina(r.ts)}</small><p>${r.sedno}</p>` : T("brief.zrodlo")}</summary>
    ${otwarte && html`<${TrescMd} tekst=${r.tekst} klasa="j-msg-t"/>`}
  </details>`;
}

function SprawaBriefu({ s, r, dzis, od, odswiez }) {
  const [tekst, pisz] = useState(null), [trwa, ustaw] = useState(false), [blad, pokazBlad] = useState("");
  const ostatni = s.kroki[s.kroki.length - 1];
  const ponow = s.stan === "nieprzekazane";
  const moze = dzis && !["w_toku", "zamknij", "gotowe"].includes(s.stan);
  const wykonaj = async (akcja) => {
    if (trwa) return;
    ustaw(true); pokazBlad("");
    const nr = ponow ? ostatni.nr : s.kroki.length + 1;
    try {
      await zadanie("POST", "/raporty/brief", { sprawa: s.id, raport: s.raport, nr, akcja, jezyk: isPL() ? "pl" : "en",
        tekst: akcja === "wyslij" ? (ponow ? ostatni.tekst : tekst.trim()) : "" });
      pisz(null);
      odswiez();
    } catch (e) {
      pokazBlad(tekstBleduBriefu(e));
      if (e.status === 409) odswiez();
    } finally { ustaw(false); }
  };
  return html`<article data-sprawa=${s.id}>
    <small>${nazwaRaportu(r.profil, r.rodzaj)} · ${s.od < od && `${T("brief.powrot")} · `}${kiedyBrief(s.od)}</small>
    <h3>${s.pilne && html`<span class="j-brief-pilne">${T("brief.pilne")} · </span>`}${s.pytanie}</h3>
    <${ZrodloBriefu} r=${r}/>
    ${s.kroki.map((k) => html`<${KrokBriefu} key=${k.nr} k=${k}/>`)}
    ${!dzis && !s.kroki.length && html`<small>${T("brief.sprawy")}</small>`}
    ${moze && (ponow ? html`<${Przycisk} disabled=${trwa} onClick=${() => wykonaj("wyslij")}>${T("brief.ponow")}</${Przycisk}>`
      : tekst === null ? html`<div class="j-brief-akcje">
        <${Przycisk} rodzaj="glowny" disabled=${trwa} onClick=${() => pisz("")}>${T("rap.odpowiedz")}</${Przycisk}>
        ${s.stan !== "jutro" && html`<${Przycisk} disabled=${trwa} onClick=${() => wykonaj("jutro")}>${T("brief.jutro")}</${Przycisk}>`}
        <${Przycisk} rodzaj="cichy" disabled=${trwa} onClick=${() => wykonaj("zamknij")}>${T("brief.zamknij")}</${Przycisk}>
      </div>` : html`<form onSubmit=${(e) => { e.preventDefault(); if (tekst.trim()) wykonaj("wyslij"); }}>
        <textarea autoFocus rows="3" maxLength=${8000} aria-label=${T("brief.formularz", { co: s.pytanie })}
          disabled=${trwa} value=${tekst} onInput=${(e) => pisz(e.target.value)}></textarea>
        <div class="j-brief-akcje">
          <${Przycisk} rodzaj="glowny" type="submit" disabled=${trwa || !tekst.trim()}>${T("rap.odp_wyslij")}</${Przycisk}>
          <${Przycisk} disabled=${trwa} onClick=${() => pisz(null)}>${T("ui.anuluj")}</${Przycisk}>
        </div></form>`)}
    ${blad && html`<p role="alert">${blad}</p>`}
  </article>`;
}

function PorannyBrief({ dzien }) {
  const { od, przed } = granicyDnia(dzien);
  const dzis = kluczDnia(Date.now() / 1000);
  const wersja = useSklep((s) => s.raporty.wersja);
  const [d, ustaw] = useState(null), [blad, pokazBlad] = useState("");
  const [runda, zwieksz] = useState(0), odswiez = () => zwieksz((x) => x + 1);
  const [przejscie, zmien] = useState(false), tresc = useRef(null);
  useEffect(() => {
    let zywy = true;
    zadanie("GET", `/raporty/brief${zapytanieUrl({ od, przed })}`).then((b) => {
      if (zywy) { ustaw(b); pokazBlad(""); }
    }, (e) => { if (zywy) pokazBlad(tekstBleduBriefu(e)); });
    window.addEventListener("focus", odswiez);
    return () => { zywy = false; window.removeEventListener("focus", odswiez); };
  }, [od, przed, wersja, runda]);
  const wybor = (data) => data && Trasa.idz({ widok: "aktualizacje", rodzaj: "brief", dzien: data });
  const idz = async (profil) => {
    zmien(true);
    try {
      await zadanie("POST", "/raporty/brief/miejsce", { od, profil });
      ustaw((b) => ({ ...b, profil }));
      if (tresc.current) tresc.current.scrollTop = 0;
    } catch (e) { pokazBlad(tekstBleduBriefu(e)); } finally { zmien(false); }
  };
  const raporty = Object.entries(d?.raporty || {});
  const agenci = [...new Set(raporty.map(([, r]) => r.profil))];
  const i = agenci.indexOf(d?.profil), profil = agenci[i];
  const zrodla = raporty.filter(([, r]) => r.ts >= od && (!profil || r.profil === profil));
  const grupy = { sprawy: [], w_toku: [], jutro: [], wyniki: [] };
  for (const s of d?.sprawy || []) {
    if (profil && d.raporty[s.raport].profil !== profil) continue;
    const grupa = ["zamknij", "gotowe"].includes(s.stan) ? "wyniki" : ["jutro", "w_toku"].includes(s.stan) ? s.stan : "sprawy";
    grupy[grupa].push(s);
  }
  grupy.sprawy.sort((a, b) => b.pilne - a.pilne);
  return html`<section class="j-rap is-brief" aria-label=${T("rap.brief")}>
    <${NaglowekWidoku} ikona="repeat" tytul=${T("rap.brief")} opis=${T("brief.wydanie", { data: dzien })}>
      <${Przycisk} rodzaj="cichy" onClick=${() => Trasa.idz({ widok: "aktualizacje", dzien })}>${T("rap.historia")}</${Przycisk}>
    </${NaglowekWidoku}>
    <div class="j-rap-tresc" ref=${tresc}><div class="j-brief">
      <nav class="j-brief-akcje">
        <input type="date" aria-label=${T("rap.kalendarz")} value=${dzien} max=${dzis} onChange=${(e) => wybor(e.target.value)}/>
        ${dzien !== dzis && html`<${Przycisk} onClick=${() => wybor(dzis)}>${T("brief.dzis")}</${Przycisk}>`}
        ${agenci.length > 1 && html`<${Przycisk} disabled=${przejscie} onClick=${() => idz(profil ? "" : agenci[0])}>${T(profil ? "brief.lista" : "brief.kolejno")}</${Przycisk}>`}
        ${profil && html`<${Przycisk} disabled=${przejscie || !i} onClick=${() => idz(agenci[i - 1])}>${T("brief.wstecz")}</${Przycisk}>
          <b>${T("rap.postep", { i: i + 1, n: agenci.length })}</b>
          <${Przycisk} disabled=${przejscie} onClick=${() => idz(agenci[i + 1] || "")}>${T(i + 1 < agenci.length ? "brief.dalej" : "rap.gotowe")}</${Przycisk}>`}
      </nav>
      ${blad && html`<p role="alert">${blad} <${Przycisk} onClick=${odswiez}>${T("ui.ponow")}</${Przycisk}></p>`}
      ${!d && !blad && html`<${Spinner}/>`}
      ${d && !raporty.length && !d.archiwum?.length && html`<p>${T("brief.pusto")}</p>`}
      ${!profil && d?.archiwum?.length > 0 && html`<section>
        <h2>${T("brief.archiwum")}</h2>
        ${d.archiwum.map((k, n) => html`<article key=${n}>
          <small>${kiedyBrief(k.ts)} · ${T("brief.zlecono")}</small>
          <h3>${isPL() ? k.pl : k.en || k.pl}</h3><p>${k.tekst}</p>
        </article>`)}
      </section>`}
      ${zrodla.length > 0 && html`<h2>${T("rap.raporty")}</h2><div class="j-brief-zrodla">
        ${zrodla.map(([id, r]) => html`<${ZrodloBriefu} key=${id} r=${r} skrot/>`)}
      </div>`}
      ${Object.entries(grupy).map(([nazwa, sprawy]) => sprawy.length > 0 && html`<section key=${nazwa}>
        <h2>${T(`brief.${nazwa}`)} · ${sprawy.length}</h2>
        ${sprawy.map((s) => html`<${SprawaBriefu} key=${s.id} s=${s} r=${d.raporty[s.raport]} dzis=${d.dzis && dzien === dzis} od=${od} odswiez=${odswiez}/>`)}
      </section>`)}
    </div></div>
  </section>`;
}
