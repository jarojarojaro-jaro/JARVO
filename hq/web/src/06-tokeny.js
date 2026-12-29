// Motyw aplikacji (docs/HQ.md „Aplikacja”): wybór jasny / ciemny / system; na korzeniu `data-motyw` ma zawsze wynik
// (jasny albo ciemny), a tokeny kolorów (--j-*, oba motywy, kontrast sprawdza tests/test_hq_front.py) są w style.css.
// Do tego widok na telefonie: iOS Safari nie zmniejsza strony pod klawiaturą, więc wysokość (--j-vh) i górę (--j-vtop)
// aplikacji liczymy z visualViewport (kompozytor zostaje nad klawiaturą, góra przy górze ekranu).

const Motyw = {
  WYBORY: ["ciemny", "jasny", "system"],   // TARS: ciemny pierwszy (domyślny), jasny = ten sam monolit w świetle dnia
  rozwiaz: (wybor, systemCiemny) => (wybor === "jasny" || wybor === "ciemny" ? wybor : systemCiemny ? "ciemny" : "jasny"),
};

function useMotyw(wybor) {
  const mq = useMemo(() => (window.matchMedia ? window.matchMedia("(prefers-color-scheme: dark)") : null), []);
  const ciemny = React.useSyncExternalStore((f) => {
    if (!mq) return () => {};
    mq.addEventListener("change", f);
    return () => mq.removeEventListener("change", f);
  }, () => !!(mq && mq.matches));
  return Motyw.rozwiaz(wybor, ciemny);
}

// Klawiatura ekranowa jest wysunięta, gdy pole do pisania ma fokus i widoczny obszar jest wyraźnie niższy od największego
// (iPhone nie zmienia innerHeight w każdym trybie, a po powrocie do aplikacji fokus zostaje w polu bez klawiatury).
// Mniej niż próg zabiera pasek przeglądarki albo pasek nad klawiaturą sprzętową.
const KLAWIATURA_PX = 120;
const klawiaturaWysunieta = ({ dotyk, fokus, wys, maks, okno }) => (dotyk && fokus && wys < maks - KLAWIATURA_PX) || okno - wys > KLAWIATURA_PX;
const POLE_PISANIA = "textarea, select, [contenteditable=''], [contenteditable='true'], input:not([type=checkbox]):not([type=radio]):not([type=button]):not([type=submit]):not([type=range]):not([type=file])";
// czy palec przewija coś wewnątrz aplikacji (lista rozmowy, długie pole, blok kodu w bok); inaczej ruch przesuwałby stronę
function przewijalnyPrzodek(cel, korzen) {
  for (let n = cel; n && n !== korzen && n.nodeType === 1; n = n.parentElement) {
    const s = getComputedStyle(n);
    if ((n.scrollHeight > n.clientHeight + 1 && /auto|scroll/.test(s.overflowY)) || (n.scrollWidth > n.clientWidth + 1 && /auto|scroll/.test(s.overflowX))) return true;
  }
  return false;
}

