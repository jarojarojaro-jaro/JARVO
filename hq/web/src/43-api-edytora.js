// Metody używane tylko przez edytor. Podgląd w rozmowie korzysta z api.editNaZywo w rdzeniu.

// Strumień SSE z fetch (EventSource nie wysyła POST ani nagłówków).
async function* readSSE(res) {
  const reader = res.body.getReader();
  const dec = new TextDecoder();
  let buf = "";
  for (;;) {
    const { value, done } = await reader.read();
    if (done) break;
    buf += dec.decode(value, { stream: true });
    let idx;
    while ((idx = buf.indexOf("\n\n")) >= 0) {
      const frame = buf.slice(0, idx);
      buf = buf.slice(idx + 2);
      let event = "message", data = "";
      for (const line of frame.split("\n")) {
        if (line.startsWith("event:")) event = line.slice(6).trim();
        else if (line.startsWith("data:")) data += line.slice(5).trim();
      }
      if (!data) continue;
      try { yield { event, data: JSON.parse(data) }; } catch (_) { yield { event, data: { text: data } }; }
    }
  }
}

// POST z JSON-em do trasy edytora; `jak` to sposób odczytu odpowiedzi: "json" albo "blob"
const edytorPost = async (trasa, dane, jak) => (await rawFetch(`${API_ROOT}/edit/${trasa}`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(dane) }))[jak]();

