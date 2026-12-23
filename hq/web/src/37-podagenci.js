// Podagenci sesji omp (Operator, Kernel) i ich prace w tle na żywo (docs/HQ.md „Podagenci omp i prace w tle”; 28.11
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
const pracujacychPodagentow = (l) => l.filter((p) => p.stan === "pracuje").length;

if (typeof Strumien !== "undefined") {
  Strumien.naZdarzenie("rozmowca.podagenci", (d) => sklep.ustaw((s) => ({ ...s, podagenci: { ...s.podagenci,
    [d.klucz]: { lista: d.podagenci || [], at: d.at || 0 } } })));
}

function PasekPodagentow({ klucz, watek }) {
  const lista = trwajacePrace(useSklep((s) => podagenciRozmowcy(s, klucz)));
  return lista.length ? html`<${Leniwy} pakiet="podagenci" nazwa="PasekPodagentowOmp" klucz=${klucz} watek=${watek} lista=${lista}/>` : null;
}

function LicznikPodagentow({ klucz }) {
  const n = pracujacychPodagentow(useSklep((s) => podagenciRozmowcy(s, klucz)));
  return n ? html`<span class="j-po-licz"><${Ikona} n="users" r=${11}/>${n}</span>` : null;
}
