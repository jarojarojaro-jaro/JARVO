// Karty pracy w wątku (docs/HQ.md „Karty pracy”): przekazanie Jarva (pozycja `przekazanie` z `karta.task_id`) to
// żywa karta agenta: awatar, zadanie, etap (czeka → pracuje → gotowe), co robi teraz, czas, a po rozwinięciu
// przebieg pracy (GET /karty/{id}). Koniec karty (budzenie „completed”) to wiadomość
// „<agent> · skończone” z tym, co zrobił, plikami i werdyktem Jarva. Stan z GET /karty?id=… co 4 s, dopóki któraś karta
// w wątku pracuje i karta przeglądarki jest widoczna, oraz od razu po każdej zmianie osi (budzenie z tablicy).

const KARTY_CO_MS = 4000;
const KARTY_NA_RAZ = 40; // limit GET /karty
const KARTY_KONCOWE = new Set(["gotowe", "porzucona", "przerwana"]);
const ETAPY_PASKA = ["czeka", "pracuje", "gotowe"];
const MISJA_W_TYTULE = /^\s*\[[^\]]{1,60}\]\s*/;

// ścieżka w opisie kroku skrócona do dwóch ostatnich członów („…/audyt/out.md”), bez korzenia danych na całą linię;
// adres (https://…) zostaje: ukośnik po „:”, drugim ukośniku albo literze nie zaczyna ścieżki
const SCIEZKA_W_KROKU = /(?<![:\w/\\])(?:[A-Za-z]:)?[\\/](?:[^\s\\/"']+[\\/])+([^\s\\/"']+[\\/][^\s\\/"']+)/g;
const sciezkiKroku = (t) => String(t || "").replace(SCIEZKA_W_KROKU, "…/$1");
const tytulKarty = (t) => String(t || "").replace(MISJA_W_TYTULE, "") || T("karta.bez_tytulu");
// prace w tle rozmówcy: serwer łączy ich opisy znakiem „ · ”, a każdy tytuł zadania ma swój numer misji
const tytulyPrac = (powod) => String(powod).split(" · ").map(tytulKarty).join(" · ");
// etap na pasku: zablokowana i porzucona zostają przy pracy; etapy oceny mają tylko stare karty z historii
const krokPaska = (etap) => ({ czeka: 0, gotowe: 2 }[etap] ?? 1);

// stan kart wątku w sklepie (`karty`: id → karta); odpytywanie tylko widocznych i niezakończonych
function useKartyWatku(watek, ids) {
  const klucz = ids.join(",");
  useEffect(() => {
    if (!klucz) return undefined;
    const paczki = [];
    for (let i = 0; i < ids.length; i += KARTY_NA_RAZ) paczki.push(ids.slice(i, i + KARTY_NA_RAZ));
    let zywy = true, czas = 0, numer = 0;
    const wczytaj = async () => {
      const odczyt = ++numer;
      clearTimeout(czas);
      if (document.visibilityState === "visible") {
        await Promise.all(paczki.map(async (paczka) => {
          let odebrane;
          try { odebrane = (await api.karty.stan(paczka)).karty; }
          catch (_) { return; } // po błędzie tej paczki zostaje ostatni stan
          if (!zywy || odczyt !== numer || !odebrane) return;
          sklep.ustaw((s) => {
            const karty = { ...s.karty, ...odebrane };
            for (const id of paczka) {
              if (odebrane[id] || KARTY_KONCOWE.has(karty[id]?.etap)) continue;
              // Brak karty w udanej paczce kończy jej odpytywanie i zdejmuje pytanie; zdarzenie osi lub powrót do okna odświeży ją ponownie.
              karty[id] = { task_id: id, etap: "porzucona", niedostepna: true, agent: karty[id]?.agent, tytul: karty[id]?.tytul };
            }
            return { ...s, karty };
          });
        }));
      }
      if (!zywy || odczyt !== numer) return;
      const k = sklep.stan().karty || {};
      if (ids.some((id) => !KARTY_KONCOWE.has(k[id]?.etap))) czas = setTimeout(wczytaj, KARTY_CO_MS);
    };
    wczytaj();
    const haki = [Strumien.naZdarzenie("watek.os", (d) => d.watek_id === watek && wczytaj())];
    const widocznosc = () => { if (document.visibilityState === "visible") wczytaj(); };
    document.addEventListener("visibilitychange", widocznosc);
    return () => { zywy = false; clearTimeout(czas); haki.forEach((f) => f()); document.removeEventListener("visibilitychange", widocznosc); };
  }, [watek, klucz]);
}

