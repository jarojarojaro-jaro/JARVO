// Model na tym komputerze (pakiet „kluczomp”, na żądanie): instalacja jednym kliknięciem (llama.cpp + GGUF
// dobrane do sprzętu: GET /app/lokalne/plan, POST /app/lokalne/zainstaluj), wykryte serwery na standardowych
// portach 127.0.0.1 (GET /app/lokalne) oraz ręczny adres (POST /app/lokalne) jako zapas.
// W oknie MODEL z przyciskiem powrotu (`onWroc`) i wyborem modelu (`onRozmawiaj`), w Ustawieniach › Model bez `onWroc`.

const ADRES_DOMYSLNY = "http://127.0.0.1:8080/v1";
const PODPOWIEDZI_LOKALNE = [
  { nazwa: "llama-server", adres: ADRES_DOMYSLNY },
  { nazwa: "Ollama", adres: "http://127.0.0.1:11434/v1" },
  { nazwa: "LM Studio", adres: "http://127.0.0.1:1234/v1" },
];
// kolejność i numer kroku wspólne z pierwszym spotkaniem (18-kroki-modelu.js)
const ML_NAPISY = { silnik: ["Pobieram silnik", "Downloading engine"], model: ["Pobieram model", "Downloading model"],
  uruchamianie: ["Uruchamiam", "Starting"], podpinanie: ["Podpinam", "Connecting"] };
