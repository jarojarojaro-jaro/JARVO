// Klucz API dla jednej sesji omp (pakiet „kluczomp”, na żądanie; docs/HQ.md „Klucz API dla sesji omp”): „Dodaj model”
// w rozmowie z rozmówcą na omp (Operator, Kernel) otwiera ten formularz zamiast sekcji Model w Ustawieniach, która
// dodaje klucz flocie Hermesa (7.12 właściciel: „do chatu chcę dodać klucz do Operatora, nie Jarva”). Dostawca, klucz
// (pole hasła, czyszczone po zapisie), „Sprawdź i zapisz” = POST /omp/klucze (hq/plugin/klucze_omp.py): serwer pyta
// dostawcę o listę modeli i dopiero wtedy zapisuje klucz w sejfie sesji; wartość klucza nie wraca w odpowiedzi.

// opisy z omp://providers.md: przy Anthropic zapisane logowanie OAuth wygrywa z kluczem ze zmiennej środowiska,
// więc klucz dostaje osobnego dostawcę „anthropic-klucz” w models.yml (ten wygrywa z OAuth)
const DOSTAWCY_KLUCZA = [
  { id: "anthropic", nazwa: "Anthropic", zm: "ANTHROPIC_API_KEY", omp: "anthropic-klucz",
    pl: "omp najpierw bierze zapisane logowanie subskrypcją (OAuth), a klucz ze zmiennej dopiero bez niego. Dlatego klucz dostaje osobnego dostawcę „anthropic-klucz”: jego modele idą zawsze na ten klucz i są płatne za tokeny. Modele „Claude” zostają na subskrypcji, a bez logowania też pójdą na ten klucz.",
    en: "omp uses a saved subscription login (OAuth) first and the key from the variable only without it. So the key gets its own provider “anthropic-klucz”: its models always use this key and are billed per token. “Claude” models stay on the subscription, and without a login they use this key too." },
  { id: "openai", nazwa: "OpenAI", zm: "OPENAI_API_KEY", omp: "openai",
    pl: "Modele OpenAI API, płatne za tokeny. Logowanie ChatGPT to inny dostawca i zostaje bez zmian.",
    en: "OpenAI API models, billed per token. A ChatGPT login is another provider and stays as it is." },
  { id: "google", nazwa: "Google Gemini", zm: "GEMINI_API_KEY", omp: "google",
    pl: "Modele Gemini API, płatne za tokeny.", en: "Gemini API models, billed per token." },
  { id: "openrouter", nazwa: "OpenRouter", zm: "OPENROUTER_API_KEY", omp: "openrouter",
    pl: "Modele z OpenRouter, płatne z konta OpenRouter.", en: "OpenRouter models, paid from the OpenRouter account." },
  { id: "zgodny", nazwa: "Zgodny z OpenAI", nazwa_en: "OpenAI compatible", zm: "", omp: "",
    pl: "Dostawca z API zgodnym z OpenAI (np. Numes): adres API i nazwa. Modele z jego listy /models, płatne u tego dostawcy.",
    en: "A provider with an OpenAI compatible API (e.g. Numes): API address and name. Models from its /models list, paid to that provider." },
];

// Logowanie subskrypcją do omp z telefonu (`/omp/logowania`, hq/plugin/klucze_omp.py: `omp --mode rpc` i `login`):
// wszystkie logowania omp z szukaniem; te, które panel skończy (`panel`), mają „Zaloguj”, reszta zdanie, jak to zrobić
// w terminalu. Po wyborze link do otwarcia i kod urządzenia albo pole na kod z przeglądarki (Claude). Stan odpytywany
// co 3 s; wyjście z widoku przerywa logowanie.
function WierszLogowania({ d, trwa, onZaloguj }) {
  return html`<li class="j-ko-sub" data-logowanie=${d.id}>
    <span class="j-ko-sub-t"><span class="j-ko-sub-n"><b>${d.nazwa}</b>
        ${d.zalogowany && html`<span class="j-ko-zn"><span class="j-kropka"></span>${L("zalogowany", "signed in")}</span>`}</span>
      <small>${d.panel ? d.opis : L(`${d.opis}. W terminalu: omp, potem /login.`, `Terminal only: run omp, then /login.`)}</small></span>
    ${d.panel && html`<${Przycisk} maly rodzaj=${d.zalogowany ? "zwykly" : "glowny"} disabled=${trwa} onClick=${() => onZaloguj(d)}>
      ${d.zalogowany ? L("Inne konto", "Another account") : L("Zaloguj", "Sign in")}</${Przycisk}>`}
  </li>`;
}