// czas pracy na żywo („2:14”) albo całkowity po końcu
function CzasKarty({ k }) {
  const trwa = !!k.od && !KARTY_KONCOWE.has(k.etap) && k.etap !== "czeka" && k.etap !== "zablokowana";
  const teraz = useTeraz(1000, trwa);
  if (!k.od) return null;
  const koniec = k.koniec || (trwa ? teraz : null);
  return koniec ? html`<span class="j-karta-czas">${Czas.trwanie(Math.max(0, koniec - k.od))}</span>` : null;
}

const powodKarty = (k) => k.powod_en && !isPL() ? k.powod_en : k.powod;
const opisEtapu = (k) => k.niedostepna && k.etap !== "gotowe" ? T("karta.niedostepna") : k.etap === "przerwana" ? T("przebieg.zatrzymane")
  : T(k.pytanie ? "karta.decyzja" : `karta.e_${k.etap}`, { agent: nazwaAgenta(k.agent), sedzia: nazwaAgenta(k.przypisany || "jarvo") });

function CzasBlokady({ k }) {
  const teraz = useTeraz(1000, true);
  return html`<small class="j-karta-czas">${T("karta.czas_blokady", {
    praca: Czas.trwanie(k.czas_pracy), czeka: Czas.trwanie(Math.max(0, teraz - k.czeka_od)),
  })}</small>`;
}

// Szkic należy do konkretnej blokady w tej karcie przeglądarki, nie do kompozytora rozmowy.
function PytanieKarty({ k, naStarcie }) {
  const klucz = `jarvo.odpowiedz.${k.task_id}.${k.pytanie}`;
  const [szkic] = useState(() => { try { return sessionStorage.getItem(klucz) || ""; } catch (_) { return ""; } });
  const wysylam = useRef(false);
  const [trwa, setTrwa] = useState(false);
  const [koniec, setKoniec] = useState("");
  const [zapisana, setZapisana] = useState("");
  const [blad, setBlad] = useState("");
  const wyslij = async (e) => {
    e.preventDefault();
    const tekst = zapisana || e.currentTarget.elements.odpowiedz.value.trim();
    if (!tekst || wysylam.current) return;
    wysylam.current = true; setTrwa(true); setBlad("");
    try {
      await api.karty.odpowiedz(k.task_id, k.pytanie, tekst);
      setKoniec("karta.zapisano");
    } catch (err) {
      if (err.status !== 409 || err.kod !== "nieaktualne") {
        if (err.kod === "wznowienie") setZapisana(tekst);
        if (err.kod === "zapisana_inna") setZapisana(err.dane.odpowiedz);
        wysylam.current = false; setTrwa(false); setBlad(err.tekst());
        return;
      }
      setKoniec("karta.zamkniete");
    }
    try { sessionStorage.removeItem(klucz); } catch (_) { /* tryb prywatny */ }
    if (naStarcie) akcje.wczytajPodpowiedzi();
  };
  if (koniec) return html`<p role="status">${T(koniec)}</p>`;
  return html`<form class="j-karta-pytanie" onSubmit=${wyslij}>
    <label>${k.powod}
      <textarea key=${!!zapisana} name="odpowiedz" rows="2" required maxlength="4000" disabled=${trwa}
        readOnly=${!!zapisana} defaultValue=${zapisana || szkic}
        placeholder=${T("karta.odpowiedz")} onInput=${(e) => {
          try { sessionStorage.setItem(klucz, e.currentTarget.value); } catch (_) { /* zostaje w polu */ }
        }}></textarea>
    </label>
    ${blad && html`<span role="alert">${blad}</span>`}
    <button class="j-link" type="submit" disabled=${trwa}>${T(zapisana ? "karta.wznow" : "karta.wyslij")}</button>
  </form>`;
}

function PasekEtapow({ etap }) {
  const n = krokPaska(etap), zle = etap === "zablokowana" || etap === "porzucona";
  return html`<ol class="j-karta-pasek" aria-label=${T("karta.etapy")}>
    ${ETAPY_PASKA.map((e, i) => html`<li key=${e} class=${cx(i < n && "is-za", i === n && "is-teraz", i === n && zle && "is-zle")}
      aria-current=${i === n ? "step" : undefined}><span>${T(`karta.p_${e}`)}</span></li>`)}</ol>`;
}

