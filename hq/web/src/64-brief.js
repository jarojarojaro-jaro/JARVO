// Poranny brief (docs/HQ.md „Poranny brief”): te same karty co na liście, po jednym agencie na ekran, na końcu główny
// brief Jarva. Skład i miejsce trzyma serwer (raporty/redaktor/brief.rs), więc przerwany brief wraca w to samo miejsce
// na każdym urządzeniu. Obraz powitania składa hq/web/postac/gazeta.py.
const JARVO_GAZETA = { w: 62, h: 118, obraz: "data:image/webp;base64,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" };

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