function LogowanieOmp({ onZalogowano }) {
  const [lista, setLista] = useState(null);           // null = wczytuje | {dostawcy} | {blad}
  const [lg, setLg] = useState(null);                 // stan logowania z serwera
  const [kod, setKod] = useState("");
  const [q, setQ] = useState("");
  const [trwa, setTrwa] = useState(false);
  const id = useRef("");
  const wczytaj = () => zadanie("GET", "/omp/logowania").then((r) => setLista(r),
    (er) => setLista({ blad: er && er.tekst ? er.tekst() : L("Nie mam listy logowań.", "No sign-in list.") }));
  useEffect(() => { wczytaj(); return () => { if (id.current) zadanie("DELETE", `/omp/logowania/${id.current}`).catch(() => {}); }; }, []);
  useEffect(() => {
    if (!lg || lg.etap === "gotowe" || lg.etap === "blad") return undefined;
    const t = setTimeout(() => zadanie("GET", `/omp/logowania/${lg.id}`).then(setLg, () => {}), 3000);
    return () => clearTimeout(t);
  }, [lg]);
  useEffect(() => {
    if (lg && (lg.etap === "gotowe" || lg.etap === "blad")) id.current = "";
    if (lg && lg.etap === "gotowe") { wczytaj(); if (onZalogowano) onZalogowano(lg); }
  }, [lg && lg.etap]);
  const zacznij = async (d) => {
    setTrwa(true);
    try {
      const r = await zadanie("POST", "/omp/logowania", { dostawca: d.id });
      id.current = r.id;
      setLg({ ...r, nazwa: d.nazwa });
      if (r.url) { try { window.open(r.url, "_blank", "noopener"); } catch (_) { /* blokada okien: zostaje link */ } }
    } catch (er) {
      setLg({ etap: "blad", komunikat: er && er.tekst ? er.tekst() : L("Nie zacząłem logowania.", "Sign-in did not start.") });
    }
    setTrwa(false);
  };
  const wklej = async (e) => {
    e.preventDefault();
    if (!kod.trim() || trwa) return;
    setTrwa(true);
    try { setLg({ ...(await zadanie("POST", `/omp/logowania/${lg.id}/kod`, { kod: kod.trim() })), nazwa: lg.nazwa }); setKod(""); } catch (er) {
      setLg((x) => ({ ...x, komunikat: er && er.tekst ? er.tekst() : "" }));
    }
    setTrwa(false);
  };
  const wspolne = html`<p class="j-ko-o is-maly">${L("Logowanie omp jest wspólne dla wszystkich sesji omp na tym komputerze (Operator i Kernel).",
    "The omp sign-in is shared by every omp session on this computer (Operator and Kernel).")}</p>`;
  if (lg && lg.etap !== "gotowe" && lg.etap !== "blad") {
    return html`<div class="j-ko-zal">
      <p class="j-ko-o"><b class="j-ko-nazwa">${lg.nazwa}</b></p>
      ${lg.url && html`<a class="j-btn j-btn-glowny j-ko-btn" href=${lg.url} target="_blank" rel="noopener noreferrer">
        ${L("Otwórz stronę logowania", "Open the sign-in page")}<${Ikona} n="ext" r=${14}/></a>`}
      ${lg.kod && html`<p class="j-ko-o">${L("Wpisz tam ten kod:", "Enter this code there:")}</p><p class="j-ko-kod" data-kod="">${lg.kod}</p>`}
      ${lg.etap === "wklej" && html`<form onSubmit=${wklej} autocomplete="off" class="j-ko-zal">
        <label class="j-ko-p"><span>${L("Kod albo adres strony po zalogowaniu", "Code or the page address after signing in")}</span>
          <input type="text" value=${kod} spellcheck="false" autocapitalize="off" onInput=${(e) => setKod(e.currentTarget.value)}/></label>
        <button type="submit" class="j-wk-btn j-ko-btn" disabled=${!kod.trim() || trwa}>${trwa ? L("Sprawdzam…", "Checking…") : L("Zaloguj", "Sign in")}</button></form>`}
      <p class="j-ko-w" role="status">${lg.etap === "laczy" ? L("Łączę z omp…", "Connecting to omp…")
        : lg.etap === "wklej" ? L("Po zalogowaniu strona pokaże kod albo nie otworzy się: skopiuj kod albo cały adres z paska i wklej go tutaj.",
          "After you sign in the page shows a code or fails to load: copy the code or the whole address bar and paste it here.")
        : L("Czekam, aż zalogujesz się na stronie…", "Waiting for you to sign in on the page…")}</p>
      ${lg.komunikat && html`<p class="j-ko-w is-blad" role="alert">${lg.komunikat}</p>`}
      <button type="button" class="j-wk-btn is-cichy" onClick=${() => { zadanie("DELETE", `/omp/logowania/${lg.id}`).catch(() => {}); id.current = ""; setLg(null); }}>
        ${L("Przerwij", "Cancel")}</button>
      ${wspolne}</div>`;
  }
  const f = q.trim().toLowerCase();
  const wszyscy = (lista && lista.dostawcy) || [];
  const widac = f ? wszyscy.filter((d) => `${d.nazwa} ${d.id}`.toLowerCase().includes(f)) : wszyscy;
  const panel = widac.filter((d) => d.panel), reszta = widac.filter((d) => !d.panel);
  const wiersz = (d) => html`<${WierszLogowania} key=${d.id} d=${d} trwa=${trwa} onZaloguj=${zacznij}/>`;
  return html`<div class="j-ko-zal">
    ${lg && lg.etap === "gotowe" && html`<p class="j-ko-w" role="status">${L("Zalogowano. Modele tej subskrypcji pojawią się za chwilę w liście modeli.",
      "Signed in. This plan's models show up in the model list shortly.")}</p>`}
    ${lg && lg.etap === "blad" && html`<p class="j-ko-w is-blad" role="alert">${lg.komunikat || L("Logowanie się nie udało.", "Sign-in failed.")}</p>`}
    ${!lista ? html`<p class="j-ko-o"><${Spinner}/> ${L("Pytam omp o logowania…", "Asking omp for sign-ins…")}</p>`
      : lista.blad ? html`<p class="j-ko-w is-blad" role="alert">${lista.blad}</p>`
      : html`<label class="j-wm-szukaj"><${Ikona} n="search" r=${14}/>
          <input type="search" value=${q} placeholder=${L(`Szukaj wśród ${wszyscy.length} logowań`, `Search ${wszyscy.length} sign-ins`)}
            onInput=${(e) => setQ(e.currentTarget.value)}/></label>
        ${panel.length > 0 && html`<p class="j-ko-sek">${L("Z telefonu", "From the phone")}</p><ul class="j-ko-lista">${panel.map(wiersz)}</ul>`}
        ${reszta.length > 0 && html`<p class="j-ko-sek">${L("Tylko w terminalu", "Terminal only")}</p><ul class="j-ko-lista">${reszta.map(wiersz)}</ul>`}
        ${!widac.length && html`<p class="j-wm-pusto">${L("Nie ma takiego logowania.", "No such sign-in.")}</p>`}`}
    ${wspolne}</div>`;
}

