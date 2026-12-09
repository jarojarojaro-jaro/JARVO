// Model na tym komputerze (pakiet „kluczomp”, na żądanie): instalacja jednym kliknięciem (llama.cpp + GGUF
// dobrane do sprzętu: GET /app/lokalne/plan, POST /app/lokalne/zainstaluj), wykryte serwery na standardowych
// portach 127.0.0.1 (GET /app/lokalne) oraz ręczny adres (POST /app/lokalne) jako zapas.
// W oknie MODEL z przyciskiem powrotu (`onWroc`), w Ustawieniach › Model bez niego.

const ADRES_DOMYSLNY = "http://127.0.0.1:8080/v1";
const PODPOWIEDZI_LOKALNE = [
  { nazwa: "llama-server", adres: ADRES_DOMYSLNY },
  { nazwa: "Ollama", adres: "http://127.0.0.1:11434/v1" },
  { nazwa: "LM Studio", adres: "http://127.0.0.1:1234/v1" },
];
const bezSchematu = (a) => String(a || "").replace(/^https?:\/\//, "").replace(/\/v1\/?$/, "");
const ileModeli = (n) => (isPL() ? `${n} ${n === 1 ? "model" : n % 10 >= 2 && n % 10 <= 4 && (n % 100 < 10 || n % 100 >= 20) ? "modele" : "modeli"}`
  : `${n} model${n === 1 ? "" : "s"}`);
const ilePlikow = (n) => (isPL() ? `${n} ${n === 1 ? "plik" : n % 10 >= 2 && n % 10 <= 4 && (n % 100 < 10 || n % 100 >= 20) ? "pliki" : "plików"}`
  : `${n} file${n === 1 ? "" : "s"}`);
const formatRozm = (b) => {
  const n = Number(b || 0);
  if (n >= 1e9) return `${(n / 1e9).toFixed(n >= 1e10 ? 1 : 2).replace(".", isPL() ? "," : ".")} GB`;
  if (n >= 1e6) return `${Math.round(n / 1e6)} MB`;
  return "";
};

function PasekPostepu({ inst }) {
  if (!inst || !inst.trwa) return null;
  const proc = Math.max(0, Math.min(100, Number(inst.procent || 0)));
  const opis = isPL() ? (inst.opis || "Instaluję…") : (inst.opis_en || inst.opis || "Installing…");
  const pob = formatRozm(inst.pobrano), raz = formatRozm(inst.razem);
  return html`<div class="j-ml-postep" role="status" aria-live="polite" data-instalacja-trwa="">
    <div class="j-ml-postep-g"><span class="j-ml-postep-o"><${Spinner}/><span>${opis}</span></span>
      <span class="j-ml-postep-p">${proc}%</span></div>
    <div class="j-ml-tor" role="progressbar" aria-valuenow=${proc} aria-valuemin="0" aria-valuemax="100">
      <div class="j-ml-wyp" style=${{ width: `${Math.max(2, proc)}%` }}></div></div>
    ${raz && html`<small class="j-ml-postep-b">${pob ? `${pob} / ${raz}` : raz}</small>`}
  </div>`;
}

function ModelLokalny({ onWroc = null, onZapisano = null }) {
  const [adres, setAdres] = useState(ADRES_DOMYSLNY);
  const [klucz, setKlucz] = useState("");
  const [stan, setStan] = useState(null);             // null | {trwa} | {ok: wynik} | {blad: tekst}
  const [plan, setPlan] = useState(null);             // null = ładuję | GET /app/lokalne/plan
  const [startBlad, setStartBlad] = useState("");
  const [hfLink, setHfLink] = useState("");
  const [hfLaduje, setHfLaduje] = useState(false);
  const [hfDane, setHfDane] = useState(null);         // wynik GET /app/lokalne/hf
  const [hfWybrana, setHfWybrana] = useState("");
  const [hfBlad, setHfBlad] = useState("");
  const byloGotowe = useRef(false);

  const wczytajPlan = (odswiez = false) => zadanie("GET", odswiez ? "/app/lokalne/plan?odswiez=1" : "/app/lokalne/plan")
    .then((r) => {
      setPlan(r);
      const inst = r && r.instalacja;
      if (inst && inst.etap === "gotowe" && !byloGotowe.current) {
        byloGotowe.current = true;
        if (onZapisano) onZapisano(inst.wynik || r);
      }
      return r;
    }, () => { setPlan({ mozliwy: false, serwery: [], instalacja: {} }); });

  useEffect(() => {
    let zywy = true;
    wczytajPlan().catch(() => {});
    return () => { zywy = false; };
  }, []);

  const inst = (plan && plan.instalacja) || {};
  const instTrwa = !!inst.trwa;
  useEffect(() => {
    if (!instTrwa) return undefined;
    const t = setInterval(() => { wczytajPlan().catch(() => {}); }, 1000);
    return () => clearInterval(t);
  }, [instTrwa]);

  const zainstaluj = async (cialo = { domyslny: false }) => {
    if (instTrwa) return;
    setStartBlad("");
    byloGotowe.current = false;
    try {
      const r = await zadanie("POST", "/app/lokalne/zainstaluj", cialo);
      setPlan((p) => (p ? { ...p, instalacja: r.instalacja } : { mozliwy: true, serwery: [], instalacja: r.instalacja }));
    } catch (er) {
      setStartBlad(er && er.tekst ? er.tekst() : L("Nie uruchomiłem instalacji.", "Could not start installation."));
    }
  };

  const sprawdzHf = async () => {
    const q = hfLink.trim();
    if (!q || hfLaduje || instTrwa) return;
    setHfLaduje(true);
    setHfBlad("");
    setHfDane(null);
    try {
      const r = await zadanie("GET", `/app/lokalne/hf?link=${encodeURIComponent(q)}`);
      setHfDane(r);
      setHfWybrana(r.wybrana || r.domyslna || (r.kwantyzacje && r.kwantyzacje[0] && r.kwantyzacje[0].id) || "");
    } catch (er) {
      setHfBlad(er && er.tekst ? er.tekst() : L("Nie udało się sprawdzić linku Hugging Face.", "Could not check the Hugging Face link."));
    } finally {
      setHfLaduje(false);
    }
  };

  const wybKwant = hfDane && hfDane.kwantyzacje
    ? (hfDane.kwantyzacje.find((k) => k.id === hfWybrana) || hfDane.kwantyzacje[0] || null)
    : null;

  const zainstalujHf = () => {
    const q = hfLink.trim();
    if (!q || instTrwa) return;
    zainstaluj({ domyslny: false, hf: q, kwantyzacja: wybKwant ? wybKwant.id : "" });
  };

  const podlacz = async (a, k) => {
    if (stan && stan.trwa) return;
    setStan({ trwa: a });
    try {
      const r = await zadanie("POST", "/app/lokalne", k ? { adres: a, klucz: k } : { adres: a });
      setKlucz("");
      setStan({ ok: r });
      setPlan((p) => (p ? { ...p, podlaczony: r.adres } : p));
      if (onZapisano) onZapisano(r);
    } catch (er) {
      setStan({ blad: er && er.tekst ? er.tekst() : L("Nie dodałem modelu.", "The model was not added.") });
    }
  };

  const wyslij = (e) => { e.preventDefault(); if (adres.trim()) podlacz(adres.trim(), klucz.trim()); };
  const ok = stan && stan.ok;
  const trwa = !!(stan && stan.trwa);
  const serwery = (plan && plan.serwery) || [];
  const podlaczony = (plan && plan.podlaczony) || "";
  const zdanie = plan ? (isPL() ? plan.zdanie : (plan.zdanie_en || plan.zdanie)) : "";
  const instBlad = startBlad || (inst.etap === "blad" ? (isPL() ? inst.blad : (inst.blad_en || inst.blad)) : "");

  return html`<form class="j-ko j-ml" onSubmit=${wyslij} autocomplete="off" data-model-lokalny="">
    <div class="j-wys-g">${onWroc && html`<button type="button" class="j-ko-wroc" onClick=${onWroc} aria-label=${L("Wróć do modeli", "Back to models")}>
        <${Ikona} n="back" r=${14}/></button>`}<span class="j-wys-t">${L("Model lokalny", "Local model")}</span></div>

    <div class="j-ml-inst" data-lokalny-instalator="">
      <p class="j-ko-sek">${L("Zainstaluj jednym kliknięciem", "One click install")}</p>
      ${plan === null
        ? html`<p class="j-ko-o is-maly" role="status">${L("Sprawdzam sprzęt…", "Checking hardware…")}</p>`
        : instTrwa
          ? html`<${PasekPostepu} inst=${inst}/>`
          : html`<p class="j-ml-zdanie" data-plan-zdanie="">${zdanie || L("Sprawdź dostępny sprzęt poniżej.", "Check available hardware below.")}</p>
            ${plan.mozliwy && html`<button type="button" class="j-wk-btn j-ko-btn" data-pobierz-lokalny="" onClick=${() => zainstaluj()}>
              ${plan.zainstalowany ? L("Uruchom model lokalny", "Start local model") : L("Pobierz", "Download")}</button>`}
            <div class="j-ml-hf" data-hf-sekcja="">
              <label class="j-ko-p"><span>${L("Link do modelu (Hugging Face)", "Model link (Hugging Face)")}</span>
                <div class="j-ml-hf-wiersz">
                  <input type="text" inputmode="url" value=${hfLink} spellcheck="false" autocapitalize="off" data-hf-link=""
                    placeholder=${L("np. Qwen/Qwen3-8B-GGUF albo link z huggingface.co", "e.g. Qwen/Qwen3-8B-GGUF or huggingface.co link")}
                    onInput=${(e) => { setHfLink(e.currentTarget.value); setHfBlad(""); }}
                    onKeyDown=${(e) => { if (e.key === "Enter") { e.preventDefault(); sprawdzHf(); } }}/>
                  <button type="button" class="j-btn" data-hf-sprawdz="" disabled=${!hfLink.trim() || hfLaduje} onClick=${sprawdzHf}>
                    ${hfLaduje ? html`<${Spinner}/>` : null}${L("Sprawdź", "Check")}</button>
                </div></label>
              ${!hfDane && !hfBlad && html`<p class="j-ko-o is-maly">${L("Adres repo, link do pliku .gguf albo autor/repo:Q4_K_M.",
                "Repo URL, .gguf file link, or owner/repo:Q4_K_M.")}</p>`}
              ${hfBlad && html`<p class="j-ko-w is-blad" role="alert" data-hf-blad="">${hfBlad}</p>`}
              ${hfDane && html`<div class="j-ml-hf-wynik" data-hf-wynik="">
                <div class="j-ml-hf-nagl"><b>${hfDane.repo_id}</b>${hfDane.ma_wizje && html`<span class="j-ml-hf-tag">${L("z wizją", "vision")}</span>`}</div>
                <ul class="j-ml-hf-lista" role="radiogroup" aria-label=${L("Kwantyzacje modelu", "Model quantizations")} data-hf-lista="">
                  ${(hfDane.kwantyzacje || []).map((k) => {
                    const wybr = wybKwant && wybKwant.id === k.id;
                    const stanKlasa = k.tryb === "za_duzy" ? "is-blad" : k.z_zapasem ? "is-ok" : "is-uwaga";
                    return html`<li key=${k.id}><button type="button" role="radio" aria-checked=${wybr} data-hf-kwant=${k.id}
                      class=${cx("j-ml-hf-poz", wybr && "is-wybrany", !k.miesci_sie && "is-za-duzy")}
                      onClick=${() => setHfWybrana(k.id)}>
                      <span class="j-ml-hf-k"><b>${k.kwantyzacja}</b>${k.czesci > 1 && html`<small>${ilePlikow(k.czesci)}</small>`}</span>
                      <span class="j-ml-hf-m"><span class="j-ml-hf-r">${isPL() ? k.rozmiar_tekst : k.rozmiar_tekst_en}</span>
                        <span class=${cx("j-ml-hf-stan", stanKlasa)}>${isPL() ? k.pamiec_tekst : k.pamiec_tekst_en}</span></span>
                    </button></li>`;
                  })}
                </ul>
                ${wybKwant && !wybKwant.miesci_sie && html`<p class="j-ko-o is-maly" data-hf-uwaga="">${L(
                  "Ten wariant może nie zmieścić się w pamięci tego komputera.",
                  "This quantization may not fit in this computer's memory.")}</p>`}
                ${wybKwant && html`<button type="button" class="j-wk-btn j-ko-btn" data-pobierz-hf="" onClick=${zainstalujHf}>
                  ${L(`Pobierz ${wybKwant.kwantyzacja} (${wybKwant.rozmiar_tekst})`,
                    `Download ${wybKwant.kwantyzacja} (${wybKwant.rozmiar_tekst_en})`)}</button>`}
              </div>`}
            </div>
            ${inst.etap === "gotowe" && html`<p class="j-ko-w" role="status">${isPL() ? inst.opis : (inst.opis_en || inst.opis)}</p>`}
            ${instBlad && html`<p class="j-ko-w is-blad" role="alert">${instBlad}</p>`}`}
    </div>

    <p class="j-ko-sek">${L("Wykryte na tym komputerze", "Found on this computer")}</p>
    ${plan === null ? html`<p class="j-ko-o is-maly" role="status">${L("Szukam serwerów…", "Looking for servers…")}</p>`
      : serwery.length ? html`<ul class="j-ko-lista">${serwery.map((s) => {
        const jest = podlaczony && podlaczony.replace(/\/$/, "") === s.adres.replace(/\/$/, "");
        return html`<li key=${s.adres} class="j-ko-sub" data-serwer=${s.port}>
          <span class="j-ko-sub-t"><span class="j-ko-sub-n"><b>${s.nazwa}</b>${jest && html`<span class="j-ko-zn"><i class="j-kropka"></i>${L("w oknie MODEL", "in MODEL")}</span>`}</span>
            <small>${bezSchematu(s.adres)} · ${ileModeli(s.modele.length)}: ${s.modele.slice(0, 3).join(", ")}${s.modele.length > 3 ? "…" : ""}</small></span>
          <button type="button" class="j-btn" disabled=${trwa} onClick=${() => podlacz(s.adres, "")}>
            ${stan && stan.trwa === s.adres ? html`<${Spinner}/>` : null}${jest ? L("Odśwież", "Refresh") : L("Dodaj", "Add")}</button></li>`;
      })}</ul>`
      : html`<p class="j-ko-o is-maly">${L("Na standardowych portach (8080, 9931, 11434, 1234, 8000) nic teraz nie odpowiada. Kliknij Pobierz wyżej albo wpisz adres serwera niżej.",
        "Nothing answers on standard ports (8080, 9931, 11434, 1234, 8000) right now. Click Download above or enter a server address below.")}</p>`}

    <p class="j-ko-sek">${L("Inny adres", "Other address")}</p>
    <label class="j-ko-p"><span>${L("Adres API", "API address")}</span>
      <input type="text" inputmode="url" value=${adres} spellcheck="false" autocapitalize="off" required data-adres=""
        onInput=${(e) => { setAdres(e.currentTarget.value); setStan(null); }}/></label>
    <div class="j-ko-tryby j-ml-podp" role="group" aria-label=${L("Podpowiedzi adresu", "Address hints")}>
      ${PODPOWIEDZI_LOKALNE.map((p) => html`<${Chip} key=${p.nazwa} wybrany=${adres.trim() === p.adres}
        onClick=${() => { setAdres(p.adres); setStan(null); }}>${p.nazwa}</${Chip}>`)}</div>
    <label class="j-ko-p"><span>${L("Klucz API (opcjonalnie)", "API key (optional)")}</span>
      <input type="password" value=${klucz} autocomplete="new-password" spellcheck="false" autocapitalize="off"
        placeholder=${L("tylko gdy serwer go wymaga", "only if the server needs one")} onInput=${(e) => setKlucz(e.currentTarget.value)}/></label>
    <button type="submit" class="j-wk-btn j-ko-btn" disabled=${!adres.trim() || trwa}>
      ${stan && stan.trwa === adres.trim() ? L("Sprawdzam…", "Checking…") : L("Sprawdź i dodaj", "Check and add")}</button>
    ${stan && stan.blad && html`<p class="j-ko-w is-blad" role="alert">${stan.blad}</p>`}
    ${ok && html`<p class="j-ko-w" role="status">${L(
      `Dodane: ${ileModeli(ok.modele.length)} (${ok.modele.slice(0, 4).join(", ")}${ok.modele.length > 4 ? "…" : ""}). Są w oknie MODEL w sekcji „Na tym komputerze”. ${ok.uwaga}`,
      `Added: ${ileModeli(ok.modele.length)} (${ok.modele.slice(0, 4).join(", ")}${ok.modele.length > 4 ? "…" : ""}). They are in the MODEL window under “On this computer”. ${ok.uwaga_en || ok.uwaga}`)}</p>`}
    <p class="j-ko-o is-maly">${L("Bez https łączę się tylko z tym komputerem i siecią prywatną (Tailscale, 192.168.x.x, 10.x.x.x).",
      "Without https I only connect to this computer and the private network (Tailscale, 192.168.x.x, 10.x.x.x).")}</p>
  </form>`;
}

Zasoby.daj({ ModelLokalny });
