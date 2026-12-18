// Rozwinięty krok (jak w terminalu): myśl tuż przed wywołaniem, argumenty (polecenie, plik, wzorzec…), diff edycji
// i wynik przycięty z „Pokaż więcej” (sufit serwera). Dane z GET /rozmowy/{id}/krok dopiero po kliknięciu (oś ich nie
// niesie); krok z wynikiem zostaje w pamięci karty, krok w toku pyta serwer przy każdym rozwinięciu.
const krokiPamiec = new Map();
const KROKI_PAMIEC_MAKS = 100;
const ARGUMENTY_KROKU = { command: "polecenie", cmd: "polecenie", path: "plik", file_path: "plik", paths: "pliki",
  pattern: "wzorzec", query: "zapytanie", url: "adres", content: "tresc", code: "kod", edits: "zmiany", input: "wejscie",
  title: "tytul", language: "jezyk" };
const etykietaArgumentu = (k) => (ARGUMENTY_KROKU[k] ? T(`krok.a_${ARGUMENTY_KROKU[k]}`) : k);

function KrokSzczegoly({ id, watek, krokRef }) {
  const [wiecej, setWiecej] = useState(false);
  const klucz = `${watek}|${krokRef}|${wiecej ? 1 : 0}`;
  const [k, setK] = useState(() => krokiPamiec.get(klucz) || null);
  const [blad, setBlad] = useState(false);
  useEffect(() => {
    const jest = krokiPamiec.get(klucz);
    if (jest) { setK(jest); return undefined; }
    let zywy = true;
    setBlad(false);
    api.rozmowy.krok(watek, krokRef, wiecej ? { wiecej: 1 } : null).then((d) => {
      if (!zywy) return;
      const krok = (d && d.krok) || null;
      if (krok && krok.gotowy) {
        if (krokiPamiec.size >= KROKI_PAMIEC_MAKS) krokiPamiec.delete(krokiPamiec.keys().next().value);
        krokiPamiec.set(klucz, krok);
      }
      setK(krok);
    }).catch(() => { if (zywy) setBlad(true); });
    return () => { zywy = false; };
  }, [klucz]);
  const meta = k && [k.gotowy && k.linie > 1 && T("krok.linie", { n: k.linie }), k.kod != null && T("krok.kod", { n: k.kod }),
    k.czas_ms > 0 && Czas.trwanie(k.czas_ms / 1000)].filter(Boolean);
  return html`<div class="j-krok-sz" id=${id}>
    ${blad && html`<p class="j-krok-sz-n">${T("krok.nie_wczytano")}</p>`}
    ${!k && !blad && html`<p class="j-krok-sz-n"><${Spinner}/> ${T("krok.wczytuje")}</p>`}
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

Zasoby.daj({ KrokSzczegoly });
