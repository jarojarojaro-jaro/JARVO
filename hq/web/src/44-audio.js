// ------------------------------------------------------------------ edytor: menu Audio (jak w CapCut)
// Efekty i Muzyka z biblioteki CC0 (scripts/dzwieki.py, odsłuch przed dodaniem), muzyka ze skarbca i z katalogu filmu,
// Wyodrębnij (dźwięk innego filmu), Lektor (domyślnie lokalny polski Matcha, do tego Edge TTS i lokalny Paradee po angielsku,
// ten sam co film.py Wideografa), Nagraj (mikrofon przez HTTPS;
// bez HTTPS wgranie notatki głosowej). Każda droga kończy się plikiem obok filmu (dzwieki/, lektor/) i wywołaniem
// onAdd(opis pliku, głośność, start): element audio na osi. Wideograf ma to samo w projekt.py (dzwieki, dodaj-dzwiek,
// wyodrebnij, lektor, efekt), a prośba z edytora („Poproś agenta”) wymienia te polecenia.
// Efekty liczone kodem na CPU (earshot, projekt.py efekt) trafiają do dzwieki/ szczytem we wskaźnik. Muzyka sama cichnie
// pod mową w eksporcie i w podglądzie (edytor.sciszanie_*, sciszanieKrzywa w 43-dzwiek.js, projekt.py sciszanie):
// przełącznik i siła w zakładce Muzyka, rola elementu (muzyka, mowa, efekt) w jego panelu.
const AUDIO_ZAKLADKI = [["efekty", "Efekty", "Sounds"], ["muzyka", "Muzyka", "Music"], ["wyodrebnij", "Wyodrębnij", "Extract"],
  ["lektor", "Lektor", "Voice"], ["nagraj", "Nagraj", "Record"]];
// te same głosy co edytor.GLOSY (serwer odrzuca inne)
const AUDIO_GLOSY = [["pl-PL-Matcha-Meski", "Matcha męski (PL, lokalny)", "Matcha male (PL, local)"],
  ["pl-PL-Matcha-Damski", "Matcha damski (PL, lokalny)", "Matcha female (PL, local)"],
  ["pl-PL-MarekNeural", "Marek (PL, Edge)", "Marek (PL, Edge)"], ["pl-PL-ZofiaNeural", "Zofia (PL, Edge)", "Zofia (PL, Edge)"],
  ["en-US-AndrewMultilingualNeural", "Andrew (wielojęzyczny)", "Andrew (multilingual)"],
  ["en-US-AvaMultilingualNeural", "Ava (wielojęzyczna)", "Ava (multilingual)"],
  ["de-DE-SeraphinaMultilingualNeural", "Seraphina (wielojęzyczna)", "Seraphina (multilingual)"],
  ["en-US-Paradee", "Paradee (EN, lokalny)", "Paradee (EN, local)"]];
const AUDIO_GLOSNOSC_PODKLADU = 0.3;   // podkład pod mową (jak projekt.py dodaj-dzwiek)
// te same rodzaje co EFEKTY_KODEM w projekt.py: [klucz, nazwa, name, długość domyślna (s) albo 0 = naturalna]
const AUDIO_EFEKTY_KODEM = [["whoosh", "Whoosh (przejście)", "Whoosh (transition)", 0.6], ["whoosh-duzy", "Duży whoosh", "Big whoosh", 1],
  ["swish", "Swish", "Swish", 0.35], ["klik", "Klik", "Click", 0], ["pop", "Pop", "Pop", 0], ["uderzenie", "Uderzenie", "Hit", 0],
  ["narastanie", "Narastanie", "Riser", 1.3], ["spadek", "Spadek basu", "Sub drop", 1], ["glitch", "Glitch", "Glitch", 0],
  ["pisanie", "Klawisz", "Key press", 0], ["migawka", "Migawka", "Shutter", 0], ["dzwonek", "Dzwonek", "Chime", 0]];
const AUDIO_ROLE = [["", "Auto", "Auto"], ["muzyka", "Muzyka", "Music"], ["mowa", "Mowa", "Speech"], ["efekt", "Efekt", "Effect"]];
const audioKatalog = { v: null, p: null };
const audioUrls = new Map();           // id z biblioteki albo ścieżka → object URL (odsłuch bez ponownego pobierania)

