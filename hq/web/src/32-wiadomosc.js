// Wiadomości w osi wątku (docs/HQ.md „Aplikacja”, makieta V2 · Spokojny): dymek właściciela (od razu, zanim serwer
// odpowie; nieudana wysyłka z „Spróbuj ponownie” i „Usuń”), wiadomość agenta (Markdown, karty plików, Kopiuj,
// „Odpowiedz: <agent>”, znacznik „bezpośrednio”), kroki pracy (Prosty: jedna linia do rozwinięcia; Szczegóły: lista
// z podglądem wyników; każdy krok rozwija się osobno: polecenie, myśl i wynik), żywy dymek trwającej pracy (tekst
// z delt, stan, czas, kolejka), prośba o zgodę (dokładnie wybory zdarzenia, odliczanie, „Czas minął” i „Poproś
// ponownie”), błąd z „Ponów” i pozycje systemowe.

const useIdJarvo = React.useId || (() => {
  const r = useRef(null);
  if (r.current === null) r.current = `j${Math.random().toString(36).slice(2, 9)}`;
  return r.current;
});

// zegar odświeżany co `ms`, tylko gdy włączony (odliczanie zgody, czas pracy)
function useTeraz(ms, wlaczony = true) {
  const [t, setT] = useState(() => Date.now() / 1000);
  useEffect(() => {
    if (!wlaczony) return undefined;
    setT(Date.now() / 1000);
    const i = setInterval(() => setT(Date.now() / 1000), ms);
    return () => clearInterval(i);
  }, [ms, wlaczony]);
  return t;
}

function useAgent(nazwa) {
  const a = useSklep((s) => s.agenci[nazwa]);
  return a || { name: nazwa || "" };
}

const czasPelny = (ts) => (ts ? `${Czas.data(ts)}, ${Czas.godzina(ts)}` : "");
const nazwaTury = (agent, czat) => (czat ? T("czat.nazwa") : nazwaAgenta(agent));

// `rutyna`: nazwa rutyny przy raporcie (Poranny brief, Patrol floty) zamiast znacznika „bezpośrednio”; `czat`: tura
// zwykłej rozmowy (pozycja i przebieg z `czat`) ma znak iskry i podpis „Zwykła rozmowa”, nie nazwę agenta
function NaglowekAgenta({ agent, ts, bezposrednio, rutyna, silnik, czat }) {
  const a = useAgent(agent);
  return html`<header class="j-msg-g">${czat ? html`<${ZnakDo} n=${DO_CZAT} r=${28}/>` : html`<${Awatar} agent=${a} r=${28}/>`}<b class="j-msg-n">${nazwaTury(agent, czat)}</b>
    ${bezposrednio && html`<span class="j-tag">${T("msg.bezposrednio")}</span>`}
    ${rutyna && html`<span class="j-tag is-rutyna" data-rutyna=${rutyna}><span aria-hidden="true">↻ </span>${rutyna}</span>`}
    ${silnik && html`<span class="j-tag" data-silnik=${silnik}>${silnik}</span>`}
    ${ts ? html`<time title=${czasPelny(ts)}>${Czas.godzina(ts)}</time>` : null}</header>`;
}

// akcje pod wiadomością (widoczne po najechaniu i przy fokusie; na dotyku zawsze): Kopiuj, Odpowiedz: <agent>.
// `tekst` może być funkcją (żywy dymek: tekst w chwili kliknięcia, akcje nie rysują się przy każdej delcie)
const AkcjeWiadomosci = React.memo(function AkcjeWiadomosciW({ tekst, agent, watek, koordynator }) {
  const [ok, setOk] = useState(false);
  const kopiuj = async () => {
    try { await copyText(typeof tekst === "function" ? tekst() : tekst); setOk(true); setTimeout(() => setOk(false), 1500); } catch (e) { Komunikaty.pokaz(e.message || String(e), { rodzaj: "blad" }); }
  };
  const etykieta = T(ok ? "md.skopiowano" : "msg.kopiuj");
  return html`<div class="j-msg-akcje">
    ${tekst && html`<${Przycisk} rodzaj="cichy" maly ikona=${ok ? "check" : "copy"} etykieta=${etykieta} podpowiedz=${etykieta} onClick=${kopiuj}/>`}
    ${agent && agent !== koordynator && html`<${Przycisk} rodzaj="cichy" maly ikona="turn" klasa="j-msg-odp"
      onClick=${() => akcje.odpowiedz(watek, agent)}>${T("msg.odpowiedz", { agent: nazwaAgenta(agent) })}</${Przycisk}>`}
  </div>`;
});

const OBRAZ_DATA = /^data:image\/(png|jpeg|gif|webp);base64,/;

// ------------------------------------------------------------------------------------------------- właściciel
// odznaka źródła w rozmowie z rozmówcą (centrum §2.1): „z Telegrama”, „z terminala” (etykieta mono nad treścią; godzina
// stoi na osi rozmowy); wiadomość z panelu jest zwykłą wiadomością i odznaki nie ma
const ZRODLA_OBCE = new Set(["telegram", "terminal"]);
function Zrodlo({ zrodlo }) {
  if (!ZRODLA_OBCE.has(zrodlo)) return null;
  return html`<span class="j-zrodlo" data-zrodlo=${zrodlo}>${T(`zrodlo.${zrodlo}`)}</span>`;
}

// przebiegi wiadomości właściciela (wpis_id → przebiegi): jedna mapa na stan sklepu zamiast przeglądu wszystkich
// przebiegów przez każdy dymek przy każdym zdarzeniu strumienia (stan: pierwszy przebieg wpisu wygrywa, jak wcześniej)
let przebiegiWpisow = { p: null, m: null };
function przebiegiWpisu(przebiegi, id) {
  if (przebiegiWpisow.p !== przebiegi) {
    const m = new Map();
    for (const p of Object.values(przebiegi)) if (p.wpis_id) m.set(p.wpis_id, (m.get(p.wpis_id) || []).concat([p]));
    przebiegiWpisow = { p: przebiegi, m };
  }
  return przebiegiWpisow.m.get(id) || [];
}
const stanWpisu = (przebiegi, id) => (przebiegiWpisu(przebiegi, id)[0] || {}).stan || null;
// przebieg wiadomości, który czeka (Os.czekaWiadomosc): linia „W kolejce” pod nią zamiast pustego dymka agenta
const czekajacyWpisu = (przebiegi, id) => przebiegiWpisu(przebiegi, id).find(Os.czekaWiadomosc) || null;

// Wklejone kawałki cudzych wiadomości (`dane.cytaty`, miejsca liczy serwer) stoją wcięte na szaro, słowa właściciela normalnie.
function trescZCytatami(tekst, cytaty) {
  if (!cytaty || !cytaty.length) return renderujInline(Md.linki(tekst));
  const kawalki = [];
  let od = 0;
  const moje = (koniec) => {
    const t = tekst.slice(od, koniec).trim();
    if (t) kawalki.push(html`<div key=${od}>${renderujInline(Md.linki(t), `w${od}-`)}</div>`);
  };
  for (const c of cytaty) {
    moje(c.od);
    const autor = c.kto ? `${c.kto}, ${Czas.godzina(c.kiedy)}` : undefined;
    kawalki.push(html`<blockquote key=${`c${c.od}`} class="j-cytat" title=${autor}>${renderujInline(Md.linki(tekst.slice(c.od, c.do).trim()), `c${c.od}-`)}</blockquote>`);
    od = c.do;
  }
  moje(tekst.length);
  return kawalki;
}

