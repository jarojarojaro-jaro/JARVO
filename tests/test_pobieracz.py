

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