// zmienne na <html>, nie na korzeniu: korzeń aplikacji montuje się na nowo (ekran poznania, rozmowy), a wartości dziedziczy
function useWidokTelefonu() {
  useEffect(() => {
    const vv = window.visualViewport, el = document.documentElement;
    if (!vv) return undefined;
    const dotyk = window.matchMedia && window.matchMedia("(pointer: coarse)").matches;
    let ramka = 0, klawiatura = false, maks = { w: 0, h: 0 };
    const polePisania = () => { const a = document.activeElement; return !!(a && a.matches && a.matches(POLE_PISANIA) && !a.readOnly && !a.disabled); };
    // pole w ramce aplikacji agenta (66-aplikacje.js AplStrona) jest poza tym dokumentem: fokus ma ramka, a Chrome na
    // Androidzie zmniejsza też innerHeight, więc klawiaturę widać tylko po spadku wysokości względem największej
    const wRamce = () => { const a = document.activeElement; return !!(a && a.tagName === "IFRAME"); };
    // iPhone z klawiaturą przesuwa widoczny obszar (offsetTop > 0) nad przypiętą aplikacją: bez `--j-vtop` jej góra
    // zostawała nad ekranem, a widać było dół i pustkę (23.11 właściciel: „klikam pole i pokazuje blank ekran”)
    const licz = () => {
      cancelAnimationFrame(ramka);
      ramka = requestAnimationFrame(() => {
        if (maks.w !== innerWidth) maks = { w: innerWidth, h: 0 };
        const wys = vv.height * vv.scale;              // powiększenie palcami też zmniejsza vv.height
        maks.h = Math.max(maks.h, wys);
        el.style.setProperty("--j-vh", `${Math.round(vv.height)}px`);
        el.style.setProperty("--j-vtop", `${Math.max(0, Math.round(vv.offsetTop))}px`);
        // klawiatura wysunięta: bez paska rozmówców i bez bezpiecznego obszaru pod polem (martwy pas nad klawiaturą)
        klawiatura = klawiaturaWysunieta({ dotyk, fokus: polePisania() || wRamce(), wys, maks: maks.h, okno: window.innerHeight });
        el.toggleAttribute("data-klawiatura", klawiatura);
      });
    };
    // po schowaniu klawiatury iPhone potrafi zostawić stronę przewiniętą: wracamy na górę, gdy żadne pole nie ma fokusu
    const poWyjsciu = () => setTimeout(() => { if (!polePisania()) { window.scrollTo(0, 0); licz(); } }, 60);
    // wyjście z aplikacji chowa klawiaturę, a fokus zostaje w polu: po powrocie iPhone nie wysuwa jej przy pierwszym
    // stuknięciu (24.12 właściciel: „czasami trzeba klikać, żeby pisać”), więc pole oddaje fokus przy wyjściu
    const wTle = () => { if (dotyk && document.hidden && polePisania()) document.activeElement.blur(); };
    // przy klawiaturze ruch palca poza przewijaną listą przesuwał całą stronę (23.11: „dziwnie się scrolluje, jak się
    // jest klikniętym na pasku do pisania”): taki ruch blokujemy, lista rozmowy i pole przewijają się dalej same
    const ruch = (e) => {
      if (!klawiatura || !e.cancelable || e.touches.length !== 1) return;
      const korzen = document.querySelector("[data-jarvo-korzen]");
      if (!korzen || !korzen.contains(e.target) || !przewijalnyPrzodek(e.target, korzen)) e.preventDefault();
    };
    licz();
    vv.addEventListener("resize", licz);
    vv.addEventListener("scroll", licz);
    document.addEventListener("focusin", licz);
    document.addEventListener("focusout", poWyjsciu);
    document.addEventListener("visibilitychange", wTle);
    document.addEventListener("touchmove", ruch, { passive: false });
    return () => {
      cancelAnimationFrame(ramka);
      vv.removeEventListener("resize", licz); vv.removeEventListener("scroll", licz);
      document.removeEventListener("focusin", licz); document.removeEventListener("focusout", poWyjsciu);
      document.removeEventListener("visibilitychange", wTle);
      document.removeEventListener("touchmove", ruch);
    };
  }, []);
}

function useMedia(q) {
  const get = () => typeof window !== "undefined" && window.matchMedia && window.matchMedia(q).matches;
  const [m, setM] = useState(get);
  useEffect(() => {
    if (!window.matchMedia) return undefined;
    const mq = window.matchMedia(q);
    const on = () => setM(mq.matches);
    mq.addEventListener ? mq.addEventListener("change", on) : mq.addListener(on);
    return () => (mq.removeEventListener ? mq.removeEventListener("change", on) : mq.removeListener(on));
  }, [q]);
  return m;
}

// pasek boczny wysuwany (poniżej 1024 px, jak w style.css)
const useWaskiEkran = () => useMedia("(max-width: 1023.98px)");
// telefon (< 640 px, centrum §2.2): lista rozmówców jako pierwszy ekran, rozmowa z „←” i paskiem rozmówców na dole
const useTelefon = () => useMedia("(max-width: 639.98px)");

// ruch: „gładko” tylko, gdy system nie prosi o ograniczenie animacji
const Ruch = { zachowanie: () => (window.matchMedia && matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth") };