function WiadomoscWlasciciela({ x, k, rozmowca }) {
  const o = x.oczekuje, w = x.wpis || {};
  // Długi prompt nie może blokować pierwszej klatki po Enter. Pełny tekst z linkami po potwierdzeniu lub błędzie.
  const wDrodze = o && o.stan === "wysylanie" && x.tekst && x.tekst.length > 4096;
  const adresaci = (o ? o.adresaci : w.adresaci) || [];
  const bezposrednio = !rozmowca && (o ? adresaci.length > 0 : x.tryb === "bezposrednio");
  // zapisany wpis: załączniki z /upload (path, name, size, kind) i obrazy z wiadomości (path); bez powtórek ścieżek
  const pliki = o ? o.pliki || [] : [...new Map((x.pliki || [])
    .concat((w.zalaczniki || []).filter((z) => z && z.path).map((z) => ({ ...fileFromPath(z.path), ...z })))
    .concat((w.obrazy || []).filter((b) => b && b.path).map((b) => ({ ...fileFromPath(b.path), size: b.size })))
    .map((p) => [p.path, p])).values()];
  // obrazy tej wiadomości z kompozytora (ObrazyWyslane po kluczu wysyłki): zapisana karta nie pobiera ich drugi raz
  const zKompozytora = (!o && w.klucz && ObrazyWyslane.get(w.klucz)) || [];
  const gotowy = new Map((w.obrazy || []).map((b, i) => [b && b.path, zKompozytora[i] || null]));
  const obrazy = (o ? (o.obrazy || []).filter((b) => OBRAZ_DATA.test(b.dane || "")).map((b) => ({ plik: plikObrazuWDrodze(b), obraz: b.dane })) : [])
    .concat(pliki.filter((p) => p.kind === "image").map((p) => ({ plik: p, obraz: gotowy.get(p.path) || null })));
  const reszta = pliki.filter((p) => p.kind !== "image");
  // dopisana do trwającej tury (Enter w trakcie pracy, „Wyślij teraz do trwającej pracy” albo sama z kolejki):
  // „Dopisuję…”, potem „Dopisana”; wróciła do kolejki albo poszła jako własna tura = pokazuje to jej żywy dymek
  const dop = !!(w.dane && w.dane.dopisane_do);
  const stanDop = useSklep((s) => (o ? null : stanWpisu(s.przebiegi, x.id)));
  const czeka = useSklep((s) => (o ? null : czekajacyWpisu(s.przebiegi, x.id)));
  return html`<article class="j-msg j-msg-ja" data-wpis=${o ? undefined : x.id} data-zrodlo=${rozmowca ? x.zrodlo || "panel" : undefined}>
    <h3 class="j-sr">${T("os.ty")}, ${Czas.godzina(x.ts)}</h3>${x.ts ? html`<time class="j-msg-ts" aria-hidden="true">${Czas.godzina(x.ts)}</time>` : null}
    ${bezposrednio && adresaci.length > 0 && html`<p class="j-msg-tag"><${Ikona} n="turn" r=${14}/>
      <span>${T("msg.bezposrednio")} · ${adresaci.map(nazwaAgenta).join(", ")}</span></p>`}
    ${x.tekst && html`<div class=${cx("j-babel", o && o.stan === "blad" && "is-blad")} title=${czasPelny(x.ts)}>
      ${rozmowca && html`<${Zrodlo} zrodlo=${x.zrodlo}/>`}${wDrodze ? `${x.tekst.slice(0, 256)}…` : trescZCytatami(x.tekst, w.dane && w.dane.cytaty)}</div>`}
    ${(obrazy.length > 0 || reszta.length > 0) && html`<div class="j-msg-pliki">
      ${obrazy.length > 0 && html`<${RzadObrazow} obrazy=${obrazy}/>`}
      ${reszta.map((p) => html`<${KartaPliku} key=${p.path} plik=${p} kompakt=${true}/>`)}</div>`}
    ${o && html`<${StanWysylki} o=${o} k=${k}/>`}
    ${(stanDop === "dopisany" || stanDop === "wlaczony" || (dop && !stanDop)) && html`<p class="j-msg-stan is-dop">
      <${Ikona} n="plus" r=${12}/>${T(stanDop === "dopisany" ? "msg.dopisuje" : "msg.dopisana")}</p>`}
    ${czeka && html`<${LiniaKolejki} p=${czeka}/>`}
  </article>`;
}

// Meldunek programu w wątku (Os.automat): jedna szara linia z pierwszym zdaniem, całość po stuknięciu
function WiadomoscAutomatu({ x, a }) {
  const [otwarte, setOtwarte] = useState(false);
  return html`<div class=${cx("j-msg-auto", otwarte && "is-otwarte")} data-wpis=${x.id}>
    <button type="button" aria-expanded=${String(otwarte)} onClick=${() => setOtwarte(!otwarte)}>
      <time>${Czas.godzina(x.ts)}</time><span>${a.zdanie}</span><${Ikona} n="right" r=${12}/></button>
    ${otwarte && html`<${TrescMd} tekst=${a.tekst} klasa="j-msg-t"/>`}</div>`;
}

// Stan wysyłki dotyczy żądania z przeglądarki, nie pracy modelu.
function StanWysylki({ o, k }) {
  if (o.stan === "blad") {
    return html`<p class="j-msg-stan is-blad" role="alert"><${Ikona} n="alert" r=${14}/>
      <span>${T("wysylka.nie_wyslano")}${o.blad ? ` ${o.blad}` : ""}</span>
      <button type="button" class="j-link" onClick=${() => akcje.ponowWysylke(k, o.klucz)}>${T("ui.ponow")}</button>
      <button type="button" class="j-link" onClick=${() => akcje.porzucWysylke(k, o.klucz)}>${T("wysylka.usun")}</button></p>`;
  }
  return html`<p class="j-msg-stan" role="status">${T("wysylka.wysylam")}</p>`;
}

// ------------------------------------------------------------------------------------------------- agent
// „[[czeka-na-tak]]” (centrum §6): rozmówca z potwierdzeniami kończy plan tym znacznikiem. Znacznik nie trafia do
// widoku; pod ostatnią taką odpowiedzią bez odpowiedzi właściciela stoją „Tak, wykonaj” i „Nie” (zwykła wiadomość
// „tak”/„nie”, wykonanie przychodzi w następnej turze), a po odpowiedzi jedna spokojna linia z nią.
const ZNACZNIK_TAK = "[[czeka-na-tak]]";
// tekst agenta w panelu: bez znacznika zgody i bez „karta” (też komentarze w trakcie tury, których nie przepuszcza hak
// odpowiedzi; ta sama zamiana co wiedza/plugin/styl.py `bez_karty`: odmiana, czasownik -ła → -ło, kod w `…` bez zmian)
const KARTA = { karta: "zadanie", karty: "zadania", "kartę": "zadanie", "kartą": "zadaniem", karcie: "zadaniu", kart: "zadań",
  kartom: "zadaniom", kartami: "zadaniami", kartach: "zadaniach" };
const KARTA_RE = /(^|[^\p{L}`/.-])(?:(\p{L}+(?:a|ą|ę|ej))([ \t]+))?(karta|karty|kartę|kartą|karcie|kartami|kartach|kartom|kart)(?![\p{L}])(?!\s+(?:\d{4}(?!\d)|graficzn|kredytow|płatnicz|debetow|podarunkow|SIM|pamięci|sieciow|dźwiękow|wideo|przeglądar|telefon|NFC))([ \t]+\p{L}+ła(?![\p{L}]))?/giu;
const zJak = (wzor, s) => (wzor[0] === wzor[0].toUpperCase() ? s[0].toUpperCase() + s.slice(1) : s);
// Przypadek wynika z rzeczownika: „nową kartę” → „nowe zadanie”, „nową kartą” → „nowym zadaniem”.
const ZAIMEK_KARTY = { karta: "to", kartę: "to", kartą: "tym", karcie: "tym", karty: "tego" };
const zPrzymiotnik = (p, r) => {
  const m = p.toLowerCase();
  if (/^t(a|ę|ą|ej)$/.test(m) && ZAIMEK_KARTY[r]) return zJak(p, ZAIMEK_KARTY[r]);
  if (r === "karta" && m === "ona") return zJak(p, "ono");
  if (r === "karta" && /(owa|na|ta|ja|ia|nasza|pierwsza)$/.test(m)) return zJak(p, m.slice(0, -1) + "e");
  if (!/^(now|jedn|kolejn|ostatni|poprzedni|pierwsz|następn|moj|twoj|nasz)(ą|ej)$/.test(m)) return p;
  const rdzen = m.replace(/(ą|ej)$/, "");
  if (r === "kartę") return zJak(p, rdzen + "e");
  if (r === "karty") return zJak(p, rdzen + "ego");
  if (r !== "karcie" && r !== "kartą") return p;
  return zJak(p, rdzen + (rdzen.endsWith("i") ? "m" : rdzen.endsWith("j") ? "im" : "ym"));
};
// Jak w styl.py: w rozmowie np. o GPU „do środka karty” zostaje bez zmian. Wyjątkiem jest osobna
// fraza wyraźnie o zadaniu („Karta wróciła do oceny”), również gdy identyfikator stoi w `kodzie`.
const O_INNEJ_KARCIE = /(?<![\p{L}\d])(?:sald[oaue]|doładow\p{L}*|sejf\p{L}*|płatnoś\p{L}*|numer\p{L}*|visa|mastercard|solcard|revolut|przedpłacon\p{L}*|cv[vc]|3-?d ?secure|3ds|bank\p{L}*|zapła[tc]\p{L}*|płac\p{L}*|zakup\p{L}*|kup(?:i[łćl]\p{L}*|ion\p{L}*|uj\p{L}*)?|sklep\p{L}*|transakcj\p{L}*|obciąż\p{L}*|declin\p{L}*|wydawc\p{L}*|stripe|checkout|blik|graficzn\p{L}*|gpu|vram|nvidia|geforce|radeon|rtx|gtx|rx|3d|przeglądar\p{L}*|chrome|firefox\p{L}*|safari)(?![\p{L}\d])|(?<!\p{L})(?:USD|PLN|zł)(?![\p{L}\d])/iu;
const CZYNNOSC_PRZEGLADARKI = /(?<!\p{L})(?:w\s+(?:nowej|osobnej|aktywnej)\s+karcie|(?:otwórz|otworz\p{L}*|otwiera\p{L}*)\s+nową\s+kartę|odśwież\p{L}*\s+(?:aktywną\s+)?kartę|przełącz\p{L}*\s+(?:się\s+)?między\s+kartami)(?!\p{L})/iu;
const O_ZADANIU = /(?<![\p{L}\d])(?:t_?[0-9a-f]{4,}|ocen\p{L}*|w toku|kanban\p{L}*|specjalist\p{L}*|list\p{L}+ zadań)(?![\p{L}\d])/iu;
const zamienKarty = (t) => t.replace(KARTA_RE, (_, przed, p, odstep, r, czas) => {
  const rzecz = r.toLowerCase();
  return przed + (p ? zPrzymiotnik(p, rzecz) + odstep : "") + zJak(r, KARTA[rzecz]) +
    (czas && rzecz === "karta" ? czas.slice(0, -1) + "o" : czas || "");
});
const bezKarty = (t) => {
  if (!t || !/kar(t|ci)/i.test(t)) return t;
  const mieszane = O_INNEJ_KARCIE.test(t) || CZYNNOSC_PRZEGLADARKI.test(t);
  if (mieszane && !O_ZADANIU.test(t)) return t;
  const fraza = (f) => {
    if (mieszane && (!O_ZADANIU.test(f) || O_INNEJ_KARCIE.test(f))) return f;
    return f.includes("`") ? f.split(/(`[^`\n]*`)/).map((c, i) => i % 2 ? c : zamienKarty(c)).join("") : zamienKarty(f);
  };
  // Nie przecinaj `kodu` na kropce ani kwoty na przecinku.
  return mieszane ? t.replace(/(?:`[^`\n]*`|[^\n`!?;|.,]|[.,](?=\d))+/g, fraza) : fraza(t);
};
// „[[oddaj]]” (jarvo/sesje_omp.py): skończona sprawa oddana w trakcie tury; w widoku bez znacznika
// Sesje omp (Operator, Kernel: agent „s:…”) nie mają listy zadań floty, więc „karta” znaczy u nich to, co napisały.
const bezZnacznika = (t, agent) => {
  const czysty = t && (t.includes(ZNACZNIK_TAK) || t.includes(Os.ZNACZNIK_ODDAJ) || t.includes("[[zgoda-platnosc:"))
    ? t.split(ZNACZNIK_TAK).join("").split(Os.ZNACZNIK_ODDAJ).join("").replace(Os.PROSBA_PLATNOSCI_G, "").trim() : t;
  return String(agent || "").startsWith("s:") ? czysty : bezKarty(czysty);
};
const czekaNaTak = (x) => !!(x && (Os.pyta(x) || (x.przebieg && String(x.przebieg.tekst || "").includes(ZNACZNIK_TAK))));

