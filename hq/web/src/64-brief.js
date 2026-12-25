// Poranny brief (docs/HQ.md „Poranny brief”): te same karty co na liście, po jednym agencie na ekran, na końcu główny
// brief Jarva. Skład i miejsce trzyma serwer (raporty/redaktor/brief.rs), więc przerwany brief wraca w to samo miejsce
// na każdym urządzeniu. Obraz powitania (hq/web/postac/gazeta.png) wpisuje hq/web/postac/gazeta.py.
const JARVO_GAZETA = { w: 60, h: 117, obraz: "data:image/webp;base64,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" };

Object.assign(SLOWNIK.pl, {
  "brief.pytanie": "Gotowy na poranny brief?", "brief.start": "Zaczynamy", "brief.lista": "Pokaż jako listę", "brief.wroc": "Dokończ poranny brief",
  "brief.jeszcze_raz": "Zobacz brief jeszcze raz", "brief.dalej": "Dalej", "brief.wstecz": "Wstecz", "brief.koniec": "Gotowe", "brief.ekran": "Ekran {n} z {z}",
  "brief.agenci": { one: "{n} agent", few: "{n} agentów", many: "{n} agentów", other: "{n} agenta" },
  "brief.pytania": { one: "{n} pytanie", few: "{n} pytania", many: "{n} pytań", other: "{n} pytania" }, "brief.bez_pytan": "bez pytań",
  "brief.minuty": { one: "ok. {n} minuta", few: "ok. {n} minuty", many: "ok. {n} minut", other: "ok. {n} minuty" },
  "brief.sami": { one: "Agenci sami rozstrzygnęli {n} pytanie według Twoich zasad.", few: "Agenci sami rozstrzygnęli {n} pytania według Twoich zasad.", many: "Agenci sami rozstrzygnęli {n} pytań według Twoich zasad.", other: "Agenci sami rozstrzygnęli {n} pytania według Twoich zasad." },
  "brief.pilne": "Najbliższy termin bez odpowiedzi: {co} ({kiedy})", "brief.glowny": "Główny brief", "brief.plan": "Co teraz zrobią agenci", "brief.cisi": "Nic ważnego nie mieli: {kto}.", "brief.brakuje": "Nie ma jeszcze raportu od: {kto}.",
  "brief.bez_glownego": "Główny brief Jarva jeszcze nie przyszedł. Znajdziesz go później w Historii.",
  "brief.niepewne": "Nie wiem, czy to ważne", "brief.to_wszystko": "To wszystko na dziś", "brief.odp": "Odpowiedziałeś na {n} z {z} pytań.", "brief.reszta": "Reszta czeka na liście.", "brief.na_rano": { one: "{n} sprawa czeka na jutrzejszy brief.", few: "{n} sprawy czekają na jutrzejszy brief.", many: "{n} spraw czeka na jutrzejszy brief.", other: "{n} sprawy czeka na jutrzejszy brief." },
});
Object.assign(SLOWNIK.en, {
  "brief.pytanie": "Ready for your morning brief?", "brief.start": "Let’s go", "brief.lista": "Show as a list", "brief.wroc": "Finish the morning brief",
  "brief.jeszcze_raz": "See the brief again", "brief.dalej": "Next", "brief.wstecz": "Back", "brief.koniec": "Done", "brief.ekran": "Screen {n} of {z}",
  "brief.agenci": { one: "{n} agent", other: "{n} agents" }, "brief.pytania": { one: "{n} question", other: "{n} questions" }, "brief.bez_pytan": "no questions",
  "brief.minuty": { one: "about {n} minute", other: "about {n} minutes" },
  "brief.sami": { one: "Agents settled {n} question themselves, by your rules.", other: "Agents settled {n} questions themselves, by your rules." },
  "brief.pilne": "Nearest deadline without an answer: {co} ({kiedy})", "brief.glowny": "The main brief", "brief.plan": "What your agents do next", "brief.cisi": "Nothing important from: {kto}.", "brief.brakuje": "No report yet from: {kto}.",
  "brief.bez_glownego": "Jarvo’s main brief has not arrived yet. You will find it in History later.",
  "brief.niepewne": "Not sure if this matters", "brief.to_wszystko": "That’s all for today", "brief.odp": "You answered {n} of {z} questions.", "brief.reszta": "The rest is waiting on the list.", "brief.na_rano": { one: "{n} item is waiting for tomorrow’s brief.", other: "{n} items are waiting for tomorrow’s brief." },
});

