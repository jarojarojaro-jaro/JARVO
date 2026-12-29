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

// Trasy edytora podają błąd jednym zdaniem „po polsku / in English”: zostaje połowa w języku panelu.
function edBlad(tekst) {
  const [pl, en, ...reszta] = String(tekst || "").split(" / ");
  return en && !reszta.length ? L(pl, en) : String(tekst || "");
}
// POST z JSON-em do trasy edytora; `jak` to sposób odczytu odpowiedzi: "json" albo "blob". Błąd niesie `status`.
async function edytorPost(trasa, dane, jak = "json", init = {}) {
  try {
    return await (await rawFetch(`${API_ROOT}/edit/${trasa}`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(dane), ...init }))[jak]();
  } catch (e) { e.message = e instanceof TypeError ? T("blad.siec") : edBlad(e.message); throw e; }   // TypeError: brak łącza
}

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
  editDzwiek: (path, id) => edytorPost("dzwiek", { path, id }),
  editMuzyka: () => jsonFetch(`${API_ROOT}/edit/muzyka`),
  editWyodrebnij: (path, src) => edytorPost("wyodrebnij", { path, src }),
  // strona koloru (hq/plugin/plugin_api.py „edytor: strona koloru”): klatki i scopes po grade, przybliżenie podglądu,
  // pomiar, Auto, dopasowanie ujęć i nauka looku (kolor.py Wideografa)
  editKolorLooki: () => jsonFetch(`${API_ROOT}/edit/kolor-looki`),
  editKolorKlatka: (body) => edytorPost("kolor-klatka", body, "blob"),
  editKolorScopes: (body) => edytorPost("kolor-scopes", body, "blob"),
  editKolorPrzyblizenie: (grade) => edytorPost("kolor-przyblizenie", { grade }),
  editKolorPomiar: (body) => edytorPost("kolor-pomiar", body),
  editKolorAuto: (body) => edytorPost("kolor-auto", body),
  editKolorDopasuj: (body) => edytorPost("kolor-dopasuj", body),
  editKolorNaucz: (body) => edytorPost("kolor-naucz", body),
  // czysty głos klipu albo audio: tło nagrania i poziom „Auto”, odsłuch 8 s po czyszczeniu (edytor.glos_filter)
  editGlosTlo: (src, inn, out) => edytorPost("glos-tlo", { src, in: inn, out }),
  editGlosProbka: (src, inn, out, voice, od) => edytorPost("glos-probka", { src, in: inn, out, voice, od }, "blob"),
  editLektor: (path, text, glos, tempo) => edytorPost("lektor", { path, text, glos, tempo }),
  // poziom klucza ściszania co 50 ms (podgląd muzyki pod mową) i rola długiego pliku bez podpowiedzi w nazwie (VAD)
  editKlucz: (src) => jsonFetch(`${API_ROOT}/edit/klucz?path=${encodeURIComponent(src)}`),
  editRola: (src, od) => jsonFetch(`${API_ROOT}/edit/rola?path=${encodeURIComponent(src)}&od=${encodeURIComponent(od || 0)}`),
  // efekt liczony kodem na CPU (earshot, projekt.py efekt): opis pliku w dzwieki/ i szczyt efektu (s od początku)
  editEfekt: (path, rodzaj, dlugosc, ziarno) => edytorPost("efekt", { path, rodzaj, dlugosc, ziarno }),
  editNagranie: (path, blob) => edytorPost("nagranie", null, "json", { headers: { "Content-Type": "application/octet-stream", "X-Film-Path": encodeURIComponent(path) }, body: blob }),
  async editSave(path, project, base, force) {
    const body = JSON.stringify({ path, project, base, force: !!force });
    // zapis kończy się także po zamknięciu karty; przeglądarka pozwala na to żądaniom do 64 KB
    try { return await edytorPost("save", null, "json", { body, keepalive: new Blob([body]).size < 60000 }); }
    catch (e) { e.conflict = e.status === 409; throw e; }
  },
  editStamp: (path) => jsonFetch(`${API_ROOT}/edit/stamp?path=${encodeURIComponent(path)}`),
  // fragmenty przed i po jednej zmiany Wideografa (podgląd Przed/Po): /edit/info daje listę zmian bez nich
  editZmianaStany: (path, id) => jsonFetch(`${API_ROOT}/edit/zmiana?path=${encodeURIComponent(path)}&id=${encodeURIComponent(id)}`),
  // recenzja zmiany Wideografa: zostaw / popraw / odrzuc (edytor.recenzja_decyzja)
  editZmiana: (path, id, decyzja, notatka) => edytorPost("zmiana", { path, id, decyzja, notatka: notatka || "" }),
  editExport: (path, project, texts, karaoke, typo) => edytorPost("export", { path, project, texts, karaoke: karaoke || {}, typo: typo || {} }),
  // przekazanie do programów montażowych (47-nle.js): plik obok filmu albo folder <film>-nle/; błąd niesie kod odpowiedzi
  editNle: (path, project, format, kopie) => edytorPost("nle", { path, project, format, kopie: !!kopie }),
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
  editUjecie: (path, id, wartosci) => edytorPost("ujecie", { path, id, wartosci }),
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