// Zgoda na płatność: kwota i sklep z prośby agenta, zgodę zapisuje serwer dopiero po kliknięciu właściciela (jeden
// sklep, jedna płatność, 30 minut); napisane „tak” jej nie daje
function ZgodaPlatnosci({ prosba, pozycja, tak, ctx }) {
  const [stan, setStan] = useState(null);                  // null | "wysyla" | {blad}
  if (tak !== "czeka") {
    return html`<p class="j-tak-po" data-tak-po=""><${Ikona} n="check" r=${14}/><span>${T("tak.odpowiedziano", { tekst: tak })}</span></p>`;
  }
  const decyzja = async (wyslij) => {
    setStan("wysyla");
    try {
      await wyslij(ctx.watek, { ...prosba, pozycja });
      // przyciski zostają zablokowane, aż w rozmowie stanie decyzja; bez strumienia przychodzi tym odczytem
      akcje.otworzWatek(ctx.watek).catch(() => akcje.dociagnijOs(ctx.watek));
    } catch (e) { setStan({ blad: e.tekst() }); }
  };
  const wysyla = stan === "wysyla";
  return html`<div class="j-tak" role="group" aria-label=${T("plat.etykieta")} data-zgoda-platnosci=${prosba.odbiorca}>
    <p class="j-tak-t">${T("plat.tytul")}</p>
    <dl class="j-tak-dl"><dt>${T("plat.kwota")}</dt><dd>${prosba.kwota}</dd><dt>${T("plat.sklep")}</dt><dd>${prosba.odbiorca}</dd></dl>
    <div class="j-tak-b">
      <${Przycisk} rodzaj="mocny" ikona="check" disabled=${wysyla} data-tak="platnosc" onClick=${() => decyzja(api.rozmowy.zgodaPlatnosci)}>${T("plat.tak")}</${Przycisk}>
      <${Przycisk} disabled=${wysyla} data-tak="nie" onClick=${() => decyzja(api.rozmowy.odmowaPlatnosci)}>${T("tak.nie")}</${Przycisk}>
    </div>
    <p class="j-tak-u">${T("plat.uwaga")}</p>
    ${stan && stan.blad && html`<p class="j-tak-blad" role="alert">${stan.blad}</p>`}</div>`;
}

function TakNie({ tak, ctx }) {
  const [wysyla, setWysyla] = useState(false);
  if (tak !== "czeka") {
    return html`<p class="j-tak-po" data-tak-po=""><${Ikona} n="check" r=${14}/><span>${T("tak.odpowiedziano", { tekst: tak })}</span></p>`;
  }
  const odpowiedz = async (tekst) => {
    setWysyla(true);
    try { await akcje.wyslij({ watek: ctx.watek, tekst, koordynator: ctx.koordynator }); } finally { setWysyla(false); }
  };
  return html`<div class="j-tak" role="group" aria-label=${T("tak.etykieta")}>
    <p class="j-tak-t">${T("tak.tytul")}</p>
    <div class="j-tak-b">
      <${Przycisk} rodzaj="mocny" ikona="check" disabled=${wysyla} data-tak="tak" onClick=${() => odpowiedz("tak")}>${T("tak.tak")}</${Przycisk}>
      <${Przycisk} disabled=${wysyla} data-tak="nie" onClick=${() => odpowiedz("nie")}>${T("tak.nie")}</${Przycisk}>
    </div></div>`;
}

function WiadomoscAgenta({ x, ctx, ostatniaPrzebiegu, tak }) {
  const pomin = useMemo(() => new Set((x.pliki || []).map((p) => p.path)), [x.pliki]);
  const bezposrednio = x.tryb === "bezposrednio" && x.agent !== ctx.koordynator && !ctx.rozmowca;
  const tekst = bezZnacznika(x.tekst, x.agent);
  const platnosc = tak ? Os.prosbaPlatnosci(x.tekst) : null;
  const rutyna = x.rodzaj === "rutyna" ? (x.rutyna && x.rutyna.nazwa) || T("rap.rutyna") : null;
  // wcześniejsze teksty tury mają własne godziny (PracaTury): nagłówek nosi godzinę pierwszego, odpowiedź swoją
  const pierwszy = Os.pierwszyTekst(x.kroki);
  const naglowekTs = pierwszy ? pierwszy.ts : x.ts;
  return html`<article class=${cx("j-msg", "j-msg-ag", rutyna && "is-rutyna")} data-pozycja=${x.id} data-agent=${x.agent}>
    <h3 class="j-sr">${nazwaTury(x.agent, x.czat)}${rutyna ? ` · ${rutyna}` : ""}, ${Czas.godzina(naglowekTs)}</h3>
    <${NaglowekAgenta} agent=${x.agent} ts=${naglowekTs} bezposrednio=${bezposrednio} rutyna=${rutyna} silnik=${x.silnik} czat=${x.czat}/>
    ${x.kroki && x.kroki.length > 0 && html`<${PracaTury} kroki=${x.kroki} szczegoly=${ctx.szczegoly} watek=${ctx.watek} agent=${x.agent}/>`}
    ${x.poprzedniRaport && html`<details class="j-msg-meta"><summary>${L("Wcześniejsza wersja raportu", "Earlier report")} · ${Czas.godzina(x.poprzedniRaport.ts)}</summary>
      <${TrescMd} tekst=${bezZnacznika(x.poprzedniRaport.tekst, x.agent)} pomin=${pomin} klasa="j-msg-t"/></details>`}
    ${pierwszy && html`<time class="j-msg-wt">${Czas.godzina(x.ts)}</time>`}
    ${(ctx.karta && ctx.karta(tekst, pomin)) || html`<${TrescMd} tekst=${tekst} pomin=${pomin} klasa="j-msg-t"/>`}
    ${x.pliki && x.pliki.length > 0 && html`<${PlikiAgenta} pliki=${x.pliki}/>`}
    ${tak && (platnosc ? html`<${ZgodaPlatnosci} prosba=${platnosc} pozycja=${x.id} tak=${tak} ctx=${ctx}/>` : html`<${TakNie} tak=${tak} ctx=${ctx}/>`)}
    ${ostatniaPrzebiegu && x.wykonawca && html`<p class="j-msg-meta j-wykonawca">
      ${L("Odpowiedź", "Answered by")}: ${x.wykonawca.dostawca} · ${x.wykonawca.model}
      ${x.wykonawca.wybrano && html`<span>${L("Wybrano", "Selected")}: ${x.wykonawca.wybrano}</span>
        <span>${L("Brama nie podała powodu zmiany.", "The gateway did not report a reason for the change.")}</span>`}
      ${x.wykonawca.powod === "dostawca_niedostepny" && html`<span>${L("Główny dostawca profilu był niedostępny.", "The profile’s main provider was unavailable.")}</span>`}
      ${x.wykonawca.powod === "lokalny_niedostepny" && html`<span>${L("Serwer lokalny nie miał wybranego modelu.", "The local server did not have the selected model.")}</span>`}
    </p>`}
    ${ostatniaPrzebiegu && x.przebieg_id && html`<${ZgodaPoKoncu} pid=${x.przebieg_id} ctx=${ctx}/>`}
    ${x.zatrzymany && html`<${MetaPrzebiegu} p=${x.zatrzymany}/>`}
    <${AkcjeWiadomosci} tekst=${tekst} agent=${ctx.rozmowca ? null : x.agent} watek=${ctx.watek} koordynator=${ctx.koordynator}/>
  </article>`;
}