const imieAgenta = (p) => { const r = sklep.stan().rozmowcy.find((x) => x.cel === p); return r ? nazwaRozmowcy(r) : nazwaRaportu(p); };
const kartyBriefu = (d) => new Map(["zalatwione", "odlozone", "dawno", "wierzch", "w_toku"].flatMap((g) => (d[g] || []).map((k) => [k.id, { k, g }])));
// pytania karty, na które właściciel jeszcze nie odpowiedział; odpowiedź w drodze (5 s na „Cofnij”) już się liczy
const otwarteBriefu = ({ k, g }) => (g !== "wierzch" && g !== "dawno" ? [] : razemAkt(k.pytania.map((p, i) => [p, i]).filter(([p]) => zyjePytanie(p)))
  .filter((nry) => !k.pytania[nry[0]].odp && !Odpowiedzi.daj(k, nry)));
// ekrany z kartami, które jeszcze istnieją, a na końcu główny brief
const ekranyBriefu = (d) => {
  const karty = kartyBriefu(d);
  return [...d.brief.ekrany.map((e) => ({ ...e, karty: e.karty.map((id) => karty.get(id)).filter(Boolean) })), { glowny: true, karty: [] }];
};
function zdanieBriefu(d) {
  const agenci = ekranyBriefu(d).slice(0, -1), pyt = agenci.reduce((n, e) => n + e.karty.reduce((m, x) => m + otwarteBriefu(x).length, 0), 0);
  const min = Math.max(1, Math.round((agenci.length * 15 + pyt * 12 + 20) / 60));
  return `${[T("brief.agenci", { n: agenci.length }), pyt ? T("brief.pytania", { n: pyt }) : T("brief.bez_pytan"), T("brief.minuty", { n: min })].join(", ")}.`;
}
// odpowiedzi z kart briefu; `potem` to krok agenta po zgodzie (albo po podanych danych), przy „Nie” i własnych słowach go nie ma
const odpowiedziBriefu = (d) => ekranyBriefu(d).flatMap((e) => e.karty.flatMap(({ k }) => razemAkt(k.pytania.map((p, i) => [p, i])).map((nry) => {
  const p = k.pytania[nry[0]], w = Odpowiedzi.daj(k, nry), odp = w ? w.odp : p.odp;
  return odp && { pyt: nry.map((i) => jezykAkt(k.pytania[i])).join(" "), odp: slowoAkt(p, odp), potem: (odp === "tak" || (p.powod === "dane" && odp !== "nie")) && p.po_tak ? jezykAkt(p.po_tak) : null };
}).filter(Boolean)));
const dniaBrief = { lista: null };      // dzień, w którym wolał zwykłą listę (do zamknięcia karty przeglądarki)

function PowitanieBriefu({ d, onStart, onLista }) {
  const brak = d.brief.brakuje;
  return html`<div class="j-brief-witaj">
    <img class="j-brief-jarvo" src=${JARVO_GAZETA.obraz} width=${JARVO_GAZETA.w} height=${JARVO_GAZETA.h} alt=""/>
    <h2>${T("brief.pytanie")}</h2>
    <p>${zdanieBriefu(d)}${brak.length > 0 && ` ${T("brief.brakuje", { kto: brak.map(imieAgenta).join(", ") })}`}</p>
    <button type="button" class="j-btn j-btn-glowny" data-brief-start="" onClick=${onStart}>${T("brief.start")}</button>
    <button type="button" class="j-link" onClick=${onLista}>${T("brief.lista")}</button>
  </div>`;
}