Object.assign(api, {
  editInfo: (path) => jsonFetch(`${API_ROOT}/edit/info?path=${encodeURIComponent(path)}`),
  editMedia: (path) => jsonFetch(`${API_ROOT}/edit/media?path=${encodeURIComponent(path)}`),
  editMaska: (path) => jsonFetch(`${API_ROOT}/edit/maska?path=${encodeURIComponent(path)}`),
  // menu Audio: biblioteka CC0, muzyka ze skarbca, wyodrębnienie, lektor, nagranie (każde zwraca opis pliku obok filmu)
  editDzwieki: () => jsonFetch(`${API_ROOT}/edit/dzwieki`),
  async dzwiekBlob(id) {
    const res = await rawFetch(`${API_ROOT}/edit/dzwiek-plik?id=${encodeURIComponent(id)}`);
    return res.blob();
  },
  editDzwiek: (path, id) => jsonFetch(`${API_ROOT}/edit/dzwiek`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ path, id }) }),
  editMuzyka: () => jsonFetch(`${API_ROOT}/edit/muzyka`),
  editWyodrebnij: (path, src) => edytorPost("wyodrebnij", { path, src }, "json"),
  // strona koloru (hq/plugin/plugin_api.py „edytor: strona koloru”): klatki i scopes po grade, przybliżenie podglądu,
  // pomiar, Auto, dopasowanie ujęć i nauka looku (kolor.rs Wideografa)
  editKolorLooki: () => jsonFetch(`${API_ROOT}/edit/kolor-looki`),
  editKolorKlatka: (body) => edytorPost("kolor-klatka", body, "blob"),
  editKolorScopes: (body) => edytorPost("kolor-scopes", body, "blob"),
  editKolorPrzyblizenie: (grade) => edytorPost("kolor-przyblizenie", { grade }, "json"),
  editKolorPomiar: (body) => edytorPost("kolor-pomiar", body, "json"),
  editKolorAuto: (body) => edytorPost("kolor-auto", body, "json"),
  editKolorDopasuj: (body) => edytorPost("kolor-dopasuj", body, "json"),
  editKolorNaucz: (body) => edytorPost("kolor-naucz", body, "json"),
  // czysty głos klipu albo audio: tło nagrania i poziom „Auto”, odsłuch 8 s po czyszczeniu (edytor.glos_filter)
  editGlosTlo: (src, inn, out) => edytorPost("glos-tlo", { src, in: inn, out }, "json"),
  editGlosProbka: (src, inn, out, voice, od) => edytorPost("glos-probka", { src, in: inn, out, voice, od }, "blob"),
  editLektor: (path, text, glos, tempo) => edytorPost("lektor", { path, text, glos, tempo }, "json"),
  // poziom klucza ściszania co 50 ms (podgląd muzyki pod mową) i rola długiego pliku bez podpowiedzi w nazwie (VAD)
  editKlucz: (src) => jsonFetch(`${API_ROOT}/edit/klucz?path=${encodeURIComponent(src)}`),
  editRola: (src, od) => jsonFetch(`${API_ROOT}/edit/rola?path=${encodeURIComponent(src)}&od=${encodeURIComponent(od || 0)}`),
  // efekt liczony kodem na CPU (earshot, projekt.rs efekt): opis pliku w dzwieki/ i szczyt efektu (s od początku)
  editEfekt: (path, rodzaj, dlugosc, ziarno) => edytorPost("efekt", { path, rodzaj, dlugosc, ziarno }, "json"),
  async editNagranie(path, blob) {
    const res = await rawFetch(`${API_ROOT}/edit/nagranie`, { method: "POST", headers: { "Content-Type": "application/octet-stream", "X-Film-Path": encodeURIComponent(path) }, body: blob });
    return res.json();
  },
  async editSave(path, project, base, force) {
    const body = JSON.stringify({ path, project, base, force: !!force });
    // zapis kończy się także po zamknięciu karty; przeglądarka pozwala na to żądaniom do 64 KB
    const res = await fetch(`${basePath()}${API_ROOT}/edit/save`, { method: "POST", credentials: "include", keepalive: new Blob([body]).size < 60000,
      headers: authHeaders({ "Content-Type": "application/json" }), body });
    if (res.status === 409) { const e = new Error("conflict"); e.conflict = true; throw e; }
    if (!res.ok) { let m = `HTTP ${res.status}`; try { m = (await res.json()).detail || m; } catch (_) { /* nie-JSON */ } throw new Error(m); }
    return res.json();
  },
  editStamp: (path) => jsonFetch(`${API_ROOT}/edit/stamp?path=${encodeURIComponent(path)}`),
  // fragmenty przed i po jednej zmiany Wideografa (podgląd Przed/Po): /edit/info daje listę zmian bez nich
  editZmianaStany: (path, id) => jsonFetch(`${API_ROOT}/edit/zmiana?path=${encodeURIComponent(path)}&id=${encodeURIComponent(id)}`),
  // recenzja zmiany Wideografa: zostaw / popraw / odrzuc (recenzja_decyzja w rust/jarvo-panel/src/media.rs)
  editZmiana: (path, id, decyzja, notatka) => edytorPost("zmiana", { path, id, decyzja, notatka: notatka || "" }, "json"),
  editExport: (path, project, texts, karaoke, typo) => edytorPost("export", { path, project, texts, karaoke: karaoke || {}, typo: typo || {} }, "json"),
  // przekazanie do programów montażowych (47-nle.js): plik obok filmu albo folder <film>-nle/; błąd niesie kod odpowiedzi
  async editNle(path, project, format, kopie) {
    const res = await fetch(`${basePath()}${API_ROOT}/edit/nle`, { method: "POST", credentials: "include",
      headers: authHeaders({ "Content-Type": "application/json" }), body: JSON.stringify({ path, project, format, kopie: !!kopie }) });
    if (!res.ok) {
      let m = `HTTP ${res.status}`;
      try { m = (await res.json()).detail || m; } catch (_) { /* nie-JSON */ }
      throw Object.assign(new Error(m), { status: res.status });
    }
    return res.json();
  },
  editSrt: (path) => jsonFetch(`${API_ROOT}/edit/srt?path=${encodeURIComponent(path)}`),
  editNapisy: (words, fps, ciecia, pion, karaoke) => jsonFetch(`${API_ROOT}/edit/napisy`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ words, fps, ciecia, pion: !!pion, karaoke: !!karaoke }) }),
  editSpeechGet: (src) => jsonFetch(`${API_ROOT}/edit/speech?src=${encodeURIComponent(src)}`),
  editSpeech: (src, force) => jsonFetch(`${API_ROOT}/edit/speech`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ src, force: !!force }) }),
  editProxy: (src) => jsonFetch(`${API_ROOT}/edit/proxy`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ src }) }),
  async proxyBlob(src) {
    const res = await rawFetch(`${API_ROOT}/edit/proxy-file?src=${encodeURIComponent(src)}`);
    return res.blob();
  },
  editJob: (id) => jsonFetch(`${API_ROOT}/edit/job/${encodeURIComponent(id)}`),
  // „Edytuj ujęcie”: parametry strony + render tylko zakresu strony klipu (zadanie jak eksport, postęp z editJob)
  editUjecie: (path, id, wartosci) => edytorPost("ujecie", { path, id, wartosci }, "json"),
  // POST: wydaje link podglądu z tokenem (zapis w state/preview-links.json), więc idzie przez ochronę zapisu
  animInfo: (path) => jsonFetch(`${API_ROOT}/anim/info`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ path }) }),
  editCancel: (id) => jsonFetch(`${API_ROOT}/edit/job/${encodeURIComponent(id)}/cancel`, { method: "POST" }),
  async *send(name, message, extra) {
    const res = await rawFetch(`${API_ROOT}/chat/${encodeURIComponent(name)}/send`, {
      method: "POST",
      headers: { "Content-Type": "application/json", Accept: "text/event-stream" },
      body: JSON.stringify({ message, ...(extra || {}) }),
    });
    yield* readSSE(res);
  },
});