// wygasła zgoda zostaje pod ostatnią wiadomością przebiegu także po jego końcu, tak samo linia z odpowiedzią właściciela
function ZgodaPoKoncu({ pid, ctx }) {
  const p = useSklep((s) => s.przebiegi[pid]);
  const z = p && (p.zgoda_wygasla || (p.zgoda && p.zgoda.wygasla ? p.zgoda : null));
  if (z) return html`<${React.Fragment}>${wGrupie(p) && html`<${ZgodaOdpowiedzi} lista=${p.zgoda_odp}/>`}
    <${ZgodaWygasla} p=${p} z=${z} ctx=${ctx}/></${React.Fragment}>`;
  return p && p.zgoda_odp ? html`<${ZgodaOdpowiedzi} lista=${p.zgoda_odp}/>` : null;
}

// po „Zezwól” albo „Odmów” karta znika, a zostaje jedna spokojna linia z tym, co się stało
// (tabIndex -1: po kliknięciu w karcie fokus przechodzi tutaj, a nie na <body>); przy prośbach naraz mówi, na co
const wGrupie = (p) => (p.zgoda_odp || []).some((o) => o.inne);
const ZgodaOdpowiedzi = ({ lista }) => lista.map((o) => html`<${ZgodaOdpowiedz} key=${o.request_id} odp=${o}/>`);
function ZgodaOdpowiedz({ odp }) {
  const nie = odp.wybor === "deny";
  return html`<p class=${cx("j-zgoda-po", nie && "is-nie")} data-wybor=${odp.wybor} data-zgoda-po=${odp.request_id} tabIndex="-1"><${Ikona} n=${nie ? "x" : "check"} r=${14}/>
    <span>${nie ? T("zgoda.odp_nie") : T("zgoda.odp_tak", { wybor: T(`zgoda.w_${odp.wybor}`) })}${odp.czego ? ` · ${odp.czego.slice(0, 200)}` : ""}</span></p>`;
}

// ------------------------------------------------------------------------------------------------- kroki pracy
const czasownik = (k) => (isPL() ? k.verb || k.narzedzie : k.verb_en || k.verb || k.narzedzie) || "";
const KROKI_NAJPIERW = 80;

function SzczegolyKroku(p) {
  const stan = usePakiet("krok");
  if (stan !== "ok") return html`<div id=${p.id} class="j-krok-sz" role="status">${stan === "blad" ? T("krok.nie_wczytano") : p.skrotKroku}</div>`;
  return html`<${Zasoby.wez("KrokSzczegoly")} ...${p}/>`;
}

// Lista kroków jak w terminalu omp, ale bez ściany (28.11 właściciel: „po każdym kroku ma się zwijać”): rozwinięty jest
// tylko bieżący krok trwającej tury (myśl, która właśnie się pisze, albo narzędzie z wyjściem na żywo), każdy skończony
// to jedna linia (godzina, narzędzie albo „myślę”, skrót), rozwijana stuknięciem: krok z adresem (`ref`) pyta serwer
// o szczegóły (KrokSzczegoly), myśl i komentarz pokazują całość, krok Hermesa bez adresu swój podgląd. Na żywo widać
// ostatnie KROKI_ZYWE linie, reszta pod „Pokaż wcześniejsze”. Każda linia to osobny komponent (memo): delta myśli
// i wyjście narzędzia rysują tylko swój krok.
const KROKI_ZYWE = 3;
const skrot = (t) => String(t || "").replace(/\s+/g, " ").trim().slice(0, 200);

const KrokLinia = React.memo(function KrokLiniaW({ k, klucz, otwarty, trwa, szczegoly, watek, id, przelacz, agent }) {
  const tekstowy = k.komentarz != null;
  if (tekstowy && trwa) {       // myśl, która właśnie się pisze: cały tekst, przewinięty na koniec
    return html`<li class=${cx("is-komentarz", k.mysl && "is-mysl", "is-trwa")}><time>${Czas.godzina(k.ts)}</time>
      <${TekstNaZywo} tekst=${k.komentarz}/></li>`;
  }
  if (tekstowy) {
    if (!String(k.komentarz).trim()) return null;
    // linia przycisku zawsze jedna (skrót), pełny tekst po rozwinięciu pod nią, w kolumnie treści (nie pod godziną)
    return html`<li class=${cx("is-komentarz", k.mysl && "is-mysl", "is-linia")}><time>${Czas.godzina(k.ts)}</time>
      <button type="button" class="j-kroki-o j-kroki-k" aria-expanded=${String(otwarty)} onClick=${() => przelacz(klucz)}>
        <span>${k.mysl ? html`<b>${T("krok.mysl")}</b>` : skrot(bezZnacznika(k.komentarz, agent))}</span><${Ikona} n="right" r=${12}/></button>
      ${otwarty && html`<div class="j-kroki-kom">${k.mysl ? html`<p>${k.komentarz}</p>` : html`<${TrescMd} tekst=${bezZnacznika(k.komentarz, agent)}/>`}</div>`}</li>`;
  }
  const zRef = !!(watek && k.ref);
  const rozwin = zRef || k.detail || k.podglad || k.kod || k.generuje;
  const opis = html`<b>${czasownik(k)}</b>${k.blad ? html` <span class="j-kroki-blad">· ${T("kroki.blad")}</span>` : null}`;
  return html`<li class=${cx(k.blad && "is-blad", trwa && "is-trwa", "is-linia")}>
    <time>${Czas.godzina(k.ts)}</time>
    ${rozwin ? html`<button type="button" class="j-kroki-o j-kroki-k" aria-expanded=${String(otwarty)} aria-controls=${id}
        onPointerDown=${() => { if (!otwarty && zRef && !trwa && !Zasoby.oszczednie()) Zasoby.wez("odczytajKrok")?.(watek, k.ref).catch(() => {}); }}
        onClick=${() => przelacz(klucz)}><span>${opis}</span><${Ikona} n="right" r=${12}/></button>`
      : html`<span class="j-kroki-o">${opis}</span>`}
    ${otwarty && (zRef && !trwa ? html`<${SzczegolyKroku} id=${id} watek=${watek} krokRef=${k.ref}
      skrotKroku=${`${czasownik(k)}${Os.szczegolKroku(k)}${k.czas_ms > 0 ? ` · ${Czas.trwanie(k.czas_ms / 1000)}` : ""}`}/>`
      : html`<div class="j-krok-sz" id=${id}>
        <p class="j-krok-sz-h">${Os.szczegolKroku(k)}${szczegoly && k.czas_ms > 0 ? ` · ${Czas.trwanie(k.czas_ms / 1000)}` : ""}</p>
        ${k.kod && html`<${KodKroku} k=${k} zywy=${trwa}/>`}
        ${k.podglad && html`<${PodgladKroku} tekst=${(k.narzedzie === "delegate_task" && Os.wynikDelegacji(k.podglad)) || k.podglad}/>`}
        ${trwa && k.narzedzie === "wait" && html`<p class="j-krok-sz-n">${T("krok.czeka_tlo")}</p>`}
      </div>`)}</li>`;
});

function KrokiLista({ kroki, szczegoly, watek, zywe, agent }) {
  const [wszystkie, setWszystkie] = useState(false);
  const [rozwiniete, setRozwiniete] = useState(() => new Set());
  const id = useIdJarvo();
  const przelacz = useCallback((klucz) => setRozwiniete((s) => {
    const n = new Set(s);
    if (n.has(klucz)) n.delete(klucz); else n.add(klucz);
    return n;
  }), []);
  const start = Math.max(0, kroki.length - (wszystkie ? kroki.length : zywe ? KROKI_ZYWE : KROKI_NAJPIERW));
  // bieżący krok: ostatni, gdy tura trwa, a on jeszcze się pisze (myśl `trwa`) albo trwa (narzędzie bez czasu)
  const ost = kroki[kroki.length - 1];
  const trwa = zywe && ost && (ost.komentarz != null ? !!ost.trwa : ost.czas_ms == null) ? kroki.length - 1 : -1;
  const linie = [];
  for (let i = start; i < kroki.length; i++) {
    const k = kroki[i], klucz = k.kid || k.ref || String(i);
    linie.push(html`<${KrokLinia} key=${klucz} k=${k} agent=${agent} klucz=${klucz} otwarty=${rozwiniete.has(klucz)} trwa=${i === trwa}
      szczegoly=${szczegoly} watek=${watek} id=${`${id}-${i}`} przelacz=${przelacz}/>`);
  }
  // liczba jak w nagłówku (same narzędzia, bez myśli i komentarzy): ukryte i widoczne kroki sumują się do niego
  const ukryte = start > 0 ? Os.krokiPodsumowanie(kroki.slice(0, start)).n : 0;
  return html`<div class="j-kroki-l">
    ${start > 0 && html`<button type="button" class="j-link" onClick=${() => setWszystkie(true)}>
      ${ukryte ? T("kroki.wczesniejsze", { n: ukryte }) : T("kroki.wczesniejsze_mysli")}</button>`}
    <ol>${linie}</ol></div>`;
}

