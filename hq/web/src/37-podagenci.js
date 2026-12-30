// Podagenci sesji omp (Operator, Kernel) i ich prace w tle na żywo (docs/HQ.md „Podagenci omp”; 28.11
// właściciel: „musi się to wyświetlać w panelu, że jest ich 3 i pracują”). Serwer wysyła listę tylko przy zmianie:
// zdarzenie `rozmowca.podagenci` {klucz, podagenci, at} i pola `podagenci`, `podagenci_at` rozmówcy w GET /app; z dwóch
// źródeł wygrywa nowsze (`at`). W rdzeniu tylko sklep, licznik przy rozmówcy (lewa kolumna, dok telefonu) i wejście
// paska nad kompozytorem; sam pasek z listą to pakiet „podagenci” (37-podagenci-pasek.js), wczytywany dopiero, gdy
// rozmówca ma podagentów.

const BEZ_PODAGENTOW = [];
function podagenciRozmowcy(s, klucz) {
  const z = (s.podagenci || {})[klucz], r = (s.rozmowcy || []).find((x) => x.klucz === klucz);
  const a = r && r.podagenci ? { lista: r.podagenci, at: r.podagenci_at || 0 } : null;
  const w = z && (!a || z.at >= a.at) ? z : a;
  return w && w.lista.length ? w.lista : BEZ_PODAGENTOW;
}
// pasek ma tylko prace, które trwają albo czekają na swoją godzinę; skończona znika od razu, jej ślad jest na Osi floty
const trwajacePrace = (l) => l.filter((p) => p.stan === "pracuje" || p.stan === "czeka");
// program (budowa, tunel, most, podgląd) to proces w tle, nie subagent: stoi osobno i nie liczy się do pracujących
const tylkoSubagenci = (l) => l.filter((p) => p.rodzaj !== "program" && p.stan !== "czeka");
// znak, że agent nie idzie naprzód: 15 minut bez kroku albo to samo polecenie w kółko (`powtarza`, serwer); gdy sam
// czeka na swoje prace w tle, mówi, od kiedy
const BEZ_KROKU_S = 900;
function zastojPodagenta(p, teraz) {
  if (p.stan !== "pracuje" || p.rodzaj === "program" || p.faza === "czeka") return "";
  if (p.powtarza) return T("kp.powtarza");
  const ile = p.krok_at ? teraz - p.krok_at : 0;
  return ile < BEZ_KROKU_S ? "" : T(p.narzedzie === "wait" ? "kp.czeka_od" : "kp.stoi", { ile: czasPracy(ile) });
}
const pracujacychPodagentow = (l) => tylkoSubagenci(l).filter((p) => p.stan === "pracuje").length;

const nazwaPracy = (p) => p.nazwa || L("Praca w tle", "Background job");

// krótka nazwa modelu w stopce, na liście subagentów i na Osi floty (26.11 właściciel: „skróty modeli”):
// „anthropic/claude-opus-5-5” → „Opus 5.5”, „deepseek/deepseek-v4.1-flash” → „DS 4.1 Flash”; pełna nazwa w dymku
const krotkiModel = (m) => String(m || "?").split("/").pop().replace(/^claude-/, "").replace(/^deepseek-v?/i, "DS ")
  .replace(/(\d)-(?=\d)/g, "$1.").replace(/-/g, " ").replace(/\b[a-z]/g, (c) => c.toUpperCase())
  .replace(/\b(Gpt|Glm|Ds)\b/g, (s) => s.toUpperCase());

if (typeof Strumien !== "undefined") {
  Strumien.naZdarzenie("hello", ({ prace }) => {
    if (!prace) return;
    sklep.ustaw((s) => {
      let nowe;
      for (const [klucz, wpis] of Object.entries(prace)) {
        if ((s.podagenci?.[klucz]?.at ?? -1) >= wpis.podagenci_at) continue;
        nowe ??= { ...s.podagenci };
        nowe[klucz] = { lista: wpis.podagenci, at: wpis.podagenci_at };
      }
      return nowe ? { ...s, podagenci: nowe } : s;
    });
  });
  Strumien.naZdarzenie("rozmowca.podagenci", (d) => sklep.ustaw((s) => {
    const stare = (s.podagenci || {})[d.klucz];
    if (stare && stare.at > (d.at || 0)) return s;
    return { ...s, podagenci: { ...s.podagenci, [d.klucz]: { lista: d.podagenci || [], at: d.at || 0 } } };
  }));
}