function GlownyBrief({ d }) {
  const g = d.brief.glowny, sami = d.zlecone.filter((z) => z.at <= d.brief.od && z.at > d.brief.od - 86400).length, odp = odpowiedziBriefu(d), zostalo = ekranyBriefu(d).reduce((n, e) => n + e.karty.reduce((m, x) => m + otwarteBriefu(x).length, 0), 0), bez = odp.filter((o) => !o.potem), jarvo = useSklep((s) => s.agenci.jarvo);
  const plan = [...(g ? g.plan.map(jezykAkt) : []), ...odp.map((o) => o.potem).filter(Boolean)].filter((t, i, l) => l.indexOf(t) === i).slice(0, 5);
  const pilne = ekranyBriefu(d).flatMap((e) => e.karty).flatMap((x) => otwarteBriefu(x).map((nry) => x.k.pytania[nry[0]])).filter((p) => p.termin).sort((a, b) => a.termin - b.termin)[0];
  return html`<div class="j-brief-gl">
    <header class="j-brief-kto"><${Awatar} agent=${jarvo || { name: "jarvo" }} r=${48}/><div><h2 tabIndex="-1">${T("brief.glowny")}</h2><p>Jarvo${g ? `, ${kiedyAkt(g.ts)}` : ""}</p></div></header>
    <div class="j-brief-tekst">${g ? g.zdania.map((z, i) => html`<p key=${i}>${jezykAkt(z)}</p>`) : html`<p>${T("brief.bez_glownego")}</p>`}
      ${sami > 0 && html`<p>${T("brief.sami", { n: sami })}</p>`}
      ${pilne && html`<p>${T("brief.pilne", { co: jezykAkt(pilne), kiedy: terminAkt(pilne.termin) })}</p>`}
      ${d.brief.cisi.length > 0 && html`<p>${T("brief.cisi", { kto: d.brief.cisi.map(imieAgenta).join(", ") })}</p>`}</div>
    ${plan.length > 0 && html`<section><h3>${T("brief.plan")}</h3><ul>${plan.map((t) => html`<li key=${t}>${t}</li>`)}</ul></section>`}
    <section class="j-brief-fin"><h2><${Ikona} n="check" r=${20}/>${T("brief.to_wszystko")}</h2>
      ${odp.length + zostalo > 0 && html`<p>${T("brief.odp", { n: odp.length, z: odp.length + zostalo })}${zostalo > 0 && ` ${T("brief.reszta")}`}</p>`}
      ${bez.length > 0 && html`<ul>${bez.map((o, i) => html`<li key=${i}>${o.pyt} <b>${o.odp}</b></li>`)}</ul>`}</section>
  </div>`;
}

function EkranAgenta({ e, rozmowca, karta }) {
  const agent = useSklep((s) => s.agenci[e.profil]);
  const kto = rozmowca && rozmowca.cel === e.profil ? nazwaRozmowcy(rozmowca) : nazwaRaportu(e.profil);
  const kiedy = Math.max(0, ...e.karty.flatMap(({ k }) => k.wpisy.map((w) => w.ts)), ...e.niepewne.map((n) => n.ts));
  return html`<div>
    <header class="j-brief-kto"><${Awatar} agent=${agent || { name: e.profil }} r=${48}/><div><h2 tabIndex="-1">${kto}</h2>${kiedy > 0 && html`<p>${kiedyAkt(kiedy)}</p>`}</div></header>
    ${e.karty.map(karta)}
    ${e.niepewne.length > 0 && html`<section class="j-brief-np"><h3>${T("brief.niepewne")}</h3>${e.niepewne.map((n) => html`<p key=${n.tekst}>${n.tekst}
      <a href=${Trasa.zbuduj({ widok: "aktualizacje", historia: true, dzien: kluczDnia(n.ts), rodzaj: n.rodzaj })}>${T("akt.zrodla")}</a></p>`)}</section>`}
  </div>`;
}