function useKoniecKroku(tekst, zmiennyRozmiar = false) {
  const ref = useRef(null), dol = useRef(true), ost = useRef(0);
  const dopasuj = useCallback(() => {
    const el = ref.current;
    if (dol.current) el.scrollTop = el.scrollHeight;
    ost.current = el.scrollTop;
  }, []);
  React.useLayoutEffect(dopasuj, [tekst, dopasuj]);
  React.useLayoutEffect(() => {
    if (!zmiennyRozmiar || !window.ResizeObserver) return;
    const ro = new ResizeObserver(dopasuj);
    ro.observe(ref.current);
    return () => ro.disconnect();
  }, [zmiennyRozmiar, dopasuj]);
  // od końca odkleja tylko przewinięcie wstecz (dopisany tekst przed zdarzeniem scroll nie odkleja)
  return { ref, onScroll: ({ currentTarget: el }) => {
    const d = el.scrollHeight - el.scrollTop - el.clientHeight <= 8;
    if (d || el.scrollTop < ost.current) dol.current = d;
    ost.current = el.scrollTop;
  } };
}

function TekstNaZywo({ tekst }) {
  return html`<div ...${useKoniecKroku(tekst)} class="j-kroki-kom"><p>${tekst}</p></div>`;
}

function PodgladKroku({ tekst }) {
  return html`<pre ...${useKoniecKroku(tekst)} class="j-kroki-podglad">${tekst}</pre>`;
}

// Kod, który model pisze w argumentach narzędzia (write_file, patch): blok kodu z Markdownu (części układu, przewijanie
// za nowymi liniami, póki czytelnik jest na dole), podpisany nazwą pliku.
function KodKroku({ k, zywy }) {
  const plik = String(k.detail || "").trim().split(/[\\/]/).pop();
  return html`<div class="j-kroki-kod"><${BlokKodu} jezyk=${plik} kod=${k.kod} zywy=${zywy}/></div>`;
}

// Prosty: zwinięta linia „12 kroków · 2:05” (przy trwającej pracy też ostatni krok), bez licznika błędów narzędzi
// (zwykle odzyskane potknięcia, a czerwone „2 błędy” pod odpowiedzią wyglądało jak awaria; błąd widać na liście kroków);
// Otwarta lista nie rozwija narzędzi. Tylko bieżący opis myślenia jest widoczny automatycznie.
const Kroki = React.memo(function KrokiW({ kroki, szczegoly, zywe, watek, agent }) {
  const [otwarte, setOtwarte] = useState(!!zywe);
  useEffect(() => setOtwarte(!!zywe), [zywe]);
  const id = useIdJarvo();
  const s = Os.krokiPodsumowanie(kroki);
  if (!s.n) return kroki.length ? html`<div class=${cx("j-kroki", zywe && "is-zywe")}>
    <${KrokiLista} kroki=${kroki} szczegoly=${szczegoly} watek=${watek} zywe=${zywe} agent=${agent}/></div>` : null;
  return html`<div class=${cx("j-kroki", zywe && "is-zywe")}>
    <button type="button" class="j-kroki-b" aria-expanded=${String(otwarte)} aria-controls=${id} onClick=${() => setOtwarte(!otwarte)}>
      <${Ikona} n="right" r=${14}/><span>${T("os.kroki", { n: s.n })}${zywe ? html`<${CzasKrokow} s=${s}/>` : s.sekundy ? ` · ${Czas.trwanie(s.sekundy)}` : ""}</span>
      ${szczegoly && s.bledy > 0 && html`<span class="j-kroki-blad">· ${T("kroki.bledy", { n: s.bledy })}</span>`}
      ${zywe && s.ostatni && html`<span class="j-kroki-teraz">· ${czasownik(s.ostatni)}</span>`}
    </button>
    <div id=${id} hidden=${!otwarte}>${otwarte && html`<${KrokiLista} kroki=${kroki} szczegoly=${szczegoly} watek=${watek} zywe=${zywe} agent=${agent}/>`}</div>
  </div>`;
});

// Praca tury w wiadomości: teksty sprzed kolejnych narzędzi widać od razu między zwiniętymi grupami kroków
// (Os.czesciTury), na żywo jest tylko ostatnia grupa. Tak samo u agentów Hermesa i w sesjach omp (Operator, Kernel).
const PracaTury = React.memo(function PracaTuryW({ kroki, szczegoly, zywe, watek, agent }) {
  const czesci = useMemo(() => Os.czesciTury(kroki), [kroki]);
  return czesci.map((c, i) => (c.kroki
    ? html`<${Kroki} key=${`k${i}`} kroki=${c.kroki} szczegoly=${szczegoly} zywe=${zywe && i === czesci.length - 1} watek=${watek} agent=${agent}/>`
    : html`<${React.Fragment} key=${`t${i}`}><time class="j-msg-wt">${Czas.godzina(c.ts)}</time>
        <${TrescMd} tekst=${bezZnacznika(c.tekst, agent)} klasa="j-msg-t"/></${React.Fragment}>`));
});

// czas kroków w trakcie tury: skończone narzędzia + trwające liczone co sekundę (29.11 właściciel: „ma liczyć na
// bieżąco”); osobny komponent, więc co sekundę rysuje się tylko ten napis, nie lista kroków
function CzasKrokow({ s }) {
  const teraz = useTeraz(1000, true);
  const ost = s.ostatni;
  const trwa = ost && ost.czas_ms == null && ost.ts ? Math.max(0, teraz - ost.ts) : 0;
  const sek = Math.round((s.ms || 0) / 1000 + trwa) || s.sekundy;
  return sek ? ` · ${Czas.trwanie(sek)}` : "";
}

// ------------------------------------------------------------------------------------------------- zgoda
// kwota i odbiorca prośby o płatność; „nie podano” i dopiski o centach wstawia wtyczka zgód, reszta to treść narzędzia
function DanePlatnosci({ d }) {
  const t = (s) => (/^(?:kwoty )?nie podano$/.test(s) ? T("zgoda.p_brak") : s.replaceAll("(też: ", `(${T("zgoda.p_tez")}: `)
    .replaceAll("(w centach)", `(${T("zgoda.p_centy")})`).replaceAll("(w groszach)", `(${T("zgoda.p_grosze")})`));
  const wiersze = [["plat.kwota", t(d.kwota)], ["zgoda.p_odbiorca", t(d.odbiorca)], ["zgoda.p_ilosc", d.ilosc], ["zgoda.p_za", d.za], ["zgoda.p_narzedzie", d.narzedzie]];
  return html`<dl class="j-tak-dl">${wiersze.filter(([, w]) => w).map(([k, w]) => html`<${React.Fragment} key=${k}><dt>${T(k)}</dt><dd>${w}</dd></${React.Fragment}>`)}</dl>`;
}

function Zgoda({ p, z }) {
  const teraz = useTeraz(1000);
  const [wysylam, setWysylam] = useState(null);
  const [szczegolyOtwarte, setSzczegoly] = useState(false);
  const [wiecej, setWiecej] = useState(null);
  const id = useIdJarvo();
  const { widoczne, wiecej: ukryte } = Os.wyboryZgody(z.wybory);
  const odliczanie = Czas.odliczanie(z.wygasa_at, teraz);
  const odpowiedz = async (w) => {
    setWysylam(w);
    try { await akcje.zgoda(p, z, w); } finally { setWysylam(null); }
  };
  // 29.11 właściciel: „krótkie streszczenie, co to robi, zdanie plus kod i tyle”: zdanie agenta przed krokiem (`co`),
  // bez niego zdanie o ryzyku; polecenie widać od razu, powód zgody (opis Hermesa, techniczny) tylko pod „Dlaczego pyta”
  const ryzyko = isPL() && z.ryzyko ? z.ryzyko : T(`zgoda.r_${Os.ryzyko(z)}`);
  // przy płatności i usunięciu konta zdanie agenta nie zastępuje tego, o co chodzi: stoi pod spodem
  const wazna = Os.rodzajZgody(z), dane = Os.opisPlatnosci(z);
  const zdanie = wazna ? ryzyko : z.co || ryzyko;
  const szczegoly = !!z.opis;
  return html`<div class="j-zgoda" role="group" aria-labelledby=${`${id}-q ${id}-d`}>
    <p class="j-zgoda-h"><${Ikona} n="hand" r=${14}/><span>${T("zgoda.naglowek", { agent: nazwaAgenta(p.agent) })}</span>
      <span class="j-rozpych"></span>
      <span class=${cx("j-zgoda-czas", odliczanie.zostalo <= 10 && "is-malo")} role="timer" aria-live="off"
        title=${T("zgoda.czas_opis")}>${odliczanie.minelo ? T("zgoda.mija") : odliczanie.tekst}</span></p>
    <p class="j-zgoda-q" id=${`${id}-q`}>${zdanie}</p>
    ${dane && html`<div id=${`${id}-d`}><${DanePlatnosci} d=${dane}/></div>`}
    ${wazna && z.co && html`<p class="j-zgoda-p">${z.co}</p>`}
    ${z.polecenie && html`<pre class="j-zgoda-pol" id=${dane ? undefined : `${id}-d`}><code>${z.polecenie}</code></pre>`}
    <div class="j-zgoda-b">
      ${widoczne.map((w, i) => html`<${Przycisk} key=${w} maly rodzaj=${w === "deny" ? "cichy" : i === 0 ? "mocny" : "zwykly"}
        disabled=${!!wysylam} onClick=${() => odpowiedz(w)}>${wysylam === w ? html`<${Spinner}/>` : null}${T(`zgoda.w_${w}`)}</${Przycisk}>`)}
      ${ukryte.length > 0 && html`<${Przycisk} maly rodzaj="cichy" ikona="more" aria-haspopup="menu" disabled=${!!wysylam}
        onClick=${(e) => setWiecej(e.currentTarget)}>${T("zgoda.wiecej")}</${Przycisk}>`}
      <span class="j-rozpych"></span>
      ${szczegoly && html`<button type="button" class="j-link" aria-expanded=${String(szczegolyOtwarte)} aria-controls=${`${id}-p`}
        onClick=${() => setSzczegoly(!szczegolyOtwarte)}>${T("zgoda.dlaczego")}<${Ikona} n="down" r=${14}/></button>`}
    </div>
    ${szczegoly && html`<div class="j-zgoda-szcz" id=${`${id}-p`} hidden=${!szczegolyOtwarte}>
      ${z.co && !wazna && html`<p class="j-zgoda-p">${ryzyko}</p>`}<p class="j-zgoda-p">${z.opis}</p></div>`}
    ${wiecej && html`<${Menu} kotwica=${wiecej} etykieta=${T("zgoda.wiecej")} onZamknij=${() => setWiecej(null)}
      pozycje=${ukryte.map((w) => ({ id: w, tekst: T(`zgoda.w_${w}`), ikona: "check", akcja: () => odpowiedz(w) }))}/>`}
  </div>`;
}

