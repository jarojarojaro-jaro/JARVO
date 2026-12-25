// Poranny brief (docs/HQ.md „Poranny brief”): te same karty co na liście, po jednym agencie na ekran, na końcu główny
// brief Jarva. Skład i miejsce trzyma serwer (raporty/redaktor/brief.rs), więc przerwany brief wraca w to samo miejsce
// na każdym urządzeniu. Obraz powitania składa hq/web/postac/gazeta.py.
const JARVO_GAZETA = { w: 73, h: 118, obraz: "data:image/webp;base64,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" };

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
  .filter((nry) => !k.pytania[nry[0]].odp && !Odpowiedzi.daj(k.id, nry)));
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
  const p = k.pytania[nry[0]], w = Odpowiedzi.daj(k.id, nry), odp = w ? w.odp : p.odp;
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
  const g = d.brief.glowny, odp = odpowiedziBriefu(d), zostalo = ekranyBriefu(d).reduce((n, e) => n + e.karty.reduce((m, x) => m + otwarteBriefu(x).length, 0), 0), bez = odp.filter((o) => !o.potem), jarvo = useSklep((s) => s.agenci.jarvo);
  const plan = [...(g ? g.plan.map(jezykAkt) : []), ...odp.map((o) => o.potem).filter(Boolean)].filter((t, i, l) => l.indexOf(t) === i).slice(0, 5);
  const pilne = ekranyBriefu(d).flatMap((e) => e.karty).flatMap((x) => otwarteBriefu(x).map((nry) => x.k.pytania[nry[0]])).filter((p) => p.termin).sort((a, b) => a.termin - b.termin)[0];
  return html`<div class="j-brief-gl">
    <header class="j-brief-kto"><${Awatar} agent=${jarvo || { name: "jarvo" }} r=${48}/><div><h2 tabIndex="-1">${T("brief.glowny")}</h2><p>Jarvo${g ? `, ${kiedyAkt(g.ts)}` : ""}</p></div></header>
    <div class="j-brief-tekst">${g ? g.zdania.map((z, i) => html`<p key=${i}>${jezykAkt(z)}</p>`) : html`<p>${T("brief.bez_glownego")}</p>`}
      ${d.zlecone.length > 0 && html`<p>${T("brief.sami", { n: d.zlecone.length })}</p>`}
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
      <a href=${Trasa.zbuduj({ widok: "aktualizacje", historia: true, dzien: kluczDnia(n.ts), rodzaj: n.wpis.split("/")[1] })}>${T("akt.zrodla")}</a></p>`)}</section>`}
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
  // ostatnia odpowiedź na ekranie prowadzi dalej; chwila przerwy pokazuje, co poszło, a „Wstecz” wraca do „Cofnij”
  const przed = useRef({ krok, otwarte });
  useEffect(() => {
    const bylo = przed.current; przed.current = { krok, otwarte };
    if (bylo.krok !== krok || !bylo.otwarte || otwarte) return;
    const t = setTimeout(() => idz(krok + 1), 1100);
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
    onTouchStart: (ev) => { dotyk.current = ev.touches.length === 1 && !ev.target.closest("textarea") ? [ev.touches[0].clientX, ev.touches[0].clientY] : null; },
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