function KluczOmp({ sesja, onZapisano, onWroc }) {
  const [dost, setDost] = useState("anthropic");
  const [klucz, setKlucz] = useState("");
  const [url, setUrl] = useState("");
  const [nazwa, setNazwa] = useState("");
  const [stan, setStan] = useState(null);             // null | {trwa} | {ok: wynik} | {blad: tekst}
  const d = DOSTAWCY_KLUCZA.find((x) => x.id === dost);
  const zgodny = dost === "zgodny";
  const zm = zgodny ? "" : d.zm;
  const ma = (sesja.zmienne || []).includes(zm);
  const wyslij = async (e) => {
    e.preventDefault();
    if (!klucz.trim() || (stan && stan.trwa)) return;
    setStan({ trwa: true });
    try {
      const r = await zadanie("POST", "/omp/klucze", { sesja: sesja.klucz, dostawca: dost, klucz: klucz.trim(), url, nazwa });
      setKlucz("");
      setStan({ ok: r.wynik });
      if (onZapisano) onZapisano(r.wynik);
    } catch (er) {
      setStan({ blad: er && er.tekst ? er.tekst() : L("Nie zapisałem klucza.", "The key was not saved.") });
    }
  };
  const [tryb, setTryb] = useState("klucz");          // klucz | sub (logowanie subskrypcją, wspólne dla sesji omp)
  const ok = stan && stan.ok;
  const naglowek = html`<div class="j-wys-g"><button type="button" class="j-ko-wroc" onClick=${onWroc} aria-label=${L("Wróć do modeli", "Back to models")}>
      <${Ikona} n="back" r=${14}/></button><span class="j-wys-t">${tryb === "sub" ? L("Subskrypcja", "Subscription") : L("Klucz API", "API key")}</span>
      <span class="j-wys-teraz">${sesja.nazwa}</span></div>
    <div class="j-ko-tryby" role="group" aria-label=${L("Sposób", "Method")}>
      <${Chip} wybrany=${tryb === "klucz"} ikona="plug" onClick=${() => setTryb("klucz")}>${L("Klucz API", "API key")}</${Chip}>
      <${Chip} wybrany=${tryb === "sub"} ikona="user" onClick=${() => setTryb("sub")}>${L("Subskrypcja", "Subscription")}</${Chip}></div>`;
  if (tryb === "sub") return html`<div class="j-ko">${naglowek}<${LogowanieOmp} onZalogowano=${onZapisano}/></div>`;
  return html`<form class="j-ko" onSubmit=${wyslij} autocomplete="off">
    ${naglowek}
    <p class="j-ko-o">${L(`Dodajesz klucz dla sesji omp „${sesja.nazwa}”. Flota Hermesa i inne sesje go nie dostaną.`,
      `You are adding a key for the omp session “${sesja.nazwa}”. The Hermes fleet and other sessions do not get it.`)}</p>
    <label class="j-ko-p"><span>${L("Dostawca", "Provider")}</span>
      <select value=${dost} onChange=${(e) => { setDost(e.currentTarget.value); setStan(null); }}>
        ${DOSTAWCY_KLUCZA.map((x) => html`<option key=${x.id} value=${x.id}>${L(x.nazwa, x.nazwa_en || x.nazwa)}</option>`)}</select></label>
    <p class="j-ko-o">${L(d.pl, d.en)}</p>
    ${zgodny && html`<label class="j-ko-p"><span>${L("Adres API", "API address")}</span>
        <input type="url" inputmode="url" value=${url} placeholder="https://api.numes.ai/v1" required
          onInput=${(e) => setUrl(e.currentTarget.value)}/></label>
      <label class="j-ko-p"><span>${L("Nazwa", "Name")}</span>
        <input type="text" value=${nazwa} placeholder="Numes" maxlength="30" required onInput=${(e) => setNazwa(e.currentTarget.value)}/></label>`}
    <label class="j-ko-p"><span>${L("Klucz", "Key")}${zm ? html` <code>${zm}</code>` : null}</span>
      <input type="password" value=${klucz} autocomplete="new-password" spellcheck="false" autocapitalize="off" required
        placeholder=${ma ? L("nowy klucz zastąpi obecny", "a new key replaces the current one") : L("wklej klucz", "paste the key")}
        onInput=${(e) => setKlucz(e.currentTarget.value)}/></label>
    <button type="submit" class="j-wk-btn j-ko-btn" disabled=${!klucz.trim() || (stan && stan.trwa)}>
      ${stan && stan.trwa ? L("Sprawdzam…", "Checking…") : L("Sprawdź i zapisz", "Check and save")}</button>
    ${stan && stan.blad && html`<p class="j-ko-w is-blad" role="alert">${stan.blad}</p>`}
    ${ok && html`<p class="j-ko-w" role="status">${L(
      `Zapisane jako ${ok.zmienna}. Klucz zadziała od następnej wiadomości do ${sesja.nazwa}: przed turą omp wstaje na nowo z tym kluczem, rozmowa zostaje. Modele ${ok.dostawca_omp} pojawią się za chwilę w liście modeli.`,
      `Saved as ${ok.zmienna}. The key works from the next message to ${sesja.nazwa}: before the turn omp restarts with this key, the conversation stays. ${ok.dostawca_omp} models show up in the model list shortly.`)}</p>`}
    <p class="j-ko-o is-maly">${L("Sprawdzam klucz jedną listą modeli u dostawcy, bez generowania. Klucz leży w sejfie panelu (plik tylko dla właściciela), agent dostaje go w zmiennej i nie widzi pliku.",
      "The key is checked with one model list request, no generation. It stays in the panel vault (owner only file); the agent gets it in a variable and does not see the file.")}</p>
  </form>`;
}

Zasoby.daj({ KluczOmp });
