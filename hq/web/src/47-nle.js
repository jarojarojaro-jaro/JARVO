// ------------------------------------------------------------------ edytor: przekazanie do programów montażowych
// Menu „Do programu montażowego” przy Eksportuj: POST /edit/nle (hq/plugin/eksport_nle.py) zapisuje plik obok filmu
// (napisy jako <film>.edytor.srt i .edytor.vtt: <film>.srt to plik napisy.py Wideografa) albo folder <film>-nle/;
// tu wybór formatu, pobranie plików, lista tego, co nie przechodzi 1:1, i rozdziały YouTube do skopiowania.
// Wzór: „Export, NLE handoff” Scarlet (MIT).

// [format, nazwa, dla kogo]; teksty jako pary [pl, en] (L przy rysowaniu)
const NLE_FORMATY = [
  ["fcpxml", ["FCPXML", "FCPXML"], ["DaVinci Resolve, Final Cut Pro", "DaVinci Resolve, Final Cut Pro"]],
  ["otio", ["OTIO", "OTIO"], ["DaVinci Resolve, Premiere Pro", "DaVinci Resolve, Premiere Pro"]],
  ["srt", ["Napisy SRT", "SRT captions"], ["Resolve, Premiere, YouTube; plik .edytor.srt", "Resolve, Premiere, YouTube; .edytor.srt file"]],
  ["vtt", ["Napisy WebVTT", "WebVTT captions"], ["strony i YouTube; plik .edytor.vtt", "web and YouTube; .edytor.vtt file"]],
  ["rozdzialy", ["Rozdziały YouTube", "YouTube chapters"], ["z transkrypcji, do opisu filmu", "from the transcript, for the description"]],
  ["folder", ["Folder przekazania", "Handoff folder"], ["wszystko naraz i notatka", "everything plus a note"]],
];

// Pliki do pobrania z odpowiedzi /edit/nle: plik formatu albo pliki folderu przekazania (`pliki` względem folderu).
function nlePliki(w) {
  if (!w || !w.path) return [];
  if (!Array.isArray(w.pliki)) return [w.path];
  const kat = String(w.path).replace(/\/+$/, "");
  return w.pliki.map((x) => `${kat}/${String(x).replace(/^\/+/, "")}`);
}

// Nazwa pliku z folderu przekazania dla człowieka: [pl, en].
function nleEtykieta(plik) {
  const n = String(plik).split("/").pop();
  if (n === "NOTATKA.txt") return ["Notatka: co nie przechodzi 1:1", "Note: what does not carry over"];
  if (n.endsWith(".rozdzialy.txt")) return ["Rozdziały YouTube", "YouTube chapters"];
  if (n.endsWith(".fcpxml")) return ["FCPXML (Resolve, Final Cut)", "FCPXML (Resolve, Final Cut)"];
  if (n.endsWith(".otio")) return ["OTIO (Resolve, Premiere)", "OTIO (Resolve, Premiere)"];
  if (n.endsWith(".srt")) return ["Napisy SRT", "SRT captions"];
  if (n.endsWith(".vtt")) return ["Napisy WebVTT", "WebVTT captions"];
  if (n.endsWith(".cube")) return [`LUT koloru ${n}`, `Colour LUT ${n}`];
  return [n, n];
}

// Komunikat po kodzie odpowiedzi (powód z serwera w `detail`): [pl, en].
function nleBlad(status, detail) {
  const d = String(detail || "").trim();
  if (status === 423) return ["Wideograf jeszcze pracuje nad tym filmem: przekazanie po zakończeniu zadania.",
    "The video agent is still working on this film: hand off after the task ends."];
  if (status === 404) return [`Nie ma filmu w katalogach floty${d ? ` (${d})` : ""}.`, `The film is not in the fleet folders${d ? ` (${d})` : ""}.`];
  if (status === 400) return [`Projekt nie przejdzie do programu montażowego: ${d || "błędne dane"}`,
    `The project cannot be handed off: ${d || "invalid data"}`];
  return [d || "Nie udało się przygotować plików.", d || "Could not prepare the files."];
}