const ML_KROKI = KROKI_MODELU.map((id) => ({ id, pl: ML_NAPISY[id][0], en: ML_NAPISY[id][1] }));
const bezSchematu = (a) => String(a || "").replace(/^https?:\/\//, "").replace(/\/v1\/?$/, "");
const ileModeli = (n) => (isPL() ? `${n} ${n === 1 ? "model" : n % 10 >= 2 && n % 10 <= 4 && (n % 100 < 10 || n % 100 >= 20) ? "modele" : "modeli"}`
  : `${n} model${n === 1 ? "" : "s"}`);
const ilePlikow = (n) => (isPL() ? `${n} ${n === 1 ? "plik" : n % 10 >= 2 && n % 10 <= 4 && (n % 100 < 10 || n % 100 >= 20) ? "pliki" : "plików"}`
  : `${n} file${n === 1 ? "" : "s"}`);

function mlFormatRozm(b) {
  const n = Number(b || 0);
  if (n >= 1e9) return `${(n / 1e9).toFixed(1).replace(".", isPL() ? "," : ".")} GB`;
  if (n >= 1e6) return `${Math.round(n / 1e6)} MB`;
  if (n >= 1e3) return `${Math.round(n / 1e3)} KB`;
  return "";
}

function mlFormatPredkosc(bps) {
  const n = Number(bps || 0);
  if (!Number.isFinite(n) || n < 1000) return "";
  if (n >= 1e9) return `${(n / 1e9).toFixed(2).replace(".", isPL() ? "," : ".")} GB/s`;
  if (n >= 1e6) return `${(n / 1e6).toFixed(n >= 1e8 ? 0 : 1).replace(".", isPL() ? "," : ".")} MB/s`;
  return `${Math.round(n / 1e3)} KB/s`;
}

function mlFormatEta(sek) {
  const s = Math.round(Number(sek || 0));
  if (!Number.isFinite(s) || s <= 0) return "";
  if (s < 60) return L(`zostało ok. ${s} s`, `about ${s} s left`);
  if (s < 3600) {
    const m = Math.floor(s / 60), r = s % 60;
    if (r > 0 && m < 10) return L(`zostało ok. ${m} min ${r} s`, `about ${m} min ${r} s left`);
    return L(`zostało ok. ${m} min`, `about ${m} min left`);
  }
  const h = Math.floor(s / 3600), m = Math.round((s % 3600) / 60);
  return m > 0 ? L(`zostało ok. ${h} godz. ${m} min`, `about ${h} h ${m} min left`)
    : L(`zostało ok. ${h} godz.`, `about ${h} h left`);
}

function mlJednoZdanie(tekst) {
  const cz = String(tekst || "").replace(/\s*[\u2014\u2013]\s*/g, ": ").replace(/\s+/g, " ").trim();
  if (!cz) return "";
  const m = /^(.+?[.!?])(?:\s|$)/.exec(cz);
  const zd = m ? m[1] : cz;
  return zd.length > 180 ? `${zd.slice(0, 177).trimEnd()}…` : zd;
}

function mlDaneSukcesu(inst, plan) {
  const w = (inst && inst.wynik) || {};
  const modelId = String(w.model_id || (Array.isArray(w.modele) && w.modele[0]) || (plan && plan.model && plan.model.id) || "");
  const nazwa = String(w.model || w.nazwa_pelna || modelId || L("Model lokalny", "Local model"));
  const kwantyzacja = String(w.kwantyzacja || "");
  const rozmiar = String((isPL() ? w.rozmiar_tekst : (w.rozmiar_tekst_en || w.rozmiar_tekst))
    || mlFormatRozm(w.rozmiar || (inst && inst.razem) || (plan && plan.pobranie_bajty) || 0));
  const adres = String(w.adres || (plan && plan.adres) || ADRES_DOMYSLNY);
  return { nazwa, modelId, kwantyzacja, rozmiar, adres, domyslny: !!w.domyslny };
}

function PasekPostepu({ inst }) {
  const pomiar = useRef({ t: 0, b: 0, v: 0 });
  if (!inst || !inst.trwa) return null;
  const proc = Math.max(0, Math.min(100, Number(inst.procent || 0)));
  const aktywny = krokModelu(inst);
  const krok = ML_KROKI[Math.min(aktywny, ML_KROKI.length - 1)];
  const tytul = isPL() ? krok.pl : krok.en;
  const pobNum = Number(inst.pobrano || 0), razNum = Number(inst.razem || 0);
  const pob = mlFormatRozm(pobNum), raz = mlFormatRozm(razNum);
  let bps = Number(inst.predkosc_bps || 0);
  if (bps <= 0 && pobNum > 0 && aktywny <= 1) {
    const teraz = Date.now() / 1000;
    const p = pomiar.current;
    if (p.t > 0 && pobNum > p.b && teraz - p.t >= 0.4) {
      const ch = (pobNum - p.b) / (teraz - p.t);
      p.v = p.v > 0 ? (0.35 * ch + 0.65 * p.v) : ch;
      p.t = teraz; p.b = pobNum;
    } else if (p.t === 0 || pobNum < p.b) {
      p.t = teraz; p.b = pobNum; p.v = 0;
    }
    bps = p.v;
  }
  const eta = inst.eta_s != null ? Number(inst.eta_s) : (bps > 1000 && razNum > pobNum && aktywny <= 1 ? (razNum - pobNum) / bps : 0);
  const meta = [];
  if (raz) meta.push(pob ? L(`${pob} z ${raz}`, `${pob} of ${raz}`) : raz);
  const predkoscTxt = mlFormatPredkosc(bps);
  if (predkoscTxt && aktywny <= 1) meta.push(predkoscTxt);
  const etaTxt = mlFormatEta(eta);
  if (etaTxt && aktywny <= 1) meta.push(etaTxt);

  return html`<div class="j-ml-postep" role="status" aria-live="polite" data-instalacja-trwa="">
    <div class="j-ml-postep-g"><span class="j-ml-postep-o"><${Spinner}/><span>${tytul}</span></span>
      <span class="j-ml-postep-p">${proc}%</span></div>
    <div class="j-ml-tor" role="progressbar" aria-valuenow=${proc} aria-valuemin="0" aria-valuemax="100">
      <div class="j-ml-wyp" style=${{ width: `${Math.max(2, proc)}%` }}></div></div>
    ${meta.length > 0 && html`<p class="j-ml-postep-b" data-ml-meta="">${meta.map((t, i) => html`<span key=${i} class="j-ml-meta-p">${t}</span>`)}</p>`}
    <ol class="j-ml-kroki" data-ml-kroki="">
      ${ML_KROKI.map((k, i) => {
        const st = i < aktywny ? "gotowy" : i === aktywny ? "trwa" : "czeka";
        return html`<li key=${k.id} class=${cx("j-ml-krok", `is-${st}`)} data-krok=${k.id} data-stan=${st}>
          <span class="j-ml-krok-zn" aria-hidden="true">${st === "gotowy" ? html`<${Ikona} n="check" r=${13}/>`
            : st === "trwa" ? html`<${Spinner} r=${11}/>` : html`<span class="j-ml-krok-kropka"></span>`}</span>
          <span>${isPL() ? k.pl : k.en}</span>
        </li>`;
      })}
    </ol>
  </div>`;
}

function ModelLokalny({ onWroc = null, onZapisano = null, onRozmawiaj = null }) {
  const [adres, setAdres] = useState("");
  const [klucz, setKlucz] = useState("");
  const [stan, setStan] = useState(null);             // null | {trwa} | {ok: wynik} | {blad: tekst}
  const [plan, setPlan] = useState(null);             // null = ładuję | GET /app/lokalne/plan
  const [startBlad, setStartBlad] = useState("");
  const [hfLink, setHfLink] = useState("");
  const [hfLaduje, setHfLaduje] = useState(false);
  const [hfDane, setHfDane] = useState(null);         // wynik GET /app/lokalne/hf
  const [hfWybrana, setHfWybrana] = useState("");
  const [hfBlad, setHfBlad] = useState("");
  const [pokazFormularz, setPokazFormularz] = useState(false);
  const [domyslnyStan, setDomyslnyStan] = useState(null); // null | {trwa} | {ok, uwaga} | {blad}
  const byloGotowe = useRef(false);
  const ostatnieCialo = useRef({ domyslny: false });

  const wczytajPlan = (odswiez = false) => zadanie("GET", odswiez ? "/app/lokalne/plan?odswiez=1" : "/app/lokalne/plan")
    .then((r) => {
      setPlan(r);
      const inst = r && r.instalacja;
      if (inst && inst.etap === "gotowe" && !inst.trwa && !r.zmiana_trwa && !byloGotowe.current) {
        byloGotowe.current = true;
        setPokazFormularz(false);
        if (onZapisano) onZapisano(inst.wynik || r);
      }
      return r;
    }, () => {
      // chwilowy brak odpowiedzi nie gasi postępu trwającej instalacji: następne pytanie pójdzie za sekundę
      setPlan((p) => p || { mozliwy: false, serwery: [], instalacja: {} });
    });

  useEffect(() => {
    wczytajPlan().catch(() => {});
  }, []);

  const inst = (plan && plan.instalacja) || {};
  const instTrwa = !!inst.trwa;
  useEffect(() => {
    if (!instTrwa && !plan?.zmiana_trwa) return undefined;
    let pytam = false;
    const t = setInterval(() => {
      if (pytam) return;
      pytam = true;
      wczytajPlan().finally(() => { pytam = false; });
    }, 1000);
    return () => clearInterval(t);
  }, [instTrwa, plan?.zmiana_trwa]);

  const zainstaluj = async (cialo = { domyslny: false }) => {
    if (instTrwa) return;
    ostatnieCialo.current = cialo;
    setStartBlad("");
    setDomyslnyStan(null);
    setPokazFormularz(false);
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

  const ustawJakoDomyslny = async (a) => {
    if (domyslnyStan && domyslnyStan.trwa) return;
    setDomyslnyStan({ trwa: true });
    try {
      const r = await zadanie("POST", "/app/lokalne", { adres: a, domyslny: true });
      const uw = isPL() ? r.uwaga : (r.uwaga_en || r.uwaga);
      setDomyslnyStan({ ok: true, uwaga: uw || "" });
      setPlan((p) => (p ? { ...p, podlaczony: r.adres } : p));
      if (typeof akcje !== "undefined" && akcje && akcje.wczytajAplikacje) akcje.wczytajAplikacje();
      if (onZapisano) onZapisano(r);
    } catch (er) {
      setDomyslnyStan({ blad: mlJednoZdanie(er && er.tekst ? er.tekst() : L("Nie ustawiłem domyślnego mózgu.", "Could not set the default brain.")) });
    }
  };

  const rozmawiajZModelem = (modelId, nazwa, adresSerwera) => {
    if (!modelId) return;
    if (onRozmawiaj) {
      onRozmawiaj({ model: modelId, provider: "local-ai", nazwa: nazwa || modelId, adres: adresSerwera || "" });
    } else if (onWroc) {
      onWroc();
    }
  };

  const wyslij = (e) => { e.preventDefault(); if (adres.trim()) podlacz(adres.trim(), klucz.trim()); };
  const ok = stan && stan.ok;
  const trwa = !!(stan && stan.trwa);
  const serwery = (plan && plan.serwery) || [];
  const podlaczony = (plan && plan.podlaczony) || "";
  const zdanie = plan ? (isPL() ? plan.zdanie : (plan.zdanie_en || plan.zdanie)) : "";
  const instBlad = mlJednoZdanie(startBlad || (inst.etap === "blad" ? (isPL() ? inst.blad : (inst.blad_en || inst.blad)) : ""));
  const ekranSukcesu = !instTrwa && inst.etap === "gotowe" && !pokazFormularz;
  const sukces = ekranSukcesu ? mlDaneSukcesu(inst, plan) : null;
  const maPodpiety = !!(podlaczony && serwery.some((s) => podlaczony.replace(/\/$/, "") === s.adres.replace(/\/$/, "")));

  const naglowek = html`<div class="j-wys-g">${onWroc && html`<button type="button" class="j-ko-wroc" onClick=${onWroc} aria-label=${L("Wróć do modeli", "Back to models")}>
      <${Ikona} n="back" r=${14}/></button>`}<span class="j-wys-t">${L("Model lokalny", "Local model")}</span></div>`;

  if (plan?.zmiana_trwa) {
    return html`<div class="j-ko j-ml" data-model-lokalny="">
      ${naglowek}
      <p class="j-ko-o" role="status" data-ml-zmiana=""><${Spinner}/> ${L(
        "Trwa zmiana serwera lokalnego. Po zakończeniu odświeżę widok.",
        "A local server change is in progress. This view will refresh when it finishes.")}</p>
    </div>`;
  }

  if (ekranSukcesu && sukces) {
    const jestDomyslny = !!(sukces.domyslny || (domyslnyStan && domyslnyStan.ok));
    const meta = [sukces.kwantyzacja, sukces.rozmiar, bezSchematu(sukces.adres)].filter(Boolean).join(" · ");
    return html`<div class="j-ko j-ml" data-model-lokalny="" data-ml-sukces="">
      ${naglowek}
      <div class="j-ml-sukces" role="status" aria-live="polite">
        <div class="j-ml-sukces-ikona" aria-hidden="true"><${Ikona} n="check" r=${26}/></div>
        <h3 class="j-ml-sukces-t">${L(`Gotowe: ${sukces.nazwa} działa na tym komputerze`, `Ready: ${sukces.nazwa} is running on this computer`)}</h3>
        ${meta && html`<p class="j-ml-sukces-meta" data-ml-sukces-meta="">${meta}</p>`}
        <div class="j-ml-sukces-akcje">
          <button type="button" class="j-wk-btn j-ml-btn-glowny" data-ml-rozmawiaj="" disabled=${!sukces.modelId}
            onClick=${() => rozmawiajZModelem(sukces.modelId, sukces.nazwa, sukces.adres)}>
            <${Ikona} n="msg" r=${15}/><span>${L("Rozmawiaj z tym modelem", "Chat with this model")}</span></button>
          <button type="button" class=${cx("j-btn j-ml-btn-drugi", jestDomyslny && "is-gotowy")} data-ml-domyslny=""
            disabled=${jestDomyslny || !!(domyslnyStan && domyslnyStan.trwa)}
            onClick=${() => ustawJakoDomyslny(sukces.adres)}>
            ${domyslnyStan && domyslnyStan.trwa ? html`<${Spinner} r=${12}/>` : jestDomyslny ? html`<${Ikona} n="check" r=${14}/>` : html`<${Ikona} n="cpu" r=${14}/>`}
            <span>${jestDomyslny ? L("Ustawiono jako domyślny mózg Jarva", "Set as Jarvo's default brain")
              : L("Ustaw jako domyślny mózg Jarva", "Set as Jarvo's default brain")}</span></button>
        </div>
        ${domyslnyStan && domyslnyStan.blad && html`<div class="j-ml-blad-blok" role="alert">
          <p class="j-ko-w is-blad">${domyslnyStan.blad}</p>
          <button type="button" class="j-btn" onClick=${() => ustawJakoDomyslny(sukces.adres)}>${L("Spróbuj jeszcze raz", "Try again")}</button>
        </div>`}
        ${domyslnyStan && domyslnyStan.ok && domyslnyStan.uwaga && html`<p class="j-ml-sukces-uwaga">${domyslnyStan.uwaga}</p>`}
        <button type="button" class="j-link j-ml-inny" data-ml-inny="" onClick=${() => setPokazFormularz(true)}>
          ${L("Zainstaluj inny model", "Install another model")}</button>
      </div>
    </div>`;
  }

  const sekcjaWykryte = html`<div class="j-ml-wykryte" data-ml-wykryte="">
    <p class="j-ko-sek">${L("Wykryte na tym komputerze", "Found on this computer")}</p>
    ${plan === null ? html`<p class="j-ko-o is-maly" role="status">${L("Szukam serwerów…", "Looking for servers…")}</p>`
      : serwery.length ? html`<ul class="j-ko-lista">${serwery.map((s) => {
        const jest = !!(podlaczony && podlaczony.replace(/\/$/, "") === s.adres.replace(/\/$/, ""));
        const pierwszyModel = (s.modele && s.modele[0]) || "";
        return html`<li key=${s.adres} class="j-ko-sub" data-serwer=${s.port}>
          <span class="j-ko-sub-t"><span class="j-ko-sub-n"><b>${s.nazwa}</b>${jest && html`<span class="j-ko-zn is-dziala"><i class="j-kropka"></i>${L("Działa i jest w oknie MODEL", "Running and in MODEL")}</span>`}</span>
            <small>${bezSchematu(s.adres)} · ${ileModeli(s.modele.length)}: ${s.modele.slice(0, 3).join(", ")}${s.modele.length > 3 ? "…" : ""}</small></span>
          ${jest
            ? html`<button type="button" class="j-btn j-btn-glowny" data-serwer-rozmawiaj=${pierwszyModel} disabled=${!pierwszyModel}
                onClick=${() => rozmawiajZModelem(pierwszyModel, pierwszyModel, s.adres)}>${L("Rozmawiaj", "Chat")}</button>`
            : html`<button type="button" class="j-btn" disabled=${trwa} onClick=${() => podlacz(s.adres, "")}>
                ${stan && stan.trwa === s.adres ? html`<${Spinner}/>` : null}${L("Dodaj", "Add")}</button>`}
        </li>`;
      })}</ul>`
      : html`<p class="j-ko-o is-maly">${L("Na standardowych portach (8080, 8091, 9931, 11434, 1234, 8000) nic teraz nie odpowiada. Kliknij Pobierz wyżej albo wpisz adres serwera niżej.",
        "Nothing answers on standard ports (8080, 8091, 9931, 11434, 1234, 8000) right now. Click Download above or enter a server address below.")}</p>`}
  </div>`;

  return html`<form class="j-ko j-ml" onSubmit=${wyslij} autocomplete="off" data-model-lokalny="">
    ${naglowek}

    ${!instTrwa && maPodpiety && sekcjaWykryte}

    <div class=${cx("j-ml-inst", instTrwa && "is-trwa")} data-lokalny-instalator="">
      <p class="j-ko-sek">${instTrwa ? L("Instalacja modelu", "Installing model")
        : maPodpiety ? L("Zainstaluj inny model", "Install another model")
        : L("Zainstaluj jednym kliknięciem", "One click install")}</p>
      ${plan === null
        ? html`<p class="j-ko-o is-maly" role="status">${L("Sprawdzam sprzęt…", "Checking hardware…")}</p>`
        : instTrwa
          ? html`<${PasekPostepu} inst=${inst}/>`
          : html`${instBlad && html`<div class="j-ml-blad-blok" role="alert" data-ml-blad="">
              <p class="j-ko-w is-blad">${instBlad}</p>
              <button type="button" class="j-btn j-ko-btn" data-ml-ponow="" onClick=${() => zainstaluj(ostatnieCialo.current)}>
                ${L("Spróbuj jeszcze raz", "Try again")}</button>
            </div>`}
            <p class="j-ml-zdanie" data-plan-zdanie="">${zdanie || L("Sprawdź dostępny sprzęt poniżej.", "Check available hardware below.")}</p>
            ${plan.mozliwy && html`<button type="button" class=${cx(maPodpiety ? "j-btn" : "j-wk-btn", "j-ko-btn")} data-pobierz-lokalny="" onClick=${() => zainstaluj()}>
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
              ${!hfDane && !hfBlad && html`<p class="j-ko-o is-maly">${L("Adres repo (GGUF albo MLX), link do pliku .gguf albo autor/repo:Q4_K_M.",
                "Repo URL (GGUF or MLX), .gguf file link, or owner/repo:Q4_K_M.")}</p>`}
              ${hfBlad && html`<p class="j-ko-w is-blad" role="alert" data-hf-blad="">${mlJednoZdanie(hfBlad)}</p>`}
              ${hfDane && html`<div class="j-ml-hf-wynik" data-hf-wynik="">
                <div class="j-ml-hf-nagl"><b>${hfDane.repo_id}</b>${(hfDane.format === "mlx" || hfDane.format_etykieta)
                  && html`<span class="j-ml-hf-tag" data-hf-format=${hfDane.format || ""}>${hfDane.format === "mlx"
                    ? (hfDane.format_etykieta || "MLX (Apple Silicon)") : hfDane.format_etykieta}</span>`}${hfDane.ma_wizje
                  && html`<span class="j-ml-hf-tag">${L("z wizją", "vision")}</span>`}</div>
                ${hfDane.obslugiwany === false && html`<p class="j-ko-w is-blad" role="alert" data-hf-nieobslugiwany="">${
                  isPL() ? hfDane.powod : (hfDane.powod_en || hfDane.powod)}</p>`}
                <ul class="j-ml-hf-lista" role="radiogroup" aria-label=${L("Kwantyzacje modelu", "Model quantizations")} data-hf-lista="">
                  ${(hfDane.kwantyzacje || []).map((k) => {
                    const wybr = wybKwant && wybKwant.id === k.id;
                    const stanKlasa = (k.tryb === "za_duzy" || k.tryb === "nieobslugiwany") ? "is-blad" : k.z_zapasem ? "is-ok" : "is-uwaga";
                    return html`<li key=${k.id}><button type="button" role="radio" aria-checked=${wybr} data-hf-kwant=${k.id}
                      class=${cx("j-ml-hf-poz", wybr && "is-wybrany", !k.miesci_sie && "is-za-duzy")}
                      onClick=${() => setHfWybrana(k.id)}>
                      <span class="j-ml-hf-k"><b>${k.kwantyzacja}</b>${k.czesci > 1 && html`<small>${ilePlikow(k.czesci)}</small>`}</span>
                      <span class="j-ml-hf-m"><span class="j-ml-hf-r">${isPL() ? k.rozmiar_tekst : k.rozmiar_tekst_en}</span>
                        <span class=${cx("j-ml-hf-stan", stanKlasa)}>${isPL() ? k.pamiec_tekst : k.pamiec_tekst_en}</span></span>
                    </button></li>`;
                  })}
                </ul>
                ${hfDane.obslugiwany !== false && wybKwant && !wybKwant.miesci_sie && html`<p class="j-ko-o is-maly" data-hf-uwaga="">${L(
                  "Ten wariant może nie zmieścić się w pamięci tego komputera.",
                  "This quantization may not fit in this computer's memory.")}</p>`}
                ${hfDane.obslugiwany !== false && wybKwant && html`<button type="button" class="j-wk-btn j-ko-btn" data-pobierz-hf="" onClick=${zainstalujHf}>
                  ${L(`Pobierz ${wybKwant.kwantyzacja} (${wybKwant.rozmiar_tekst})`,
                    `Download ${wybKwant.kwantyzacja} (${wybKwant.rozmiar_tekst_en})`)}</button>`}
              </div>`}
            </div>`}
    </div>

    ${!instTrwa && !maPodpiety && sekcjaWykryte}

    ${!instTrwa && html`<p class="j-ko-sek">${L("Inny adres", "Other address")}</p>
      <label class="j-ko-p"><span>${L("Adres API", "API address")}</span>
        <input type="text" inputmode="url" value=${adres} placeholder=${ADRES_DOMYSLNY} spellcheck="false" autocapitalize="off" required data-adres=""
          onInput=${(e) => { setAdres(e.currentTarget.value); setStan(null); }}/></label>
      <div class="j-ko-tryby j-ml-podp" role="group" aria-label=${L("Podpowiedzi adresu", "Address hints")}>
        ${PODPOWIEDZI_LOKALNE.map((p) => html`<${Chip} key=${p.nazwa} wybrany=${adres.trim() === p.adres}
          onClick=${() => { setAdres(p.adres); setStan(null); }}>${p.nazwa}</${Chip}>`)}</div>
      <label class="j-ko-p"><span>${L("Klucz API (opcjonalnie)", "API key (optional)")}</span>
        <input type="password" value=${klucz} autocomplete="new-password" spellcheck="false" autocapitalize="off"
          placeholder=${L("tylko gdy serwer go wymaga", "only if the server needs one")} onInput=${(e) => setKlucz(e.currentTarget.value)}/></label>
      <button type="submit" class=${cx(maPodpiety ? "j-btn" : "j-wk-btn", "j-ko-btn")} disabled=${!plan || !adres.trim() || trwa}>
        ${stan && stan.trwa === adres.trim() ? L("Sprawdzam…", "Checking…") : L("Sprawdź i dodaj", "Check and add")}</button>
      ${stan && stan.blad && html`<p class="j-ko-w is-blad" role="alert">${mlJednoZdanie(stan.blad)}</p>`}
      ${ok && html`<p class="j-ko-w" role="status">${L(
        `Dodane: ${ileModeli(ok.modele.length)} (${ok.modele.slice(0, 4).join(", ")}${ok.modele.length > 4 ? "…" : ""}). Są w oknie MODEL w sekcji „Na tym komputerze”. ${ok.uwaga}`,
        `Added: ${ileModeli(ok.modele.length)} (${ok.modele.slice(0, 4).join(", ")}${ok.modele.length > 4 ? "…" : ""}). They are in the MODEL window under “On this computer”. ${ok.uwaga_en || ok.uwaga}`)}</p>`}
      <p class="j-ko-o is-maly">${L("Bez https łączę się tylko z tym komputerem i siecią prywatną (Tailscale, 192.168.x.x, 10.x.x.x).",
        "Without https I only connect to this computer and the private network (Tailscale, 192.168.x.x, 10.x.x.x).")}</p>`}
  </form>`;
}

Zasoby.daj({ ModelLokalny });