// czas minął: polecenie się nie wykonało; „Poproś ponownie” wysyła prośbę do tego samego agenta (jedna wiadomość)
function ZgodaWygasla({ p, z, ctx }) {
  const [wyslano, setWyslano] = useState(false);
  const prosba = () => {
    setWyslano(true);
    akcje.wyslij({ watek: ctx.watek, tekst: T("zgoda.ponow_tekst"), koordynator: ctx.koordynator,
      adresaci: p.agent !== ctx.koordynator ? [p.agent] : null });
  };
  return html`<div class="j-zgoda is-wygasla" role="group" aria-label=${T("zgoda.minelo")}>
    <p class="j-zgoda-h"><${Ikona} n="alert" r=${14}/><span>${T("zgoda.minelo")}</span></p>
    ${z.opis && !isPL() && html`<p class="j-zgoda-p">${z.opis}</p>`}
    <div class="j-zgoda-b">${wyslano
      ? html`<span class="j-zgoda-odp"><${Ikona} n="check" r=${14}/>${T("zgoda.poproszono")}</span>`
      : html`<${Przycisk} maly rodzaj="mocny" ikona="repeat" onClick=${prosba}>${T("zgoda.ponow")}</${Przycisk}>`}</div>
  </div>`;
}

// ------------------------------------------------------------------------------------------------- błąd i stan
// szczegóły techniczne błędu (surowy komunikat Hermesa) zwinięte: właściciel widzi najpierw zdanie po polsku
const SzczegolyBledu = ({ tekst }) => (tekst ? html`<details class="j-blad-sz"><summary>${T("blad.szczegoly")}</summary>
  <p>${String(tekst).slice(0, 600)}</p></details>` : null);

function PrzyciskUruchomModel() {
  const [stan, setStan] = useState("");
  const [blad, setBlad] = useState("");
  const start = async () => {
    if (stan === "trwa") return;
    setStan("trwa"); setBlad("");
    try {
      await zadanie("POST", "/app/lokalne/uruchom", {});
      setStan("ok");
    } catch (e) {
      setBlad(e && e.tekst ? e.tekst() : String(e));
      setStan("blad");
    }
  };
  return html`<${Przycisk} maly rodzaj="mocny" disabled=${stan === "trwa"} onClick=${start}>
    ${stan === "trwa" ? T("blad.uruchamiam_model") : stan === "ok" ? T("blad.model_uruchomiony") : T("blad.uruchom_model")}</${Przycisk}>
    ${blad && html`<span class="j-blad-sz-n">${blad}</span>`}`;
}

function BladPrzebiegu({ p }) {
  const b = p.blad || {};
  const kl = Os.klasaBledu(b);
  const urwana = Os.urwanaTura(p);
  const ponow = !p.tlo && (!urwana || p.mozna_ponowic !== false);
  const tekst = urwana && !ponow ? T(`przebieg.${b.kod === "przerwana_restartem" ? "restart" : p.stan}_bez_ponowienia`)
    : (isPL() ? b.komunikat : b.komunikat_en || b.komunikat) || T(`przebieg.${p.stan}`);
  return html`<div class="j-blad-p" role="group" aria-label=${T("przebieg.blad")}>
    <p class="j-blad-t"><${Ikona} n="alert" r=${16}/><span>${tekst}</span></p>
    <${SzczegolyBledu} tekst=${b.szczegoly}/>
    ${(kl.sekcja || kl.uruchomModel || ponow) && html`<div class="j-blad-b">
      ${kl.uruchomModel && html`<${PrzyciskUruchomModel}/>`}
      ${kl.sekcja && html`<${Przycisk} maly onClick=${() => Trasa.idz({ widok: "ustawienia", sekcja: kl.sekcja, ...(kl.pod ? { pod: kl.pod } : {}) })}>
        ${T(kl.pod === "klucze" ? "blad.otworz_klucze" : kl.pod === "modele" ? "blad.otworz_modele" : "blad.otworz_model")}</${Przycisk}>`}
      ${ponow && html`<${Przycisk} maly rodzaj=${kl.uruchomModel ? "zwykly" : "mocny"} ikona="repeat" onClick=${() => akcje.ponow(p.id)}>${T("przebieg.ponow")}</${Przycisk}>`}
    </div>`}</div>`;
}

const POWODY_KOLEJKI = new Set(["zajety_agent", "tura", "limit", "wstrzymane", "misja", "start", "brama"]);

// przyciski kolejki panelu: Wyślij teraz (wstrzymane, misja), Wyślij teraz do trwającej pracy, Anuluj
function PrzyciskiKolejki({ p }) {
  return html`${(p.powod === "wstrzymane" || p.powod === "misja") && html`<button type="button" class="j-link"
      onClick=${() => akcje.wyslijTeraz(p.id)}>${T("kolejka.wyslij_teraz")}</button>`}
    ${(p.zrodlo || "wlasciciel") === "wlasciciel" && p.powod !== "misja" && html`<button type="button" class="j-link"
      onClick=${() => akcje.doPracy(p.id)}>${T("kolejka.do_pracy")}</button>`}
    <button type="button" class="j-link" onClick=${() => akcje.anuluj(p.id)}>${T("kolejka.anuluj")}</button>`;
}

// trwająca praca tego agenta, za którą czeka wiadomość (Os.pracaPrzed): jej ostatni krok i czas od startu tury
// (30.11 właściciel: wiadomość stała „w kolejce”, a nie było widać, co agent robi i jak długo)
function ZaPraca({ p }) {
  const q = useSklep((s) => Os.pracaPrzed(s.przebiegi, p), plytko);
  const teraz = useTeraz(1000, !!q);
  if (!q) return null;
  return html`<span class="j-msg-za" data-za=${q.id}>${T("kolejka.za_praca")}${q.krok
    ? html`: <b>${czasownik(q.krok)}</b>` : ""} · <span class="j-zywo-c">${T("zywo.czas_tury", { czas: Czas.trwanie(teraz - q.od) })}</span></span>`;
}

// wiadomość właściciela czeka (Os.czekaWiadomosc): kolejka panelu (powód i przyciski), skrzynka sesji omp za trwającą
// turą albo terminalem, cudza tura Hermesa. Zamiast osobnego pustego dymka agenta przy każdej czekającej wiadomości
// (28.11, Kernel: trzy „Kernel ▪▪▪” przeplecione z wiadomościami); pracę agenta pokazuje jeden dymek na dole wątku,
// a linia mówi, za jaką pracą wiadomość czeka (ZaPraca).
function LiniaKolejki({ p }) {
  const kolejka = p.stan === "kolejka";
  const tekst = kolejka ? T(`kolejka.${POWODY_KOLEJKI.has(p.powod) ? p.powod : "inne"}`)
    : p.stan === "czeka_na_ture" ? T(p.powod === "streszczanie" ? "przebieg.streszczanie" : "przebieg.czeka_na_ture") : T(p.powod === "terminal" ? "zywo.terminal" : "zywo.kolejka");
  return html`<p class="j-msg-stan is-kolejka" data-stan=${p.stan}><span class="j-kropka"></span><span>${tekst}</span>
    <${ZaPraca} p=${p}/>
    ${kolejka && html`<${PrzyciskiKolejki} p=${p}/>`}</p>`;
}

