// Okna i pliki w rdzeniu: stos otwartych okien edytora i akcje pliku w wiadomości (MEDIA:).
// Otwarte okna jedno na drugim (edytor → ujęcie): Escape zamyka tylko to na wierzchu.
const MODAL_STACK = [];

// Akcje pliku w wiadomości: „Odpal” (HTML w nowej karcie), folder w Eksploratorze albo ścieżka, obraz do schowka.
function FileActions({ file }) {
  const host = useHost();
  const [note, setNote] = useState(null);
  const say = (text, bad) => { setNote({ text, bad }); setTimeout(() => setNote(null), bad ? 6000 : 3500); };
  const run = (fn, okText) => async (e) => {
    e.stopPropagation();
    try { await fn(); if (okText) say(okText); } catch (err) { say(err.message || String(err), true); }
  };
  const copy = run(() => copyText(hostPathOf(file.path, host)), L("Ścieżka skopiowana", "Path copied"));
  return html`<span class="thq-file-acts is-compact">
    ${file.kind === "html" && html`<button type="button" class="thq-act-btn is-run" onClick=${run(() => openSite(file.path))}
      title=${L("Otwórz stronę w nowej karcie przeglądarki", "Open the page in a new browser tab")}>▶ ${L("Odpal", "Run")}</button>`}
    ${host.explorer
      ? html`<button type="button" class="thq-act-btn" onClick=${run(() => api.reveal(file.path), L("Otwieram Eksplorator…", "Opening Explorer…"))}
          title=${hostPathOf(file.path, host)}>${L("Pokaż w folderze", "Show in folder")}</button>`
      : html`<button type="button" class="thq-act-btn" onClick=${copy} title=${hostPathOf(file.path, host)}>${L("Kopiuj ścieżkę", "Copy path")}</button>`}
    ${file.kind === "image" && html`<button type="button" class="thq-act-btn" onClick=${run(() => copyImage(file), L("Obraz w schowku: wklej go w czacie", "Image copied: paste it into a chat"))}
      title=${L("Skopiuj obraz do schowka", "Copy the image to the clipboard")}>${L("Kopiuj obraz", "Copy image")}</button>`}
    ${note && html`<span class=${cx("thq-act-note", note.bad && "is-bad")} role="status">${note.text}</span>`}
  </span>`;
}

// Plik w wiadomości (MEDIA: od agenta, 📎 od Ciebie): obraz jako miniatura, inny plik jako nazwa z akcjami.
function MediaFile({ path }) {
  const open = React.useContext(FileCtx);
  const f = fileFromPath(path);
  const [url, setUrl] = useState(null);
  const [bad, setBad] = useState(false);
  useEffect(() => {
    if (f.kind !== "image") return undefined;
    let alive = true, made = null;
    api.fileBlob(path).then((b) => { if (alive) { made = URL.createObjectURL(b); setUrl(made); } }).catch(() => alive && setBad(true));
    return () => { alive = false; if (made) URL.revokeObjectURL(made); };
  }, [path]);
  if (bad) return html`<span class="thq-media-file is-bad" title=${path}>${f.name} · ${L("poza katalogami floty albo nie istnieje", "outside fleet folders or missing")}</span>`;
  if (f.kind === "image") {
    return html`<button type="button" class="thq-media-img" onClick=${() => open && open(f)} title=${`${f.name} · ${L("kliknij: podgląd, kopiuj, pobierz", "click: preview, copy, download")}`}>
      ${url ? html`<img src=${url} alt=${f.name}/>` : html`<span class="thq-muted">${f.name}</span>`}</button>`;
  }
  return html`<span class="thq-media-file"><button type="button" class="thq-pathlink" onClick=${() => open && open(f)}>${f.name}</button>
    <${FileActions} file=${f}/></span>`;
}