// jedna linia „co teraz”: ostatni krok sesji pracownika (czasownik + szczegół) albo jego ostatnie zdanie / notatka
// Słowa są te same co w krokach rozmowy; polecenie powłoki i kod czyta się dopiero po otwarciu przebiegu pracy (27.12:
// pod zadaniem stało „terminal cd …/udzial && ls -la && ls out 2>/dev/null”)
const KOD_W_KROKU = /^(?!https?:\/\/).*(?:[;{}]|&&|\|\||=>|\w\()/s;
function terazKarty(k) {
  const t = k.teraz;
  if (!t?.verb) return bezZnakowMd(t?.tekst || k.notatka);
  const robi = isPL() ? t.verb : t.verb_en || t.verb;
  if (t.ikona === "terminal") return t.verb === "terminal" ? T("karta.w_terminalu") : robi;
  return `${robi}${t.detail && !KOD_W_KROKU.test(t.detail) ? ` ${sciezkiKroku(t.detail)}` : ""}`;
}
function TerazKarty({ k }) {
  if (k.pytanie) return html`<${PytanieKarty} key=${k.pytanie} k=${k}/>`;
  if (k.etap === "zablokowana") return html`<p class="j-karta-przeszkoda">${k.powod} ${T("karta.zajmuje", { agent: nazwaAgenta(k.przypisany || k.agent || "jarvo") })}</p>`;
  if (k.etap === "porzucona" || k.etap === "przerwana") {
    return k.powod ? html`<p class="j-karta-teraz is-zle"><${Ikona} n="alert" r=${14}/><span>${powodKarty(k)}</span></p>` : null;
  }
  if (KARTY_KONCOWE.has(k.etap) || k.etap === "czeka") return null;
  const tekst = terazKarty(k);
  return tekst ? html`<p class="j-karta-teraz" aria-live="off"><span class="j-karta-puls" aria-hidden="true"></span><span>${tekst}</span></p>` : null;
}

// przebieg pracy po rozwinięciu: kroki i wypowiedzi wykonawcy, potem sędziego (GET /karty/{id}, odświeżany przy pracy)
function PrzebiegKarty({ id, trwa }) {
  const [dane, setDane] = useState(null);
  const [blad, setBlad] = useState(false);
  useEffect(() => {
    let zywy = true, czas = 0;
    const wczytaj = async () => {
      try {
        const odp = await api.karty.wez(id);
        if (zywy) { setDane(odp.karta); setBlad(false); }
      } catch (_) { if (zywy) setBlad(true); }
      if (zywy && trwa) czas = setTimeout(wczytaj, KARTY_CO_MS);
    };
    wczytaj();
    return () => { zywy = false; clearTimeout(czas); };
  }, [id, trwa]);
  if (blad && !dane) return html`<p class="j-karta-pusto">${T("karta.nie_wczytano")}</p>`;
  if (!dane) return html`<p class="j-karta-pusto"><${Spinner}/></p>`;
  const przebiegi = (dane.przebieg || []).filter((p) => p.kroki && p.kroki.length);
  if (!przebiegi.length) return html`<p class="j-karta-pusto">${T("karta.bez_krokow")}</p>`;
  return html`<div class="j-karta-przebieg">${przebiegi.map((p, i) => html`<section key=${i} class="j-karta-run">
    <h4><${Awatar} agent=${{ name: p.profil }} r=${18}/><span>${nazwaAgenta(p.profil)}</span>
      <small>${T(p.rola === "ocena" ? "karta.rola_ocena" : "karta.rola_praca")}${p.od ? ` · ${Czas.godzina(p.od)}` : ""}</small></h4>
    <ol>${p.kroki.map((s, j) => s.kind === "say"
      ? html`<li key=${j} class="j-karta-mowi"><${TrescMd} tekst=${s.text || ""} klasa="j-karta-mowi-t"/></li>`
      : html`<li key=${j} class=${cx("j-karta-krok", s.status === "error" && "is-blad", s.status === "running" && "is-teraz")}>
          <span class="j-karta-krok-z" aria-hidden="true">${s.status === "running" ? html`<${Spinner} r=${10}/>`
            : html`<${Ikona} n=${s.status === "error" ? "x" : "check"} r=${12}/>`}</span>
          <span><b>${isPL() ? s.verb : s.verb_en || s.verb}</b>${s.detail ? ` ${sciezkiKroku(s.detail)}` : ""}</span>
          <time>${Czas.godzina(s.ts)}</time></li>`)}</ol></section>`)}</div>`;
}

// „Podgląd na żywo” pracy nad filmem (pakiet edytora, 45-nazywo.js): GET /edit/nazywo tylko dla zadania w toku, które
// widać na ekranie, najczęściej co NAZYWO_CO_MS i nigdy przy schowanej karcie przeglądarki; film raz znaleziony zostaje
const NAZYWO_CO_MS = 5000;
function useFilmZadania(id, trwa, el) {
  const [jest, setJest] = useState(false);
  useEffect(() => {
    if (!id || !trwa || jest || !el.current || typeof IntersectionObserver === "undefined") return undefined;
    let widac = false, zywy = true, czas = 0, w = false, ostatnio = 0;
    const pytaj = async () => {
      clearTimeout(czas);
      if (!zywy || !widac || w || document.visibilityState !== "visible") return;
      const za = ostatnio + NAZYWO_CO_MS - Date.now();
      if (za > 0) { czas = setTimeout(pytaj, za); return; }
      w = true; ostatnio = Date.now();
      try { const d = await api.editNaZywo(id); if (zywy && d.wideo && d.wideo.length) { setJest(true); return; } } catch (_) { /* zadanie bez katalogu */ }
      finally { w = false; }
      if (zywy) czas = setTimeout(pytaj, NAZYWO_CO_MS);
    };
    const obs = new IntersectionObserver(([e]) => { widac = e.isIntersecting; pytaj(); });
    obs.observe(el.current);
    document.addEventListener("visibilitychange", pytaj);
    return () => { zywy = false; clearTimeout(czas); obs.disconnect(); document.removeEventListener("visibilitychange", pytaj); };
  }, [id, trwa, jest]);
  return jest;
}

// Wynik z „completed” zostaje w grupie także bez odczytu tablicy. Wznowienie z tablicy ma pierwszeństwo.
const kartaZadania = (x, k) => x.wynik && (!k || k.niedostepna) ? { ...x.karta, ...k, etap: "gotowe" } : k;

function KartaPracy({ x, ctx }) {
  const p = x.karta || {};
  const id = p.task_id;
  const k = useSklep((s) => (id && s.karty[id]) || null);
  const [otwarta, setOtwarta] = useState(false);
  const domId = useIdJarvo();
  const kz = kartaZadania(x, k);
  const karta = kz?.agent && kz.tytul && kz.etap ? kz : {
    ...kz, etap: kz?.etap || "czeka", agent: kz?.agent || p.agent, tytul: kz?.tytul || p.tytul || x.tekst,
  };
  const a = useAgent(karta.agent);
  const trwa = !KARTY_KONCOWE.has(karta.etap);
  const el = useRef(null);
  const film = useFilmZadania(id, trwa && karta.etap !== "czeka", el);
  const telefon = useTelefon();
  return html`<article ref=${el} class=${cx("j-karta", `is-${karta.etap}`)} data-karta=${id || undefined} data-etap=${karta.etap}
      aria-label=${`${nazwaAgenta(karta.agent)}: ${tytulKarty(karta.tytul)}`}>
    <header class="j-karta-g">
      <${Awatar} agent=${a} r=${36} stan=${karta.etap === "pracuje" || karta.etap === "poprawki" || karta.etap === "ocena" ? "pracuje" : null}/>
      <div class="j-karta-kto">
        <b>${nazwaAgenta(karta.agent)}</b>
        <span class="j-karta-tytul">${tytulKarty(karta.tytul)}</span>
      </div>
      <span class="j-karta-etap"><span>${opisEtapu(karta)}</span><${CzasKarty} k=${karta}/></span>
    </header>
    ${!karta.niedostepna && karta.etap !== "przerwana" && html`<${PasekEtapow} etap=${karta.etap}/>`}
    ${karta.czeka_od && html`<${CzasBlokady} k=${karta}/>`}
    <${TerazKarty} k=${karta}/>
    ${karta.etap === "gotowe" && (x.koniec_nizej
      ? karta.podsumowanie && html`<p class="j-karta-skrot">${karta.podsumowanie.split(/(?<=[.!?])\s/)[0]}</p>`
      : html`<${WynikPracy} k=${karta} tekst=${karta.podsumowanie || x.wynik}/>`)}
    ${id && !karta.niedostepna && html`<button type="button" class="j-karta-wiecej" aria-expanded=${String(otwarta)} aria-controls=${domId}
        onClick=${() => setOtwarta(!otwarta)}>
      <${Ikona} n=${otwarta ? "down" : "right"} r=${14}/><span>${T(otwarta ? "karta.zwin" : "karta.jak_pracuje", { agent: nazwaAgenta(karta.agent) })}</span>
      ${karta.proby > 1 && html`<span class="j-karta-proby">${T("karta.proby", { n: karta.proby })}</span>`}</button>`}
    ${film && !karta.niedostepna && html`<button type="button" class="j-na-zywo" onClick=${() => Trasa.idz({ n: "edytor", p: null, z: id }, { scal: true })}
      style=${telefon ? { display: "flex", width: "100%", minHeight: 44, justifyContent: "center", marginTop: 8 } : { margin: "8px 0 0 8px" }}>
      <span class="j-na-zywo-k" aria-hidden="true"></span><span>${T("podglad.na_zywo")}</span></button>`}
    <div id=${domId} hidden=${!otwarta}>${otwarta && id && !karta.niedostepna && html`<${PrzebiegKarty} id=${id} trwa=${trwa}/>`}</div>
  </article>`;
}

// co zrobił: wynik (zwinięty, gdy długi), pliki jako zwarta siatka (najwyżej PLIKI_NAJPIERW, reszta pod „+N”), ocena;
// 12.12: właściciel prosił o samą grafikę, a dostał też skrypt i raport: gdy wynik ma obraz, film, dźwięk albo dokument,
// pliki robocze (kod, tekst) chowają się pod „+N plików roboczych”
const PLIKI_NAJPIERW = 6;
const PLIKI_GLOWNE = new Set(["image", "video", "audio", "pdf", "doc", "html", "archive"]);
function WynikPracy({ k, tekst }) {
  const [calosc, setCalosc] = useState(false);
  const [wszystkie, setWszystkie] = useState(false);
  const t = tekst != null ? tekst : k.podsumowanie || "";
  const dlugi = t.length > 420;
  const wszystkiePliki = (k.pliki || []).map(fileFromPath);
  const glowne = wszystkiePliki.filter((p) => PLIKI_GLOWNE.has(p.kind));
  const robocze = glowne.length ? wszystkiePliki.length - glowne.length : 0;
  const pliki = wszystkie || !robocze ? wszystkiePliki : glowne;
  const widoczne = wszystkie ? pliki : pliki.slice(0, PLIKI_NAJPIERW);
  return html`<div class="j-wynik">
    ${t && html`<div class=${cx("j-koniec-wynik", dlugi && !calosc && "is-zwiniety")}><${TrescMd} tekst=${t} klasa="j-msg-t"/></div>`}
    ${dlugi && html`<button type="button" class="j-link" onClick=${() => setCalosc(!calosc)}>${T(calosc ? "karta.mniej" : "karta.calosc")}</button>`}
    ${pliki.length > 0 && html`<div class="j-wynik-pliki">${widoczne.map((p) => html`<${KartaPliku} key=${p.path} plik=${p} kompakt=${true}/>`)}
      ${pliki.length > widoczne.length && html`<button type="button" class="j-wynik-wiecej" onClick=${() => setWszystkie(true)}>
        ${T("karta.pliki_wiecej", { n: pliki.length - widoczne.length })}</button>`}
      ${!wszystkie && robocze > 0 && html`<button type="button" class="j-wynik-wiecej" onClick=${() => setWszystkie(true)}>
        ${T("karta.pliki_robocze", { n: robocze })}</button>`}</div>`}
    ${k.ocena && html`<p class="j-koniec-ocena"><${Awatar} agent=${{ name: k.przypisany || "jarvo" }} r=${18}/>
      <span><b>${T("karta.ocena", { sedzia: nazwaAgenta(k.przypisany || "jarvo") })}</b> ${k.ocena}</span></p>`}
  </div>`;
}

// „Web · skończone”: koniec karty z tablicy (budzenie completed) z tym, co zrobił, plikami i werdyktem sędziego
function KoniecPracy({ x, ctx }) {
  const b = x.budzenie || {};
  const k = useSklep((s) => s.karty[b.task_id] || null) || {};
  const agent = k.agent || b.wykonawca;
  const a = useAgent(agent);
  const tekst = k.podsumowanie || b.wynik || "";
  return html`<article class="j-msg j-msg-ag j-koniec" data-koniec=${b.task_id} data-agent=${agent}>
    <h3 class="j-sr">${T("karta.skonczyl", { agent: nazwaAgenta(agent) })}, ${Czas.godzina(x.ts)}</h3>
    <header class="j-msg-g"><${Awatar} agent=${a} r=${28}/><b class="j-msg-n">${nazwaAgenta(agent)}</b>
      <span class="j-koniec-tag"><${Ikona} n="check" r=${12}/>${T("karta.skonczyl_krotko")}</span>
      <time title=${czasPelny(x.ts)}>${Czas.godzina(x.ts)}</time></header>
    <p class="j-koniec-t">${tytulKarty(k.tytul || b.tytul)}${k.od && k.koniec ? html` <span class="j-karta-czas">· ${Czas.trwanie(k.koniec - k.od)}</span>` : null}</p>
    <${WynikPracy} k=${k} tekst=${tekst}/>
    <${AkcjeWiadomosci} tekst=${tekst} agent=${agent} watek=${ctx.watek} koordynator=${ctx.koordynator}/>
  </article>`;
}