function wczytajKatalog() {
  if (audioKatalog.v) return Promise.resolve(audioKatalog.v);
  if (!api.editDzwieki) return Promise.resolve({ kategorie: [], dzwieki: [] });
  audioKatalog.p = audioKatalog.p || api.editDzwieki().then((k) => (audioKatalog.v = k)).finally(() => { audioKatalog.p = null; });
  return audioKatalog.p;
}

// Odsłuch jednego dźwięku naraz: drugi klik zatrzymuje, inny dźwięk przerywa poprzedni.
function useOdsluch() {
  const [gra, setGra] = useState(null);
  const ref = useRef(null), proba = useRef(0);          // proba: numer ostatniego kliknięcia, także czekającego na plik
  const cisza = () => { proba.current++; if (ref.current) ref.current.pause(); ref.current = null; };
  const stop = () => { cisza(); setGra(null); };
  useEffect(() => cisza, []);
  const graj = async (klucz, pobierz) => {
    if (gra === klucz) { stop(); return; }
    stop();
    setGra(klucz);
    const nr = proba.current;
    try {
      let url = audioUrls.get(klucz);
      if (!url) {
        const plik = await pobierz();
        if (proba.current !== nr) return;              // zatrzymany albo menu zamknięte, zanim plik przyszedł
        url = URL.createObjectURL(plik); audioUrls.set(klucz, url);
      }
      const a = new Audio(url);
      ref.current = a;
      a.onended = () => { if (ref.current === a) { ref.current = null; setGra(null); } };
      await a.play();
    } catch (_) { if (proba.current === nr) setGra(null); }
  };
  return { gra, graj, stop };
}

const fmtDl = (s) => (s >= 60 ? `${Math.floor(s / 60)}:${String(Math.round(s % 60)).padStart(2, "0")}` : `${(+s).toFixed(s < 10 ? 1 : 0)} s`);