// `powtorka`: jeszcze raz po skończonym briefie, bez zapisu miejsca
function Brief({ d, rozmowcaKarty, karta, powtorka, onLista, onKoniec }) {
  const ekrany = ekranyBriefu(d), ile = ekrany.length;
  const [krok, setKrok] = useState(powtorka ? 0 : d.brief.krok == null ? -1 : Math.min(d.brief.krok, ile - 1));
  const tresc = useRef(null), dotyk = useRef(null);
  const zapisz = (n, koniec) => { if (!powtorka) api.aktualizacje.brief({ krok: n, koniec: !!koniec }).then(ustawListe, (e) => Komunikaty.pokaz(e.tekst ? e.tekst() : String(e), { rodzaj: "blad" })); };
  const idz = (n) => {
    if (n < 0) return;
    if (n >= ile) { zapisz(ile - 1, true); onKoniec(); return; }
    setKrok(n); zapisz(n);
  };
  const e = ekrany[krok], otwarte = e ? e.karty.reduce((n, x) => n + otwarteBriefu(x).length, 0) : 0;
  useEffect(() => {
    if (!tresc.current) return;
    tresc.current.scrollTop = 0;
    const h = tresc.current.querySelector("h2"); if (h && krok >= 0) h.focus({ preventScroll: true });
  }, [krok]);
  // ostatnia odpowiedź na ekranie prowadzi dalej (albo do „Nie wiem, czy to ważne”); chwila przerwy pokazuje, co poszło, a „Wstecz” wraca do „Cofnij”
  const przed = useRef({ krok, otwarte });
  useEffect(() => {
    const bylo = przed.current; przed.current = { krok, otwarte };
    if (bylo.krok !== krok || !bylo.otwarte || otwarte) return;
    const np = tresc.current && tresc.current.querySelector(".j-brief-np");       // jeszcze coś do przeczytania pod kartami
    const t = setTimeout(() => (np ? np.scrollIntoView({ block: "end", behavior: "smooth" }) : idz(krok + 1)), 1100);
    return () => clearTimeout(t);
  }, [krok, otwarte]);
  useEffect(() => {
    const f = (ev) => {
      if (ev.defaultPrevented || ev.ctrlKey || ev.metaKey || ev.altKey || ev.target.closest("textarea, input, select, [role=menu]")) return;
      const naPrzycisku = ev.target.closest("button, a");
      if (ev.key === "ArrowRight" || (ev.key === "Enter" && !naPrzycisku)) { ev.preventDefault(); idz(krok + 1); }
      else if (ev.key === "ArrowLeft") { ev.preventDefault(); if (krok > 0) idz(krok - 1); }
    };
    document.addEventListener("keydown", f);
    return () => document.removeEventListener("keydown", f);
  }, [krok, ile]);
  if (krok < 0) return html`<${PowitanieBriefu} d=${d} onStart=${() => idz(0)} onLista=${onLista}/>`;
  const gest = {
    onTouchStart: (ev) => { dotyk.current = ev.touches.length === 1 && !ev.target.closest("textarea, .j-akt-zr, .j-akt-wynik") ? [ev.touches[0].clientX, ev.touches[0].clientY] : null; },
    onTouchEnd: (ev) => {
      if (!dotyk.current) return;
      const x = ev.changedTouches[0].clientX - dotyk.current[0], y = ev.changedTouches[0].clientY - dotyk.current[1];
      dotyk.current = null;
      if (Math.abs(x) > 64 && Math.abs(x) > 1.8 * Math.abs(y)) { if (x < 0 && krok < ile - 1) idz(krok + 1); else if (x > 0 && krok > 0) idz(krok - 1); }
    },
  };
  return html`<div class="j-brief" ...${gest}>
    <div class="j-brief-postep" role="progressbar" aria-valuemin="1" aria-valuemax=${ile} aria-valuenow=${krok + 1} aria-label=${T("brief.ekran", { n: krok + 1, z: ile })}>
      ${ekrany.map((_, i) => html`<i key=${i} class=${i <= krok ? "is-byl" : ""}></i>`)}</div>
    <div class="j-brief-tresc" ref=${tresc} key=${krok}>${e.glowny ? html`<${GlownyBrief} d=${d}/>`
      : html`<${EkranAgenta} e=${e} rozmowca=${rozmowcaKarty({ profil: e.profil })} karta=${(x) => karta(x.k, x.g)}/>`}</div>
    <footer><${Przycisk} rodzaj="cichy" disabled=${krok === 0} onClick=${() => idz(krok - 1)}>${T("brief.wstecz")}</${Przycisk}>
      <${Przycisk} rodzaj="glowny" data-brief-dalej="" onClick=${() => idz(krok + 1)}>${T(krok === ile - 1 ? "brief.koniec" : "brief.dalej")}</${Przycisk}></footer>
  </div>`;
}