// Koniec agenta na osi (serwer: podagenci_omp.py, wpis systemowy `dane.typ` „koniec_pracy”; 24.12 właściciel: „subagent
// kończy robić, powinno być od razu info”): nazwa, stan, czas pracy, pierwsze zdania wyniku i linki, a po stuknięciu
// cały wynik.
Object.assign(SLOWNIK.pl, {
  "kp.gotowe": "skończył", "kp.blad": "padł", "kp.przerwany": "zatrzymany", "kp.koniec": "wynik niepotwierdzony", "kp.kod": "kod {n}",
  "kp.stoi": "stoi od {ile}", "kp.czeka_od": "czeka od {ile}", "kp.powtarza": "powtarza to samo",
  "kp.powiadom": { one: "{n} praca skończona", few: "{n} prace skończone", many: "{n} prac skończonych", other: "{n} pracy skończonej" },
});
Object.assign(SLOWNIK.en, {
  "kp.gotowe": "finished", "kp.blad": "failed", "kp.przerwany": "stopped", "kp.koniec": "result unconfirmed", "kp.kod": "code {n}",
  "kp.stoi": "stuck for {ile}", "kp.czeka_od": "waiting for {ile}", "kp.powtarza": "repeating the same step",
  "kp.powiadom": { one: "{n} job ended", other: "{n} jobs ended" },
});
const IKONY_KONCA = { gotowe: "check", blad: "alert", przerwany: "stop", koniec: "alert" };
// „1 h 32 min”: obok godziny wpisu zapis z dwukropkiem wyglądałby jak druga godzina
function czasPracy(s) {
  const min = Math.floor(s / 60), h = Math.floor(min / 60);
  return h ? `${h} h ${min % 60} min` : min ? `${min} min` : `${Math.max(1, Math.round(s))} s`;
}
const opisKonca = (d) => [T(`kp.${d.stan}`), d.od && d.koniec > d.od && czasPracy(d.koniec - d.od)].filter(Boolean).join(" · ");
// podpis linku: strona i ostatni człon adresu („github.com/…/118”), całość w `title`
function podpisLinku(adres) {
  const [host, ...sciezka] = adres.replace(/^https?:\/\/(www\.)?/, "").split(/[?#]/)[0].split("/").filter(Boolean);
  return sciezka.length ? `${host}/${sciezka.length > 1 ? "…/" : ""}${sciezka[sciezka.length - 1]}` : host;
}

function KoniecPracyOmp({ x }) {
  const d = x.wpis.dane, stan = d.stan;
  const [otwarte, setOtwarte] = useState(false);
  const model = d.model ? [krotkiModel(d.model), d.poziom].filter(Boolean).join(" · ") : "";
  const opis = [d.opis, model, d.kroki > 0 && T("os.kroki", { n: d.kroki }), d.zuzycie && d.zuzycie.koszt >= 0.01 && `$${d.zuzycie.koszt.toFixed(2)}`,
    d.kod && T("kp.kod", { n: d.kod })].filter(Boolean).join(" · ");
  const linki = d.linki || [], maWynik = !!(d.wynik || "").trim(), skrot = d.skrot || d.opis;
  return html`<section class=${cx("j-kp", `is-${stan}`, otwarte && "is-otwarte")} data-koniec-pracy=${stan}>
    <button type="button" class="j-kp-g" disabled=${!maWynik} aria-expanded=${maWynik ? String(otwarte) : undefined} onClick=${() => setOtwarte(!otwarte)}>
      <${Ikona} n=${IKONY_KONCA[stan]} r=${14} klasa="j-kp-i"/>
      <b class="j-kp-n">${d.nazwa}</b>
      <span class="j-kp-st">${opisKonca(d)}</span>
      <time title=${czasPelny(x.ts)}>${Czas.godzina(x.ts)}</time>
      ${maWynik && html`<${Ikona} n="down" r=${14} klasa="j-kp-s"/>`}
      ${!otwarte && skrot && html`<span class="j-kp-t">${skrot}</span>`}
    </button>
    ${linki.length > 0 && html`<p class="j-kp-l">${linki.map((l) => html`<a key=${l} href=${l} target="_blank" rel="noopener noreferrer" title=${l}>${podpisLinku(l)}</a>`)}</p>`}
    ${otwarte && html`<div class="j-kp-w">${opis && html`<p class="j-kp-o">${opis}</p>`}<${TrescMd} tekst=${d.wynik} klasa="j-msg-t"/></div>`}
  </section>`;
}

// Końce z 30 s to jedno powiadomienie: następne podmienia poprzednie (ten sam `tag` nie dzwoni drugi raz).
const OKNO_KONCOW_S = 30;
function zbierzKonce(okno, d, teraz) {
  const stare = okno && teraz - okno.od < OKNO_KONCOW_S ? okno : { od: teraz, konce: [] };
  return { od: stare.od, konce: stare.konce.concat([d]) };
}
function trescKoncow({ konce }) {
  const jeden = (d) => `${d.nazwa}: ${T(`kp.${d.stan}`)}`;
  if (konce.length === 1) return [jeden(konce[0]), konce[0].skrot].filter(Boolean).join(". ");
  return `${T("kp.powiadom", { n: konce.length })}: ${konce.map((d) => (d.stan === "gotowe" ? d.nazwa : jeden(d))).join(", ")}`;
}

// Sesja omp ma czekać w gotowości, zanim właściciel naciśnie „Wyślij”: serwer budzi ją po otwarciu rozmowy, a potem
// najwyżej raz na minutę, gdy właściciel pisze (start dużej sesji trwa kilkanaście sekund).
const BUDZ_CO_MS = 60000;
function useObudzSesje(watek) {
  useEffect(() => {
    if (!watek) return undefined;
    let kiedy = 0;
    const obudz = () => {
      if (Date.now() - kiedy < BUDZ_CO_MS) return;
      kiedy = Date.now();
      api.rozmowy.obudz(watek).catch(() => {});          // bez tego wiadomość i tak pójdzie, najwyżej wolniej
    };
    const pisze = (e) => { if (e.target && e.target.matches && e.target.matches(".j-dok textarea")) obudz(); };
    obudz();
    document.addEventListener("input", pisze);
    return () => document.removeEventListener("input", pisze);
  }, [watek]);
}

function PasekPodagentow({ klucz, watek }) {
  useObudzSesje(klucz.startsWith("s:") ? watek : null);
  const lista = trwajacePrace(useSklep((s) => podagenciRozmowcy(s, klucz)));
  return lista.length ? html`<${Leniwy} pakiet="podagenci" nazwa="PasekPodagentowOmp" klucz=${klucz} watek=${watek} lista=${lista}/>` : null;
}

function LicznikPodagentow({ klucz }) {
  const n = pracujacychPodagentow(useSklep((s) => podagenciRozmowcy(s, klucz)));
  return n ? html`<span class="j-po-licz"><${Ikona} n="users" r=${11}/>${n}</span>` : null;
}
