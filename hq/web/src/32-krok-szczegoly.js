// Rozwinięty krok (jak w terminalu): myśl tuż przed wywołaniem, argumenty (polecenie, plik, wzorzec…), diff edycji
// i wynik przycięty z „Pokaż więcej” (sufit serwera). Dane z GET /rozmowy/{id}/krok dopiero po kliknięciu (oś ich nie
// niesie); krok z wynikiem zostaje w pamięci karty, krok w toku pyta serwer przy każdym rozwinięciu.
Object.assign(SLOWNIK.pl, {
  "krok.wynik": "Wynik", "krok.zmiana": "Zmiana", "krok.pusty": "(pusty wynik)",
  "krok.w_toku": "Wynik jeszcze nie przyszedł: krok trwa.", "krok.poufny": "Wynik ukryty: krok dotyka pliku z poświadczeniami.",
  "krok.wiecej": "Pokaż więcej", "krok.sufit": "Dalej przycięte: całość jest w sesji agenta.", "krok.kod": "kod {n}",
  "krok.linie": { one: "{n} linia", few: "{n} linie", many: "{n} linii", other: "{n} linii" },
  "krok.a_polecenie": "Polecenie", "krok.a_plik": "Plik", "krok.a_pliki": "Pliki", "krok.a_wzorzec": "Wzorzec",
  "krok.a_zapytanie": "Zapytanie", "krok.a_adres": "Adres", "krok.a_tresc": "Treść", "krok.a_kod": "Kod",
  "krok.a_zmiany": "Zmiany", "krok.a_wejscie": "Wejście", "krok.a_tytul": "Tytuł", "krok.a_jezyk": "Język",
});
Object.assign(SLOWNIK.en, {
  "krok.wynik": "Result", "krok.zmiana": "Change", "krok.pusty": "(empty result)",
  "krok.w_toku": "No result yet: the step is still running.", "krok.poufny": "Result hidden: the step touches a credentials file.",
  "krok.wiecej": "Show more", "krok.sufit": "Still trimmed: the full output is in the agent's session.", "krok.kod": "exit {n}",
  "krok.linie": { one: "{n} line", other: "{n} lines" },
  "krok.a_polecenie": "Command", "krok.a_plik": "File", "krok.a_pliki": "Files", "krok.a_wzorzec": "Pattern",
  "krok.a_zapytanie": "Query", "krok.a_adres": "URL", "krok.a_tresc": "Content", "krok.a_kod": "Code",
  "krok.a_zmiany": "Edits", "krok.a_wejscie": "Input", "krok.a_tytul": "Title", "krok.a_jezyk": "Language",
});

const krokiPamiec = new Map();
const KROKI_PAMIEC_MAKS = 100;
const ARGUMENTY_KROKU = { command: "polecenie", cmd: "polecenie", path: "plik", file_path: "plik", paths: "pliki",
  pattern: "wzorzec", query: "zapytanie", url: "adres", content: "tresc", code: "kod", edits: "zmiany", input: "wejscie",
  title: "tytul", language: "jezyk" };
const etykietaArgumentu = (k) => (ARGUMENTY_KROKU[k] ? T(`krok.a_${ARGUMENTY_KROKU[k]}`) : k);

function odczytajKrok(watek, ref, wiecej = false) {
  const klucz = `${watek}|${ref}|${wiecej ? 1 : 0}`;
  const jest = krokiPamiec.get(klucz)?.dane;
  return jest ? Promise.resolve(jest) : czytajRaz(krokiPamiec, klucz,
    () => api.rozmowy.krok(watek, ref, wiecej ? { wiecej: 1 } : null).then((d) => d.krok), (k) => k?.gotowy, KROKI_PAMIEC_MAKS);
}

function KrokSzczegoly({ id, watek, krokRef, skrotKroku }) {
  const [wiecej, setWiecej] = useState(false);
  const klucz = `${watek}|${krokRef}|${wiecej ? 1 : 0}`;
  const [k, setK] = useState(() => krokiPamiec.get(klucz)?.dane || null);
  const [blad, setBlad] = useState(false);
  useEffect(() => {
    const jest = krokiPamiec.get(klucz)?.dane;
    if (jest) { setK(jest); return undefined; }
    let zywy = true;
    setBlad(false);
    odczytajKrok(watek, krokRef, wiecej).then((krok) => {
      if (zywy) setK(krok);
    }).catch(() => { if (zywy) setBlad(true); });
    return () => { zywy = false; };
  }, [klucz]);
  const meta = k && [k.gotowy && k.linie > 1 && T("krok.linie", { n: k.linie }), k.kod != null && T("krok.kod", { n: k.kod }),
    k.czas_ms > 0 && Czas.trwanie(k.czas_ms / 1000)].filter(Boolean);
  return html`<div class="j-krok-sz" id=${id}>
    ${blad && html`<p class="j-krok-sz-n">${T("krok.nie_wczytano")}</p>`}
    ${!k && !blad && html`<p class="j-krok-sz-n" style=${{ minHeight: "8em" }}>${skrotKroku || html`<${Spinner}/> ${T("krok.wczytuje")}`}</p>`}
    ${k && html`
      ${k.mysl && html`<p class="j-krok-sz-h">${T("krok.mysl")}</p><p class="j-krok-sz-mysl">${k.mysl}</p>`}
      ${(k.argumenty || []).map((a, i) => html`<p key=${`h${i}`} class="j-krok-sz-h">${etykietaArgumentu(a.klucz)}</p>
        <pre key=${`a${i}`} class="j-kroki-podglad">${a.wartosc}</pre>`)}
      ${k.zmiana && html`<p class="j-krok-sz-h">${T("krok.zmiana")}</p><pre class="j-kroki-podglad">${k.zmiana}</pre>`}
      <p class="j-krok-sz-h">${T("krok.wynik")}${meta.length ? html` <span class="j-kroki-czas">· ${meta.join(" · ")}</span>` : null}
        ${k.blad && html` <span class="j-kroki-blad">· ${T("kroki.blad")}</span>`}</p>
      ${k.poufny ? html`<p class="j-krok-sz-n">${T("krok.poufny")}</p>`
        : !k.gotowy ? html`<p class="j-krok-sz-n">${T("krok.w_toku")}</p>`
          : html`<pre class="j-kroki-podglad">${(k.narzedzie === "delegate_task" && Os.wynikDelegacji(k.wynik)) || k.wynik || T("krok.pusty")}</pre>`}
      ${k.przyciete && !k.wiecej && html`<button type="button" class="j-link" onClick=${() => setWiecej(true)}>${T("krok.wiecej")}</button>`}
      ${k.przyciete && k.wiecej && html`<p class="j-krok-sz-n">${T("krok.sufit")}</p>`}`}
  </div>`;
}

Zasoby.daj({ KrokSzczegoly, odczytajKrok });
