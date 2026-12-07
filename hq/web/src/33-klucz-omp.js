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
  const ok = stan && stan.ok;
  return html`<form class="j-ko" onSubmit=${wyslij} autocomplete="off">
    <div class="j-wys-g"><button type="button" class="j-ko-wroc" onClick=${onWroc} aria-label=${L("Wróć do modeli", "Back to models")}>
      <${Ikona} n="back" r=${14}/></button><span class="j-wys-t">${L("Klucz API", "API key")}</span>
      <span class="j-wys-teraz">${sesja.nazwa}</span></div>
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