function AudioMenu({ path, media, start, teraz, onAdd, onUploadAdd, wgrajFilm, top, sciszanie, setSciszanie, onCommit, earshot }) {
  const [tab, setTab] = useState("efekty");
  const [kat, setKat] = useState(audioKatalog.v);
  const [grupa, setGrupa] = useState(null);
  const [q, setQ] = useState("");
  const [busy, setBusy] = useState(null);
  const [err, setErr] = useState("");
  const [skarbiec, setSkarbiec] = useState(null);
  const [tekst, setTekst] = useState("");
  const [glos, setGlos] = useState(AUDIO_GLOSY[0][0]);
  const [tempo, setTempo] = useState(0);
  const [rec, setRec] = useState(null);          // {sek} w trakcie nagrania, {wysyla: true} po zatrzymaniu
  const [efekt, setEfekt] = useState(AUDIO_EFEKTY_KODEM[0][0]);
  const [efektDl, setEfektDl] = useState(AUDIO_EFEKTY_KODEM[0][3]);
  const recRef = useRef(null);
  const ods = useOdsluch();

  useEffect(() => { if (!kat) wczytajKatalog().then(setKat).catch((e) => setErr(e.message || String(e))); }, []);
  useEffect(() => {
    if (tab === "muzyka" && skarbiec === null && api.editMuzyka) api.editMuzyka().then((d) => setSkarbiec(d.muzyka || [])).catch(() => setSkarbiec([]));
    ods.stop();
  }, [tab]);
  useEffect(() => () => { const r = recRef.current; if (r) { r.anuluj = true; if (r.mr.state !== "inactive") r.mr.stop(); } }, []);

  const zrob = async (klucz, fn) => {
    setBusy(klucz); setErr("");
    try { await fn(); } catch (e) { setErr(e.message || String(e)); } finally { setBusy(null); }
  };
  const dodajBib = (d) => zrob(d.id, async () => { ods.stop(); onAdd(await api.editDzwiek(path, d.id), d.kat === "muzyka" ? AUDIO_GLOSNOSC_PODKLADU : 1); });
  const dodajPlik = (m, vol) => { ods.stop(); onAdd(m, vol); };

  const wiersz = (klucz, nazwa, dl, pobierz, dodaj, opis) => html`<li key=${klucz} class="thq-ed-snd">
    <button type="button" class=${cx(ods.gra === klucz && "is-on")} onClick=${() => ods.graj(klucz, pobierz)} title=${L("Odsłuchaj", "Preview")}>
      <span class="thq-ed-mk is-audio">${ods.gra === klucz ? ED_ICON.pause : ED_ICON.play}</span>
      <span class="thq-ed-mn">${nazwa}${opis ? html`<small> · ${opis}</small>` : ""}</span><span class="thq-ed-md">${dl ? fmtDl(dl) : ""}</span></button>
    <button type="button" class="thq-ed-snd-add" disabled=${!!busy} onClick=${dodaj} title=${L("Dodaj na oś od wskaźnika", "Add at the playhead")}
      aria-label=${L(`Dodaj: ${nazwa}`, `Add: ${nazwa}`)}>${busy === klucz ? "…" : ED_ICON.plus}</button></li>`;
  const bib = (d) => wiersz(d.id, isPL() ? d.nazwa : d.en, d.dl, () => api.dzwiekBlob(d.id), () => dodajBib(d));
  const plik = (m, vol, opis) => wiersz(m.path, m.name, m.duration, () => api.fileBlob(m.path), () => dodajPlik(m, vol), opis);
  const lista = (items) => html`<ul class="thq-ed-list thq-ed-snds">${items}</ul>`;

  // nowe ziarno przy każdym kliknięciu: każde wygenerowanie to inne wykonanie efektu; szczyt trafia we wskaźnik z chwili
  // kliknięcia (`teraz`: także w trakcie odtwarzania, gdy `start` to miejsce ostatniego zatrzymania)
  const generuj = () => zrob("efekt", async () => {
    ods.stop();
    const chwila = teraz ? teraz() : start;
    const m = await api.editEfekt(path, efekt, efektDl || 0, Math.floor(Math.random() * 999999) + 1);
    onAdd(m, 1, Math.max(0, chwila - (m.szczyt || 0)));
  });
  const kodem = () => {
    if (earshot === false) return html`<p class="thq-ed-note">${L(
      "Efekty liczone kodem (earshot) nie są zainstalowane w tej instalacji; poniżej działa biblioteka dźwięków CC0.",
      "Code-generated effects (earshot) are not installed here; the CC0 sound library below works normally.")}</p>`;
    const w = AUDIO_EFEKTY_KODEM.find((x) => x[0] === efekt) || AUDIO_EFEKTY_KODEM[0];
    return html`<div class="thq-ed-row">
        <select value=${efekt} onChange=${(e) => { setEfekt(e.target.value); setEfektDl((AUDIO_EFEKTY_KODEM.find((x) => x[0] === e.target.value) || w)[3]); }}
          aria-label=${L("Rodzaj efektu", "Effect type")}>${AUDIO_EFEKTY_KODEM.map(([k, pl, en]) => html`<option value=${k}>${isPL() ? pl : en}</option>`)}</select>
        <button type="button" class="thq-ed-btn is-main" disabled=${!!busy} onClick=${generuj}>
          ${ED_ICON.spark} ${busy === "efekt" ? L("Liczę…", "Rendering…") : L("Wygeneruj efekt", "Generate effect")}</button></div>
      ${w[3] > 0 && html`<label>${L("Długość", "Length")} · ${efektDl.toFixed(2)} s
        <input type="range" min="0.2" max="3" step="0.05" value=${efektDl} onInput=${(e) => setEfektDl(+e.target.value)}/></label>`}
      <p class="thq-ed-note">${L("Efekt liczony kodem na komputerze (earshot, bez internetu): każde kliknięcie to nowe wykonanie, najgłośniejsza chwila trafia we wskaźnik (whoosh na środek przejścia).",
        "An effect computed in code on this computer (earshot, offline): every click is a new take, its loudest moment lands on the playhead (a whoosh on the middle of a transition).")}</p>`;
  };
  const efekty = () => {
    const grupy = (kat ? kat.kategorie : []).filter((k) => !k.muzyka);
    const fraza = q.trim().toLowerCase();
    const rows = (kat ? kat.dzwieki : []).filter((d) => d.kat !== "muzyka" && (fraza
      ? `${d.id} ${d.nazwa} ${d.en}`.toLowerCase().includes(fraza) : d.kat === (grupa || (grupy[0] || {}).id)));
    return html`${kodem()}<input class="thq-ed-search" type="search" value=${q} placeholder=${L("Szukaj dźwięku (np. kasa, whoosh, oklaski)", "Search sounds (e.g. cash, whoosh, applause)")}
        onInput=${(e) => setQ(e.target.value)}/>
      ${!fraza && html`<div class="thq-ed-chips">${grupy.map((k) => html`<button type="button" key=${k.id} class=${cx((grupa || (grupy[0] || {}).id) === k.id && "is-on")}
        onClick=${() => setGrupa(k.id)}>${isPL() ? k.nazwa : k.en}</button>`)}</div>`}
      ${!kat ? html`<p class="thq-ed-note">${L("Wczytuję bibliotekę…", "Loading the library…")}</p>`
        : rows.length ? lista(rows.map(bib)) : html`<p class="thq-ed-note">${L("Nic nie pasuje.", "Nothing matches.")}</p>`}
      <p class="thq-ed-note">${L("Dźwięki CC0 (Kenney, Freesound): wolno ich używać także komercyjnie. Dodany efekt gra od wskaźnika.",
        "CC0 sounds (Kenney, Freesound): free for commercial use too. An added sound plays from the playhead.")}</p>`;
  };
  const muzyka = () => {
    const pod = (kat ? kat.dzwieki : []).filter((d) => d.kat === "muzyka");
    const wlasne = media.filter((m) => m.kind === "audio");
    const sc = sciszanie || {}, wl = sc.wlacz !== false, db = sc.db ?? SCISZANIE.db;
    return html`${setSciszanie && html`<label class="thq-ed-check"><input type="checkbox" checked=${wl}
        onChange=${(e) => setSciszanie({ wlacz: e.target.checked })}/> ${L("Ściszaj muzykę pod mową", "Duck music under speech")}</label>
      ${wl && html`<label>${L("Pod mową ciszej o", "Quieter under speech by")} ${db} dB
        <input type="range" min=${SCISZANIE.min} max=${SCISZANIE.max} step="1" value=${db}
          onInput=${(e) => setSciszanie({ db: +e.target.value }, true)} onChange=${onCommit}/></label>`}
      <p class="thq-ed-note">${L("Muzyka sama cichnie, gdy ktoś mówi (lektor, nagranie, dźwięk klipów), i płynnie wraca w pauzach: w podglądzie i w eksporcie.",
        "The music dips by itself while someone speaks (voice-over, recording, clip sound) and comes back smoothly in the pauses, in the preview and in the export.")}</p>`}
      <p class="thq-ed-sub">${L("Podkłady (bez praw autorskich, CC0)", "Backing tracks (royalty-free, CC0)")}</p>
      ${pod.length ? lista(pod.map(bib)) : html`<p class="thq-ed-note">${L("Wczytuję…", "Loading…")}</p>`}
      ${skarbiec && skarbiec.length > 0 && html`<p class="thq-ed-sub">${L("Twoja muzyka i muzyka marek (skarbiec)", "Your music and brand music (vault)")}</p>
        ${lista(skarbiec.map((m) => plik(m, AUDIO_GLOSNOSC_PODKLADU, m.marka)))}`}
      ${wlasne.length > 0 && html`<p class="thq-ed-sub">${L("Z katalogu filmu", "From the film's folder")}</p>${lista(wlasne.map((m) => plik(m, 0.6)))}`}
      <label class="thq-ed-btn is-wide thq-ed-upload">${ED_ICON.upload} ${L("Wgraj plik audio", "Upload an audio file")}
        <input type="file" accept="audio/*" onChange=${(e) => { const f = Array.from(e.target.files || []); e.target.value = ""; zrob("wgraj", () => onUploadAdd(f)); }}/></label>
      <p class="thq-ed-note">${L("Popularnych piosenek nie dodajemy: platformy wyciszają takie filmy. Muzykę marki wrzuć do skarbca (wideo/muzyka albo brands/<marka>/muzyka).",
        "No chart songs: platforms mute such videos. Put brand music in the vault (wideo/muzyka or brands/<brand>/muzyka).")}</p>`;
  };
  const wyodrebnij = () => {
    const filmy = media.filter((m) => m.kind === "video" && m.audio !== false);
    return html`<p class="thq-ed-note">${L("Dźwięk z innego filmu jako osobne audio od wskaźnika. Dźwięk klipu z osi: zaznacz klip i wybierz „Wyodrębnij dźwięk”.",
        "A video's sound as a separate audio from the playhead. For a clip on the timeline: select it and choose “Extract audio”.")}</p>
      ${filmy.length ? html`<ul class="thq-ed-list">${filmy.map((m) => html`<li key=${m.path}><button type="button" disabled=${!!busy}
          onClick=${() => zrob(m.path, async () => onAdd(await api.editWyodrebnij(path, m.path), 1))}>
          <span class="thq-ed-mk">${ED_ICON.film}</span><span class="thq-ed-mn">${m.name}</span><span class="thq-ed-md">${m.duration ? fmtDl(m.duration) : ""}</span>
          <span class="thq-ed-plus">${busy === m.path ? "…" : ED_ICON.plus}</span></button></li>`)}</ul>`
        : html`<p class="thq-ed-note">${L("Brak filmów z dźwiękiem w katalogu.", "No videos with sound in the folder.")}</p>`}
      ${wgrajFilm}`;
  };
  const lektor = () => html`<label>${L("Tekst lektora", "Voice-over text")}
      <textarea rows="4" maxlength="3000" value=${tekst} onInput=${(e) => setTekst(e.target.value)}
        placeholder=${L("Np. Nowa kolekcja już w sklepie. Sprawdź link w opisie!", "E.g. The new collection is in store. Check the link below!")}></textarea></label>
    <label>${L("Głos", "Voice")}<select value=${glos} onChange=${(e) => setGlos(e.target.value)}>
      ${AUDIO_GLOSY.map(([k, pl, en]) => html`<option value=${k}>${isPL() ? pl : en}</option>`)}</select></label>
    <label>${L("Tempo", "Speed")} · ${tempo > 0 ? "+" : ""}${tempo}%<input type="range" min="-30" max="30" step="5" value=${tempo} onInput=${(e) => setTempo(+e.target.value)}/></label>
    <button type="button" class="thq-ed-btn is-main is-wide" disabled=${!!busy || !tekst.trim()}
      onClick=${() => zrob("lektor", async () => onAdd(await api.editLektor(path, tekst, glos, tempo), 1))}>
      ${ED_ICON.speech} ${busy === "lektor" ? L("Tworzę lektora…", "Creating the voice-over…") : L("Utwórz i dodaj od wskaźnika", "Create and add at the playhead")}</button>
    <p class="thq-ed-note">${glos.startsWith("pl-PL-Matcha")
      ? L("Matcha: lokalny polski lektor bez internetu i limitów; głos syntetyczny, więc w opisie filmu zaznacz, że lektor to głos syntetyczny. Liczby, daty i skróty czyta słowami; angielskie słowo w {klamrach}. Pierwsze użycie trwa dłużej (model mowy do czasów słów).",
        "Matcha: local Polish voice, no internet or limits; a synthetic voice, so say in the video description that the narrator is synthetic. Numbers, dates and abbreviations are read as words; put an English word in {braces}. The first use takes longer (speech model for word timings).")
      : glos === "en-US-Paradee"
      ? L("Paradee: lokalny lektor tylko po angielsku, bez internetu. Pierwsze użycie trwa dłużej (model mowy do czasów słów).",
        "Paradee: local English-only voice, no internet. The first use takes longer (speech model for word timings).")
      : L("Ten sam lektor co u Wideografa (Edge TTS, bez klucza). Do napisów: zakładka Napisy rozpozna mowę z nagrania.",
        "The same voice as the Video agent (Edge TTS, no key). For captions, the Captions tab recognises the speech.")}</p>`;

  const moznaNagrac = typeof window !== "undefined" && window.isSecureContext && navigator.mediaDevices
    && navigator.mediaDevices.getUserMedia && typeof window.MediaRecorder !== "undefined";
  const nagrywaj = async () => {
    setErr("");
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: true, noiseSuppression: true } });
      const mr = new MediaRecorder(stream), kawalki = [], od = start, t0 = Date.now();
      const r = { mr, anuluj: false };
      recRef.current = r;
      mr.ondataavailable = (e) => { if (e.data && e.data.size) kawalki.push(e.data); };
      mr.onstop = () => {
        clearInterval(r.timer);
        stream.getTracks().forEach((tr) => tr.stop());
        recRef.current = null;
        if (r.anuluj) return;
        setRec({ wysyla: true });
        zrob("nagranie", async () => onAdd(await api.editNagranie(path, new Blob(kawalki, { type: mr.mimeType || "audio/webm" })), 1, od))
          .finally(() => setRec(null));
      };
      r.timer = setInterval(() => setRec({ sek: (Date.now() - t0) / 1000 }), 250);
      mr.start(250);
      setRec({ sek: 0 });
    } catch (e) { setErr(L("Brak dostępu do mikrofonu: ", "No microphone access: ") + (e.message || String(e))); }
  };
  const nagraj = () => (moznaNagrac ? html`
    ${rec && rec.sek !== undefined
      ? html`<button type="button" class="thq-ed-btn is-wide thq-ed-rec is-on" onClick=${() => recRef.current && recRef.current.mr.stop()}>
          <i class="thq-ed-recdot"></i> ${L("Zatrzymaj", "Stop")} · ${fmtDl(rec.sek)}</button>`
      : html`<button type="button" class="thq-ed-btn is-main is-wide thq-ed-rec" disabled=${!!busy || !!rec} onClick=${nagrywaj}>
          <i class="thq-ed-recdot"></i> ${rec && rec.wysyla ? L("Zapisuję nagranie…", "Saving the recording…") : L("Nagraj lektora", "Record a voice-over")}</button>`}
    <p class="thq-ed-note">${L("Nagranie trafi na oś od miejsca wskaźnika z chwili startu. Słuchawki zmniejszają echo z głośników.",
      "The recording lands on the timeline at the playhead position from when you started. Headphones reduce echo.")}</p>`
    : html`<p class="thq-ed-note is-warn">${L("Mikrofon w przeglądarce działa tylko przez HTTPS (np. Tailscale). Nagraj notatkę głosową w telefonie i wgraj ją tutaj:",
        "The browser microphone needs HTTPS (e.g. Tailscale). Record a voice memo on your phone and upload it here:")}</p>
      <label class="thq-ed-btn is-main is-wide thq-ed-upload">${ED_ICON.upload} ${L("Wgraj nagranie", "Upload a recording")}
        <input type="file" accept="audio/*" capture onChange=${(e) => { const f = Array.from(e.target.files || []); e.target.value = ""; zrob("wgraj", () => onUploadAdd(f)); }}/></label>`);

  const tresc = { efekty, muzyka, wyodrebnij, lektor, nagraj }[tab];
  return html`<div class="thq-ed-form thq-ed-audio">
    ${top}
    <div class="thq-ed-seg">${AUDIO_ZAKLADKI.map(([k, pl, en]) => html`<button type="button" key=${k} class=${cx(tab === k && "is-on")} onClick=${() => setTab(k)}>${isPL() ? pl : en}</button>`)}</div>
    ${err && html`<p class="thq-ed-note is-warn" role="alert">${err}</p>`}
    ${tresc()}
  </div>`;
}