// tura sesji omp bez wiadomości z panelu (`tlo`, przebiegi.Rejestr.tura_omp): zdanie, czemu agent pracuje, i czas od
// startu tury (30.11 właściciel: nagłówek mówił „pracuje”, a w rozmowie nie było kroków ani czasu)
const opisTla = (p) => T(p.tlo.sama ? "zywo.sama" : "zywo.obca");
function LiniaTla({ p, trwa }) {
  const teraz = useTeraz(1000, trwa);
  const od = p.przyjety_at || p.utworzony_at;
  return html`<p class="j-msg-tlo"><span>${opisTla(p)}</span>
    ${trwa && od ? html`<span class="j-zywo-c">${Czas.trwanie(Math.max(0, teraz - od))}</span>` : null}</p>`;
}

// linia stanu pod dymkiem. Trwającą pracę (stan, czas, Zatrzymaj) pokazuje raz pasek nad kompozytorem, a w dymku
// widać kropki pisania i tekst; tu zostaje tylko to, czego pasek nie mówi: powód kolejki z jej przyciskami (przebieg
// w kolejce z treścią; bez treści linia stoi pod wiadomością właściciela), „trwa dłużej niż zwykle” i „Zatrzymane ·
// Ponów” po Stopie.
function MetaPrzebiegu({ p }) {
  const trwa = !Os.KONCOWE.has(p.stan);
  const kolejka = p.stan === "kolejka";
  if (p.stan !== "zatrzymane" && !kolejka && !(trwa && p.dlugo)) return null;
  const tekst = kolejka ? T(`kolejka.${POWODY_KOLEJKI.has(p.powod) ? p.powod : "inne"}`)
    : p.stan === "zatrzymane" ? T("przebieg.zatrzymane") : T("przebieg.dlugo");
  return html`<p class="j-msg-meta" data-stan=${p.stan}>${kolejka ? html`<span class="j-kropka"></span>` : null}<span>${tekst}</span>
    ${kolejka && html`<${PrzyciskiKolejki} p=${p}/>`}
    ${p.stan === "zatrzymane" && p.mozna_ponowic !== false && !p.tlo && html`<button type="button" class="j-link" onClick=${() => akcje.ponow(p.id)}>${T("przebieg.ponow")}</button>`}
  </p>`;
}

const Pisze = () => html`<p class="j-pisze" aria-hidden="true"><i></i><i></i><i></i></p>`;

// Postęp czytania promptu lokalnego modelu (z tego samego GET /reactor co REACTOR): gdy kolumna REACTOR jest widoczna,
// korzysta z jej świeżego odczytu ze sklepu bez drugiego pytania; na węższym oknie (<= 1100 px) albo gdy REACTOR jest
// schowany, odpytuje /reactor co 0,8 s tylko dopóki tura czeka na pierwsze słowo.
function usePostepLokalny(aktywny) {
  const reaktor = useSklep((s) => s.reaktor);
  useEffect(() => {
    if (!aktywny || !api.reaktor) return undefined;
    let zyje = true, wLocie = false;
    const odpytaj = async () => {
      if (!zyje || wLocie || document.visibilityState !== "visible") return;
      const r = sklep.stan().reaktor;
      if (r && Date.now() - r.ts < 1400) return;
      wLocie = true;
      try {
        const x = await api.reaktor();
        if (zyje) sklep.ustaw({ reaktor: { ts: Date.now(), ok: !!(x && x.ok), llm: (x && x.ok && x.llm) || null } });
      } catch (_) { /* cicho: zwykłe kropki pisania zostają */ } finally { wLocie = false; }
    };
    odpytaj();
    const id = setInterval(odpytaj, 800);
    return () => { zyje = false; clearInterval(id); };
  }, [aktywny]);
  if (!aktywny || !reaktor || !reaktor.ok || Date.now() - reaktor.ts > 5000) return null;
  return Os.postepCzytania(reaktor.llm);
}

// żywy dymek przebiegu: tekst z delt (po przeładowaniu z tekst_dotad migawki), kroki, zgoda, błąd, stan. Układ jak
// wiadomość na osi po końcu tury (Os.podzialDymka: tekst sprzed narzędzi to komentarze w krokach, w treści tekst po
// ostatnim narzędziu; akcje od początku), więc zamiana dymka na odpowiedź z osi niczego nie przesuwa. Odcinek
// (`odcinek`, Os.widok: tura z dopiskami właściciela albo z wiadomością oddaną w trakcie tury) pokazuje swój kawałek
// tekstu i kroków; wcześniejsze odcinki stoją nad dopiskami jak zwykła wiadomość, stan, zgoda i akcje ma tylko
// ostatni, a ostatni po wiadomości oddanej (`oddane`) zaczyna się za jej tekstem (Os.zaOddaniem). Oś daje szkielet
// przebiegu (Os.szkielety), a dymek czyta przebieg ze sklepu po id: delta rysuje tylko dymek, nie cały wątek; dzieli
// tylko tekst do ostatniej granicy (komentarze w krokach), a Markdown parsuje ogon (TrescMd). Czerwony sygnał pracy
// (`is-zywy`) tylko w trakcie tury: skończony dymek wygląda jak odpowiedź (28.11 „odpowiedź na czerwono”: dymek
// skończonej tury Operatora stał do przeładowania, bo `?po=` osi nie przynosił jej odpowiedzi).
function ZywyDymek({ p: szkielet, ctx, odcinek = null }) {
  // Skończony szkielet ma pełną treść oraz aktualne prawo do ponowienia z osi.
  const p = useSklep((s) => szkielet.mozna_ponowic === false ? szkielet : s.przebiegi[szkielet.id]) || szkielet;
  const ostatni = !odcinek || odcinek.ostatni;
  const trwa = ostatni && !Os.KONCOWE.has(p.stan);
  const odTs = odcinek && ostatni ? odcinek.odTs : null;
  const od = !odcinek ? 0 : ostatni && odcinek.oddane ? Os.zaOddaniem(p.granice, odTs, odcinek.od || 0, (p.tekst || "").length)
    : odcinek.od || 0;
  const tekstP = odcinek && !ostatni ? odcinek.tekst : (p.tekst || "").slice(od);
  const krokiCale = p.kroki || [];
  const krokiP = useMemo(() => (odcinek && !ostatni ? odcinek.kroki
    : odTs != null ? krokiCale.filter((k) => (k.ts || 0) >= odTs) : krokiCale), [odcinek, ostatni, odTs, krokiCale]);
  const g = Os.ostatniaGranica(p.granice, od, tekstP.length), przed = tekstP.slice(0, g);
  // odcinek zaczęty dopiskiem właściciela: pierwszy tekst to odpowiedź na niego (po wiadomości oddanej zwykły komentarz).
  // Sesja omp ma ją już na osi jako osobną wiadomość; u agentów Hermesa stoi tylko w dymku
  const poDopisku = !!(odcinek && odcinek.odTs != null && !odcinek.oddane);
  const naOsi = poDopisku && String(p.agent).startsWith("s:");
  const podzial = useMemo(() => (g ? Os.podzialDymka(przed, krokiP, p.granice, od, naOsi) : { kroki: krokiP, oddane: [] }),
    [g, przed, krokiP, p.granice, od, naOsi]);
  const tekst = tekstP.slice(g);
  const kroki = podzial.kroki;
  const z = p.zgoda;
  const zgoda = ostatni && p.stan === "czeka_na_zgode" && z && !z.wygasla;
  const wygasla = ostatni && !zgoda && (p.zgoda_wygasla || (z && z.wygasla ? z : null));
  const blad = ostatni && (p.stan === "blad" || p.stan === "przerwane" || p.stan === "zgubione");
  const start = p.przyjety_at || p.utworzony_at;
  // godzina w nagłówku: odcinka po dopisku godzina dopisku, po wiadomości oddanej jej godzina, inaczej start tury;
  // wiadomości oddane w trakcie pracy (`podzial.oddane`) stoją na osi rozmowy jako osobne wiadomości ze swoją godziną,
  // więc dymek ich nie powtarza
  const godzina = (odcinek && odcinek.odTs) || start;
  const bezposrednio = p.agent !== ctx.koordynator && (p.zrodlo || "wlasciciel") === "wlasciciel";
  const tresc = bezZnacznika(tekst.trim() ? tekst : "", p.agent);
  const trescRef = useRef(tresc);
  trescRef.current = tresc;
  const kopia = useCallback(() => trescRef.current, []);
  const lokalny = useSklep((s) => Boolean(
    (ctx.watek && s.lokalne && s.lokalne[ctx.watek])
    || (s.gotowosc && s.gotowosc.model && s.gotowosc.model.dostawca === "local-ai")
  ));
  const czekaNaSlowo = trwa && !tresc && !zgoda && p.stan !== "kolejka" && !Os.trwaMysl(kroki);
  const postepCzytania = usePostepLokalny(czekaNaSlowo && lokalny) || (czekaNaSlowo && !lokalny ? Os.czytaRozmowe(p.postep) : null);
  const oczekiwanie = czekaNaSlowo && poDopisku && Os.odpowiedzNaDopisek(p);
  return html`<article class=${cx("j-msg j-msg-ag", trwa && "is-zywy")} data-przebieg=${ostatni ? p.id : undefined} data-agent=${p.agent} aria-busy=${String(trwa)}>
    <h3 class="j-sr">${nazwaTury(p.agent, p.czat)}, ${Czas.godzina(godzina)}</h3>
    <${NaglowekAgenta} agent=${p.agent} ts=${godzina} bezposrednio=${bezposrednio} czat=${p.czat}/>
    ${ostatni && p.tlo && html`<${LiniaTla} p=${p} trwa=${trwa}/>`}
    ${kroki.length > 0 && html`<${PracaTury} kroki=${kroki} szczegoly=${ctx.szczegoly} zywe=${trwa} watek=${ctx.watek} agent=${p.agent}/>`}
    ${tresc && Os.pierwszyTekst(kroki) && html`<time class="j-msg-wt">${Czas.godzina(kroki[kroki.length - 1].ts)}</time>`}
    ${tresc ? html`<${TrescMd} tekst=${tresc} zywy=${trwa} klasa="j-msg-t"/>`
      : oczekiwanie ? html`<p class="j-msg-meta" role="status">${oczekiwanie}</p>`
      : czekaNaSlowo ? html`<div class="j-pisze-wrap"><${Pisze}/>${postepCzytania && html`<p class="j-msg-meta j-czyta">${postepCzytania}</p>`}</div>` : null}
    ${ostatni && p.zgoda_odp && (wGrupie(p) || (!zgoda && !wygasla)) && html`<${ZgodaOdpowiedzi} lista=${p.zgoda_odp}/>`}
    ${zgoda && Os.prosby(z).map((x) => html`<${Zgoda} key=${x.request_id} p=${p} z=${x}/>`)}
    ${wygasla && html`<${ZgodaWygasla} p=${p} z=${wygasla} ctx=${ctx}/>`}
    ${blad && html`<${BladPrzebiegu} p=${p}/>`}
    ${ostatni && html`<${MetaPrzebiegu} p=${p}/>`}
    ${ostatni && html`<${AkcjeWiadomosci} tekst=${tresc ? kopia : ""} agent=${ctx.rozmowca ? null : p.agent} watek=${ctx.watek} koordynator=${ctx.koordynator}/>`}
  </article>`;
}

