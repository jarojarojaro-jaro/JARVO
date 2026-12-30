

def test_zamiana_katalogu_ponawia_na_windows(tmp_path, monkeypatch):
    """Antywirus Windows trzyma świeże pliki: os.replace daje PermissionError kilka razy, potem przechodzi."""
    import jarvo.pobieracz as pb
    proby = []
    prawdziwy = pb.os.replace

    def replace(z, na):
        proby.append(1)
        if len(proby) < 3:
            raise PermissionError(5, "Odmowa dostępu")
        prawdziwy(z, na)
    monkeypatch.setattr(pb.os, "replace", replace)
    monkeypatch.setattr(pb.os, "name", "nt")
    monkeypatch.setattr(pb.time, "sleep", lambda s: None)
    (tmp_path / "a.new").mkdir()
    pb._zamien(tmp_path / "a.new", tmp_path / "a")
    assert (tmp_path / "a").is_dir() and len(proby) == 3


class _Terminal:
    """Terminal o zmiennej szerokości: wykonuje \\r, \\n, zawijanie, kursor w górę i czyszczenie do końca ekranu."""

    def __init__(self, szerokosc):
        self.ustaw(szerokosc)
        self.wiersze, self.w, self.k = [""], 0, 0

    def ustaw(self, szerokosc):
        self.szerokosc = szerokosc

    def isatty(self):
        return True

    def flush(self):
        pass

    def zwez(self, szerokosc, *, zawijaj=True):
        self.ustaw(szerokosc)
        nowe = []
        if not zawijaj:                          # np. xterm.js domyślnie ucina aktywny wiersz
            self.wiersze[self.w] = self.wiersze[self.w][:szerokosc]
        for w in self.wiersze:
            nowe += [w[i:i + szerokosc] for i in range(0, max(len(w), 1), szerokosc)]
        self.wiersze, self.w, self.k = nowe, len(nowe) - 1, len(nowe[-1])

    def write(self, tekst):
        import re
        for czesc in re.findall(r"\x1b\[\d*[AJ]|[^\x1b]", tekst, re.S):
            if czesc.endswith("A") and czesc.startswith("\x1b"):
                self.w = max(self.w - int(czesc[2:-1]), 0)
            elif czesc == "\x1b[J":
                self.wiersze = self.wiersze[:self.w] + [self.wiersze[self.w][:self.k]]
            elif czesc == "\r":
                self.k = 0
            elif czesc == "\n":
                self.w, self.k = self.w + 1, 0
                self.wiersze += [""] * (self.w + 1 - len(self.wiersze))
            else:
                if self.k == self.szerokosc:
                    self.write("\n")
                w = self.wiersze[self.w].ljust(self.k)
                self.wiersze[self.w] = w[:self.k] + czesc + w[self.k + 1:]
                self.k += 1


def test_pasek_rysuje_sie_czysto_po_zmianie_szerokosci_okna(monkeypatch):
    import jarvo.pobieracz as pb
    t = _Terminal(100)
    monkeypatch.setattr(pb, "_szerokosc", lambda _w: t.szerokosc)
    monkeypatch.setattr(pb, "_ansi", lambda _w: True)
    p = pb._Pasek("narzędzie-o-dość-długiej-nazwie", 10_000_000, wyjscie=t)
    p.dodaj(1_000_000)
    assert " 10%" in t.wiersze[0] and t.wiersze[1:] == [""]
    for szerokosc in (30, 17, 120, 45):
        t.zwez(szerokosc)
        p.ostatni = 0
        p.dodaj(1_000_000)
        assert 0 < len(t.wiersze[0]) < szerokosc and t.wiersze[1:] == [""], t.wiersze
    p.koniec()
    assert t.wiersze[0].startswith("  narzędzie-o-dość-długiej") and t.wiersze[1:] == [""]


def test_pasek_nie_kasuje_kroku_gdy_terminal_ucina_aktywny_wiersz(monkeypatch):
    import jarvo.pobieracz as pb
    t = _Terminal(100)
    monkeypatch.setattr(pb, "_szerokosc", lambda _w: t.szerokosc)
    monkeypatch.setattr(pb, "_ansi", lambda _w: True)
    t.write("3/15  uv\n")
    p = pb._Pasek("uv 0.10.22", 10_000_000, wyjscie=t)
    p.dodaj(1_000_000)
    t.zwez(25, zawijaj=False)
    p.ostatni = 0
    p.dodaj(1_000_000)
    assert t.wiersze[0] == "3/15  uv" and " 20%" in t.wiersze[1] and t.wiersze[2:] == [""]
    t.zwez(100, zawijaj=False)
    p.koniec()
    t.write("BŁĄD\n")
    assert t.wiersze[0] == "3/15  uv" and t.wiersze[2:] == ["BŁĄD", ""]


def test_za_duza_czesc_nie_odbiera_kolejnych_wznowien(tmp_path, monkeypatch):
    import hashlib
    import http.server
    import threading

    import jarvo.pobieracz as pb
    dane = b"abcdef"
    (tmp_path / "plik.czesc").write_bytes(b"uszkodzona czesc")
    od = []

    class Serwer(http.server.BaseHTTPRequestHandler):
        def do_GET(self):  # noqa: N802
            poczatek = int(self.headers.get("Range", "bytes=0-")[6:-1])
            od.append(poczatek)
            self.send_response(206 if poczatek else 200)
            self.send_header("Content-Length", str(len(dane) - poczatek))
            self.end_headers()
            self.wfile.write(dane[poczatek:poczatek + 1])

        def log_message(self, *_a):
            pass

    monkeypatch.setattr(pb.time, "sleep", lambda _s: None)
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Serwer) as s:
        threading.Thread(target=s.serve_forever, daemon=True).start()
        try:
            p = pb.pobierz(f"http://127.0.0.1:{s.server_port}/plik", tmp_path / "plik", hashlib.sha256(dane).hexdigest(),
                           len(dane), proby=2, pasek=False)
        finally:
            s.shutdown()
    assert od == list(range(len(dane))) and p.read_bytes() == dane


def test_serwer_bez_wznawiania_ktory_ciagle_zrywa_konczy_sie_bledem(tmp_path, monkeypatch):
    """Serwer odpowiada zawsze od zera i zrywa raz dalej, raz bliżej: porównanie z poprzednią próbą brało to za postęp
    i pobieranie nie miało końca."""
    import http.server
    import threading

    import pytest

    import jarvo.pobieracz as pb
    proby = []

    class Zrywa(http.server.BaseHTTPRequestHandler):
        def do_GET(self):  # noqa: N802
            proby.append(1)
            if len(proby) > 60:
                self.send_error(404)                    # koniec próby, gdyby pobieranie nie miało końca
                return
            self.send_response(200)
            self.send_header("Content-Length", "1000000")
            self.end_headers()
            self.wfile.write(b"x" * (400_000 if len(proby) % 2 else 350_000))

        def log_message(self, *_a):
            pass
    monkeypatch.setattr(pb.time, "sleep", lambda _s: None)
    s = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Zrywa)
    threading.Thread(target=s.serve_forever, daemon=True).start()
    try:
        with pytest.raises(pb.BladPobierania, match="nie udało się pobrać"):
            pb.pobierz(f"http://127.0.0.1:{s.server_port}/plik", tmp_path / "plik", "0" * 64, 1_000_000, pasek=False)
    finally:
        s.shutdown()
        s.server_close()
    assert len(proby) == 8                              # jedna z postępem i siedem bez
