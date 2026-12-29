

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

    def zwez(self, szerokosc):                     # okno węższe: terminal zawija wiersze, które się nie mieszczą
        self.ustaw(szerokosc)
        nowe = []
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
    assert len(t.wiersze) == 1 and " 10%" in t.wiersze[0]
    for szerokosc in (30, 17, 120, 45):
        t.zwez(szerokosc)
        p.ostatni = 0
        p.dodaj(1_000_000)
        assert len(t.wiersze) == 1 and len(t.wiersze[0]) < szerokosc, t.wiersze
    p.koniec()
    assert t.wiersze[0].startswith("  narzędzie-o-dość-długiej") and t.wiersze[1:] == [""]
