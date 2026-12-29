// Podagenci sesji omp (Operator, Kernel) na żywo (docs/HQ.md „Podagenci omp”; 28.11 właściciel: „musi się to
// wyświetlać w panelu, że jest ich 3 i pracują”). Serwer (hq/plugin/podagenci_omp.py) wysyła listę tylko przy zmianie:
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
const pracujacychPodagentow = (l) => l.filter((p) => p.stan === "pracuje" && p.rodzaj !== "program").length;
const nazwaPracyOmp = (p) => p.nazwa || L("Praca w tle", "Background job");
function metrykiPracyOmp(p) {
  const koszt = p.koszt == null ? "" : p.koszt > 0 && p.koszt < 0.01 ? "<$0.01" : `$${p.koszt.toFixed(2)}`;
  return [p.kroki && `${L("Kroki", "Steps")}: ${p.kroki}`, koszt].filter(Boolean).join(" · ");
}

// Wpis systemowy pozostaje po zniknięciu zakończonej pracy z paska.
function KoniecPracyOmp({ x }) {
  const p = x.wpis.dane;
  const stan = p.stan === "gotowe" ? L("gotowe", "done") : p.stan === "blad" ? L("błąd", "error") : L("przerwano", "interrupted");
  const opis = [nazwaPracyOmp(p), stan, p.kod != null && `${L("kod", "code")} ${p.kod}`,
    p.model, p.poziom, metrykiPracyOmp(p), p.od && p.koniec && Czas.trwanie(Math.max(0, p.koniec - p.od))].filter(Boolean).join(" · ");
  if (!p.wynik) return html`<p class="j-msg-sys"><span>${opis}</span></p>`;
  return html`<details class="j-msg"><summary class="j-msg-sys"><${Ikona} n="down" r=${14}/>
    <span>${opis} — ${p.wynik.slice(0, 120)}${p.wynik.length > 120 ? "…" : ""}</span></summary>
    <div class="j-msg-t" style=${{ whiteSpace: "pre-wrap", overflowWrap: "anywhere" }}>${p.wynik}</div></details>`;
}

if (typeof Strumien !== "undefined") {
  Strumien.naZdarzenie("rozmowca.podagenci", (d) => sklep.ustaw((s) => {
    const stare = (s.podagenci || {})[d.klucz];
    if (stare && stare.at > (d.at || 0)) return s;
    return { ...s, podagenci: { ...s.podagenci, [d.klucz]: { lista: d.podagenci || [], at: d.at || 0 } } };
  }));
}

function PasekPodagentow({ klucz }) {
  const lista = useSklep((s) => podagenciRozmowcy(s, klucz)).filter((p) => p.stan === "pracuje" || p.stan === "czeka");
  return lista.length ? html`<${Leniwy} pakiet="podagenci" nazwa="PasekPodagentowOmp" klucz=${klucz} lista=${lista}/>` : null;
}

function LicznikPodagentow({ klucz }) {
  const n = pracujacychPodagentow(useSklep((s) => podagenciRozmowcy(s, klucz)));
  return n ? html`<span class="j-po-licz"><${Ikona} n="users" r=${11}/>${n}</span>` : null;
}