// ------------------------------------------------------------------------------------------------- systemowe
const krotkoTokeny = (n) => (n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : `${Math.round(n / 1e3)}k`);

function PozycjaSystemowa({ x }) {
  let tekst = x.tekst || T("os.zdarzenie"), ikona = null;
  const dane = (x.wpis && x.wpis.dane) || {};
  if (dane.typ === "koniec_pracy") return html`<${KoniecPracyOmp} x=${x}/>`;
  if (x.rodzaj === "luka") { tekst = T("os.luka"); ikona = "alert"; }
  else if (x.rodzaj === "kompresja") {
    const t = x.tokeny || {};
    tekst = t.przed && t.po ? T("os.kompresjaTokeny", { przed: krotkoTokeny(t.przed), po: krotkoTokeny(t.po) }) : T("os.kompresja");
    ikona = "repeat";
  }
  else if (x.rodzaj === "dopisano") { tekst = T("os.dopisano", { tekst: x.tekst || "" }); ikona = "plus"; }
  else if (x.rodzaj === "dostawa") { tekst = T("os.dostawa", { agent: nazwaAgenta(x.agent) }); ikona = "dl"; }
  else if (x.rodzaj === "przekazanie") {
    const k = x.karta || {};
    tekst = T("os.przekazanie", { tytul: k.tytul || x.tekst || "", agent: nazwaAgenta(k.agent || "") });
    ikona = "arrow";
  } else if (x.rodzaj === "budzenie") {
    const b = x.budzenie || {};
    tekst = T("os.budzenie", { tytul: b.tytul || "", stan: (isPL() ? b.status_pl : b.status_en) || b.status || "" });
    ikona = "repeat";
  } else if (dane.typ === "dolaczyl" && dane.agent) {
    tekst = T("os.dolaczyl", { agent: nazwaAgenta(dane.agent) });
  } else if (dane.typ === "tryb_zmiana") {
    tekst = (isPL() ? dane.powod : dane.powod_en || dane.powod) || tekst;
    ikona = "bolt";
  } else if (dane.typ === "tryb_flota") {
    tekst = (isPL() ? dane.komunikat : dane.komunikat_en || dane.komunikat) || tekst;
    ikona = "alert";
  }
  return html`<p class=${cx("j-msg-sys", `is-${x.rodzaj}`, dane.typ && `is-${dane.typ}`)}>${ikona && html`<${Ikona} n=${ikona} r=${14}/>`}<span>${tekst}</span></p>`;
}

// wiadomość z innego kanału albo spoza aplikacji (wiersz sesji agenta, którego nie wysłała aplikacja)
function WiadomoscObca({ x }) {
  return html`<article class="j-msg j-msg-ja is-obca">
    <h3 class="j-sr">${T("os.obca")}, ${Czas.godzina(x.ts)}</h3>
    <p class="j-msg-tag"><${Ikona} n="msg" r=${14}/><span>${T("os.obca")}</span></p>
    <div class="j-babel is-obca">${renderujInline(Md.linki(x.tekst))}</div></article>`;
}

function BladTury({ x }) {
  const b = x.blad || null;
  const urwana = Os.urwanaTura(x);
  const kl = b || urwana ? Os.klasaBledu(b) : { sekcja: "model", pod: null };
  const ponow = urwana && x.mozna_ponowic && x.przebieg_id;
  const tekst = b?.kod === "przerwana_restartem" && !ponow ? T("przebieg.restart_bez_ponowienia")
    : urwana && !b?.kod ? T(`przebieg.${x.stan}${ponow ? "" : "_bez_ponowienia"}`)
    : (b && (isPL() ? b.komunikat : b.komunikat_en || b.komunikat)) || T("os.blad_tury", { agent: nazwaAgenta(x.agent) });
  const szczegoly = (b && b.szczegoly) || x.tekst;
  return html`<div class="j-msg j-blad-tury" role="note"><p class="j-blad-t"><${Ikona} n="alert" r=${14}/>
    <span>${tekst}</span></p>
    <${SzczegolyBledu} tekst=${szczegoly}/>
    ${(kl.sekcja || kl.uruchomModel || ponow) && html`<div class="j-blad-b">
      ${kl.uruchomModel && html`<${PrzyciskUruchomModel}/>`}
      ${kl.sekcja && html`<${Przycisk} maly onClick=${() => Trasa.idz({ widok: "ustawienia", sekcja: kl.sekcja, ...(kl.pod ? { pod: kl.pod } : {}) })}>
        ${T(kl.pod === "klucze" ? "blad.otworz_klucze" : kl.pod === "modele" ? "blad.otworz_modele" : "blad.otworz_model")}</${Przycisk}>`}
      ${ponow && html`<${Przycisk} maly rodzaj="mocny" ikona="repeat" onClick=${() => akcje.ponow(x.przebieg_id)}>${T("przebieg.ponow")}</${Przycisk}>`}
    </div>`}</div>`;
}

// jedna pozycja osi (widok z Os.widok): rodzaj → komponent. React.memo: długa rozmowa nie renderuje się cała przy
// każdym zdarzeniu strumienia, tylko pozycje, których dane się zmieniły (Os.widok zachowuje obiekty bez zmian)
const ElementOsi = React.memo(function ElementOsiW({ x, ctx, ostatniaPrzebiegu, tak }) {
  const a = (x.rodzaj === "wlasciciel" || x.rodzaj === "obca") && !x.oczekuje && Os.automat(x.tekst);
  if (a) return html`<${WiadomoscAutomatu} x=${x} a=${a}/>`;
  switch (x.rodzaj) {
    case "wlasciciel": return html`<${WiadomoscWlasciciela} x=${x} k=${ctx.k} rozmowca=${ctx.rozmowca}/>`;
    case "agent": return html`<${WiadomoscAgenta} x=${x} ctx=${ctx} ostatniaPrzebiegu=${ostatniaPrzebiegu} tak=${tak}/>`;
    case "rutyna": return html`<${WiadomoscAgenta} x=${x} ctx=${ctx}/>`;
    case "zywy": return html`<${ZywyDymek} p=${x.przebieg} odcinek=${x.odcinek || null} ctx=${ctx}/>`;
    case "kroki": return html`<div class="j-msg-kroki"><${Kroki} kroki=${x.kroki || []} szczegoly=${ctx.szczegoly} watek=${ctx.watek}/></div>`;
    case "obca": return html`<${WiadomoscObca} x=${x}/>`;
    case "blad_tury": return html`<${BladTury} x=${x}/>`;
    case "przekazanie": return x.karta && x.karta.task_id ? html`<${KartaPracy} x=${x} ctx=${ctx}/>` : html`<${PozycjaSystemowa} x=${x}/>`;
    case "koniec": return html`<${KoniecPracy} x=${x} ctx=${ctx}/>`;
    case "system": return Komendy.zWpisu(x) ? html`<${WynikKomendy} x=${x} watek=${ctx.watek}/>` : html`<${PozycjaSystemowa} x=${x}/>`;
    default: return html`<${PozycjaSystemowa} x=${x}/>`;
  }
});