// ------------------------------------------------------------------ ściszanie w podglądzie i rola elementu
// Poziom klucza źródeł mowy przychodzi z serwera raz na plik (/edit/klucz), a krzywa ściszania liczy się od nowa przy
// zmianie projektu (sciszanieKrzywa: ten sam kompresor co eksport). Odtwarzacz mnoży głośność muzyki przez
// sciszanieMnoznik w każdej klatce, więc podgląd brzmi jak eksport.
const audioKlucze = new Map();         // src → {krok, db} albo "czeka"
const audioSc = { clips: null, audio: null, db: null, total: -1, w: -1, k: null };
let audioKluczeWersja = 0;
function sciszanieMnoznik(P, segs, total, m, t) {
  const sc = P.sciszanie || {}, d = (x) => Math.max(0, Math.min(x.out - x.in, total - x.start)), db = sc.db ?? SCISZANIE.db;
  if (sc.wlacz === false || !api.editKlucz) return 1;
  // krzywa zależy tylko od klipów, audio, siły i poziomów klucza: suwak tekstu czy koloru jej nie przelicza
  if (audioSc.clips !== P.clips || audioSc.audio !== P.audio || audioSc.db !== db || audioSc.total !== total || audioSc.w !== audioKluczeWersja) {
    Object.assign(audioSc, { clips: P.clips, audio: P.audio, db, total, w: audioKluczeWersja, k: null });
    const audio = P.audio || [];
    if (audio.some((x) => rolaAudio(x, d(x)) === "muzyka")) {
      const L = segs(), kl = {};
      const zrodla = [...L.filter((s) => s.c.kind !== "image" && !s.c.muted).map((s) => s.c.src),
        ...audio.filter((x) => rolaAudio(x, d(x)) === "mowa").map((x) => x.src)];
      for (const src of new Set(zrodla)) {
        const v = audioKlucze.get(src);
        if (v === undefined) {
          audioKlucze.set(src, "czeka");
          api.editKlucz(src).then((x) => audioKlucze.set(src, x), () => audioKlucze.set(src, { krok: SCISZANIE.krok, db: [] }))
            .finally(() => { audioKluczeWersja++; });
        } else if (v !== "czeka") kl[src] = v;
      }
      audioSc.k = sciszanieKrzywa(L, audio, total, kl, db);
    }
  }
  return audioSc.k && rolaAudio(m, d(m)) === "muzyka" ? sciszanieW(audioSc.k, t) : 1;
}