function NleMenu({ path, project, onClose }) {
  const [kopie, setKopie] = useState(false);
  const [busy, setBusy] = useState(null);
  const [wynik, setWynik] = useState(null);
  const [blad, setBlad] = useState(null);
  const [skopiowane, setSkopiowane] = useState(false);
  async function zrob(format) {
    setBusy(format); setWynik(null); setBlad(null); setSkopiowane(false);
    const zKopiami = format === "folder" && kopie;
    try { setWynik({ ...(await api.editNle(path, project, format, zKopiami)), format, kopie: zKopiami }); }
    catch (e) { setBlad(L(...nleBlad(e.status, e.message))); }
    finally { setBusy(null); }
  }
  async function kopiuj() {
    try { await copyText(wynik.rozdzialy); setSkopiowane(true); } catch (e) { setBlad(e.message || String(e)); }
  }
  const pliki = nlePliki(wynik);
  return html`<div class="thq-ed-nle" role="dialog" aria-label=${L("Do programu montażowego", "To an editing app")}>
    <header class="thq-ed-pop-head"><strong>${ED_ICON.film}${L("Do programu montażowego", "To an editing app")}</strong>
      <button type="button" class="thq-ed-ico is-sm" onClick=${onClose} aria-label=${L("Zamknij", "Close")}>${ED_ICON.close}</button></header>
    <div class="thq-ed-nle-lista">${NLE_FORMATY.map(([id, nazwa, opis]) => html`<button type="button" key=${id} disabled=${!!busy}
      class=${cx("thq-ed-nle-f", busy === id && "is-busy")} onClick=${() => zrob(id)}>
      <strong>${L(...nazwa)}</strong><span>${busy === id ? L("Przygotowuję…", "Preparing…") : L(...opis)}</span></button>`)}</div>
    <label class="thq-ed-check"><input type="checkbox" checked=${kopie} onChange=${(e) => setKopie(e.target.checked)}/>
      ${L("Folder z kopiami mediów (media/)", "Folder with media copies (media/)")}</label>
    ${blad && html`<p class="thq-ed-bad" role="alert">${blad}</p>`}
    ${wynik && html`<div class="thq-ed-nle-wynik" role="status">
      <p class="thq-ed-subi">${ED_ICON.check}<span><strong>${L("Gotowe", "Done")}</strong> · ${Sciezki.nazwa(wynik.path)}</span></p>
      <p class="thq-ed-nle-sciezka">${wynik.path}</p>
      ${wynik.format !== "rozdzialy" && html`<div class="thq-ed-nle-pliki">${pliki.map((f) => html`<button type="button" key=${f} class="thq-ed-btn"
        onClick=${() => downloadFile(fileFromPath(f)).catch((e) => setBlad(e.message || String(e)))}>${L("Pobierz", "Download")} · ${L(...nleEtykieta(f))}</button>`)}</div>`}
      ${wynik.rozdzialy && html`<pre class="thq-ed-nle-roz">${wynik.rozdzialy}</pre>
        <div class="thq-ed-row"><button type="button" class="thq-ed-btn is-main" onClick=${kopiuj}>${skopiowane ? ED_ICON.check : ED_ICON.copy}
          ${skopiowane ? L("Skopiowano", "Copied") : L("Kopiuj rozdziały", "Copy chapters")}</button></div>`}
      ${wynik.ostrzezenie && html`<p class="thq-ed-nle-uwaga">${wynik.ostrzezenie}</p>`}
      ${["fcpxml", "otio", "folder"].includes(wynik.format) && html`<p class="thq-ed-note">${wynik.kopie
        ? L("Osie wskazują kopie w media/: folder przenosisz w całości.", "The timelines point to the copies in media/: move the folder as a whole.")
        : L("Osie wskazują media w ich katalogach na tym komputerze; na innym użyj Relink w programie.", "The timelines point to the media on this computer; elsewhere use Relink in the app.")}</p>`}
      ${(wynik.braki || []).length > 0 && html`<p class="thq-ed-nle-naglowek">${L("Nie przechodzi 1:1", "Does not carry over 1:1")}</p>
        <ul class="thq-ed-nle-braki">${wynik.braki.map((b, i) => html`<li key=${i}>${b}</li>`)}</ul>`}
    </div>`}
  </div>`;
}