// Rola elementu w panelu audio: Auto (z nazwy, długości albo VAD przy dodaniu) albo wybór użytkownika (pole `rola`).
function audioRolaPole(m, d, ustaw) {
  const auto = rolaAudio({ ...m, rola: undefined }, d), wyb = ROLE_AUDIO.includes(m.rola) ? m.rola : "";
  const nazwa = (k) => { const r = AUDIO_ROLE.find((x) => x[0] === k); return r ? L(r[1], r[2]) : k; };
  return html`<label>${L("Rola w miksie", "Role in the mix")}<div class="thq-ed-seg">${AUDIO_ROLE.map(([k]) => html`<button type="button" key=${k || "auto"}
      class=${cx(wyb === k && "is-on")} onClick=${() => ustaw(k || undefined)}>${k ? nazwa(k) : `${nazwa("")} (${nazwa(auto).toLowerCase()})`}</button>`)}</div></label>
    <p class="thq-ed-note">${L("Muzyka cichnie pod mową, mowa (lektor, wywiad, nagranie) ją ścisza, efekt gra bez zmian.",
      "Music dips under speech, speech (voice-over, interview, recording) ducks it, an effect plays unchanged.")}</p>`;
}

// Długi plik bez podpowiedzi w nazwie (np. wywiad.m4a): mowę od muzyki odróżnia VAD na serwerze (/edit/rola), a wynik
// trafia do pola `rola` dodanego elementu (zapis z projektem), więc eksport i podgląd ściszają właściwą ścieżkę.
const audioRoleVad = new Map();        // src|in → obietnica roli (null: bez VAD; błąd sieci nie zostaje w pamięci)
function audioRolaWykryj(x, d, ustaw) {
  if (!api.editRola || !rolaNiepewna(x, d)) return;
  const k = `${x.src}|${x.in}`;
  if (!audioRoleVad.has(k)) audioRoleVad.set(k, api.editRola(x.src, x.in).then((r) => (r && r.rola) || null, () => { audioRoleVad.delete(k); return null; }));
  audioRoleVad.get(k).then((rola) => { if (rola) ustaw(rola); });
}
// dodany element: wykryta rola trafia do projektu (H.apply z 45-edytor.js), chyba że elementu już nie ma albo użytkownik
// zdążył wybrać rolę sam: wtedy projekt zostaje ten sam, bez pustego kroku cofania i bez kasowania Ponów
const audioWykryjRole = (x, apply) => audioRolaWykryj(x, x.out - x.in, (rola) => apply((P) => ((P.audio || []).some((y) => y.id === x.id && !y.rola)
  ? { ...P, audio: P.audio.map((y) => (y.id === x.id ? { ...y, rola } : y)) } : P)));
