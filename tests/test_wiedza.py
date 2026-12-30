"""Skarbiec wiedzy (wiedza/wiedza.py): zasiew z fleet.json, indeks FTS5 po polsku, linki, lint, szkice, orzeczenia,
punkty zapisu git, bezpieczeństwo ścieżek, graf, przenośność (LF, UTF-8, zajęte pliki, nazwy na Windows, NFC na macOS),
klucze notatek (.klucze.json: szukanie, indeks przyrostowo, nadrabianie)."""
import json
import os
import re
import shutil
import sqlite3
import subprocess
import sys
import types
import unicodedata
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "wiedza"))
import wiedza as w  # noqa: E402

FLEET = {"orchestrator": "jarvo", "agents": [
    {"name": "jarvo", "short": "Jarvo", "title": "Main Judge", "emoji": "🛰️", "kind": "orchestrator", "description": "Main Judge floty.",
     "room": "bridge", "label": "Mostek", "telegram_topic": "general", "autonomy_max": "A1",
     "skills": [{"name": "intake", "description": "Intake: rozumie zlecenie."}], "scripts": ["patrol.py"]},
    {"name": "jarvo-web", "short": "Web", "title": "Web Senior Dev", "emoji": "🌐", "kind": "specialist", "description": "Strony i SEO.",
     "room": "devlab", "label": "Pracownia webowa", "telegram_topic": "web", "autonomy_max": "A1",
     "skills": [{"name": "nowa-strona", "description": "Nowa strona: od briefu do wdrożenia."}], "external_skills": ["gsap", "seo-audit"],
     "scripts": ["audit.sh", "seo_check.py"], "mcp": [{"name": "inspo", "tools": ["recommend", "search_screens"]}]},
    {"name": "jarvo-lowca", "short": "Łowca", "title": "Łowca leadów", "emoji": "🎯", "kind": "specialist", "description": "Leady B2B.",
     "room": "radar", "label": "Radar", "telegram_topic": "lowca", "autonomy_max": "A1", "skills": [], "scripts": ["krs.py"]},
]}
GIT = shutil.which("git") is not None


def notatka(sk, rel, tytul, tresc, typ="fakt", zrodlo="karta t_1", linki=(), **fm):
    front = {"typ": typ, "tagi": ["test"], "utworzono": "2026-09-30", "zmieniono": "2026-09-30", "status": "aktualna", "zrodlo": zrodlo, **fm}
    pow = "\n".join(f"- [[{l}]]" for l in linki)
    sk.zapisz_plik(rel, w.sklej(front, f"# {tytul}\n\n**{tresc}**\n\n## Powiązane\n{pow}\n"))


@pytest.fixture
def skarbiec(tmp_path, monkeypatch):
    monkeypatch.setenv("WIEDZA_DZIS", "2026-09-30")
    root = tmp_path / "knowledge"
    (root / "brands" / "acme").mkdir(parents=True)
    (root / "brands" / "acme" / "BRAND.md").write_text("# Acme\nKolory: czerwony.\n", encoding="utf-8")
    (root / "user").mkdir()
    (root / "user" / "USER.md").write_text("# Użytkownik\nMiki prowadzi agencję.\n", encoding="utf-8")
    docs = tmp_path / "docs"
    docs.mkdir()
    (docs / "PLAN.md").write_text("# Plan\nTreść.\n", encoding="utf-8")
    fleet = tmp_path / "fleet.json"
    fleet.write_text(json.dumps(FLEET, ensure_ascii=False), encoding="utf-8")
    assert w.main(["--skarbiec", str(root), "--stan", str(tmp_path / "state"), "zasiej", "--fleet", str(fleet), "--docs", str(docs)]) == 0
    return w.Skarbiec(root, tmp_path / "state")


def test_zasiew_huby_orzeczenia_docs_git(skarbiec, tmp_path):
    sk = skarbiec
    huby = {p.name for p in sk.root.rglob("_hub-*.md")}
    assert huby == {"_hub-skarbiec.md", "_hub-agenci.md", "_hub-projekty.md", "_hub-marki.md", "_hub-inspiracje.md", "_hub-ty.md",
                    "_hub-podmioty.md", "_hub-pojecia.md", "_hub-orzeczenia.md", "_hub-rozmowy.md", "_hub-briefy.md", "_hub-bledy.md",
                    "_hub-jarvo.md", "_hub-archiwum.md", "_hub-web.md", "_hub-łowca.md", "_hub-tematy.md"}
    # dwa `_hub-jarvo` (hub tożsamości `jarvo/` i hub agenta `agenci/jarvo/`): linki zawsze pełną ścieżką
    assert (sk.root / "jarvo/_hub-jarvo.md").is_file() and (sk.root / "agenci/jarvo/_hub-jarvo.md").is_file()
    hub = (sk.root / "agenci/jarvo-web/_hub-web.md").read_text(encoding="utf-8")
    assert "[[fleet/skille/nowa-strona|nowa-strona]]: Nowa strona: od briefu do wdrożenia." in hub
    assert "skille zewnętrzne (2): `gsap`, `seo-audit`" in hub
    assert "- serwery MCP: `inspo` (recommend, search_screens)" in hub
    assert "[[orzeczenia/web|Orzeczenia: Web]]" in hub and "<!-- Jarvo:GEN lista -->" in hub
    assert (sk.root / "orzeczenia/łowca.md").exists() and (sk.root / "orzeczenia/wszyscy.md").exists()
    assert (sk.root / "zrodla/jarvo-repo/PLAN.md").exists() and (sk.root / "SCHEMA.md").exists() and (sk.root / "LINT.md").exists()
    meta = json.loads((tmp_path / "state" / "wiedza-agenci.json").read_text(encoding="utf-8"))
    assert meta["jarvo-lowca"] == {"hub": "agenci/jarvo-lowca/_hub-łowca", "orzeczenia": "orzeczenia/łowca", "short": "Łowca",
                                   "title": "Łowca leadów", "opis": "Leady B2B."}
    index = (sk.root / "INDEX.md").read_text(encoding="utf-8")
    assert "[[agenci/jarvo-web/_hub-web|🌐 Web (jarvo-web)]]" in index and "[[user/USER|Użytkownik]]" in index
    assert "## [2026-09-30] zasiew |" in (sk.root / "LOG.md").read_text(encoding="utf-8")
    assert (sk.root / ".git").exists() == GIT


def test_zasiew_kopii_repo_linki_z_hubow_skilli_i_graf(tmp_path, monkeypatch):
    monkeypatch.setenv("WIEDZA_DZIS", "2026-09-30")
    root, stan = tmp_path / "knowledge", tmp_path / "state"
    repo = tmp_path / "repo"
    pliki = {"profiles/jarvo-web/SOUL.md": "# Web\n\n## Misja\nStrony.\n", "profiles/jarvo-web/CHANGELOG.md": "# Changelog\n",
             "profiles/jarvo-web/skills/web/nowa-strona/references/seo.md": "# SEO\n\nMeta i sitemap.\n",
             "vendor/zrodla.md": "# Źródła zewnętrzne\n\n| a | b |\n", "inne/pominiete.md": "# x\n"}
    for rel, tresc in pliki.items():
        (repo / rel).parent.mkdir(parents=True, exist_ok=True)
        (repo / rel).write_text(tresc, encoding="utf-8")
    fleet = json.loads(json.dumps(FLEET))
    web = fleet["agents"][1]
    web["skills"][0].update(path="profiles/jarvo-web/skills/web/nowa-strona/SKILL.md", references=["seo", "brak-w-kopii"])
    web["mcp"][0]["trust"] = "full"
    web.update(env=["INSPO_TOKEN"], tools=["lighthouse"], evals=[{"id": "web-new-site", "type": "in_scope"}])
    (tmp_path / "fleet.json").write_text(json.dumps(fleet, ensure_ascii=False), encoding="utf-8")
    argv = ["--skarbiec", str(root), "--stan", str(stan), "zasiej", "--fleet", str(tmp_path / "fleet.json"), "--repo", str(repo)]
    assert w.main(argv) == 0
    lustro = root / "zrodla/jarvo-repo"
    assert (lustro / "profiles/jarvo-web/SOUL.md").exists() and (lustro / "vendor/zrodla.md").exists()
    assert not (lustro / "inne").exists()                              # tylko profile, shared i vendor
    hub = (root / "agenci/jarvo-web/_hub-web.md").read_text(encoding="utf-8")
    assert "- serwery MCP: `inspo` (trust: full · recommend, search_screens)" in hub
    assert "- zmienne środowiska (same nazwy, wartości w .env): `INSPO_TOKEN`" in hub
    assert "- narzędzia (toolbox.yaml, 1): `lighthouse`" in hub and "- evals (1): `web-new-site`" in hub
    assert ("- z repo: [[zrodla/jarvo-repo/profiles/jarvo-web/SOUL|postać (SOUL)]] · "
            "[[zrodla/jarvo-repo/profiles/jarvo-web/CHANGELOG|wszystkie zmiany]]") in hub
    skill = (root / "fleet/skille/nowa-strona.md").read_text(encoding="utf-8")
    assert ("- materiały (references): [[zrodla/jarvo-repo/profiles/jarvo-web/skills/web/nowa-strona/references/seo|seo]]"
            in skill) and "brak-w-kopii" not in skill
    assert "[[zrodla/jarvo-repo/vendor/zrodla|Źródła zewnętrzne]]" in (root / "_hub-skarbiec.md").read_text(encoding="utf-8")
    sk = w.Skarbiec(root, stan)
    ix = w.Indeks(sk)
    ix.odswiez()
    graf = ix.graf()
    ids = {n["id"] for n in graf["wezly"]}
    assert "zrodla/jarvo-repo/profiles/jarvo-web/SOUL" in ids and not any(i.startswith("skrzynka/") for i in ids)
    assert any(l["z"] == "fleet/skille/nowa-strona" and l["do"].endswith("references/seo") for l in graf["linki"])
    assert w.lint(sk, ix)["bledy"] == []
    # plik usunięty z repo znika z kopii, zmieniony jest nadpisany
    (repo / "profiles/jarvo-web/skills/web/nowa-strona/references/seo.md").unlink()
    (repo / "profiles/jarvo-web/SOUL.md").write_text("# Web\n\nNowe zasady.\n", encoding="utf-8")
    assert w.main(argv) == 0
    assert not (lustro / "profiles/jarvo-web/skills").exists()
    assert "Nowe zasady" in (lustro / "profiles/jarvo-web/SOUL.md").read_text(encoding="utf-8")
    assert "materiały" not in (root / "fleet/skille/nowa-strona.md").read_text(encoding="utf-8")


def test_ponowny_zasiew_zachowuje_reczna_czesc_i_odswieza_blok(skarbiec, tmp_path):
    sk = skarbiec
    p = sk.root / "agenci/jarvo-web/_hub-web.md"
    p.write_text(p.read_text(encoding="utf-8").replace("## Powiązane", "Ręczna uwaga o Webie.\n\n## Powiązane"), encoding="utf-8")
    fleet = json.loads((tmp_path / "fleet.json").read_text(encoding="utf-8"))
    fleet["agents"][1]["skills"].append({"name": "seo", "description": "SEO techniczne."})
    (tmp_path / "fleet.json").write_text(json.dumps(fleet, ensure_ascii=False), encoding="utf-8")
    assert w.main(["--skarbiec", str(sk.root), "--stan", str(tmp_path / "state"), "zasiej", "--fleet", str(tmp_path / "fleet.json")]) == 0
    hub = p.read_text(encoding="utf-8")
    assert "Ręczna uwaga o Webie." in hub and "[[fleet/skille/seo|seo]]: SEO techniczne." in hub and hub.count("<!-- Jarvo:GEN fleet -->") == 1
    (tmp_path / "docs" / "PLAN.md").unlink()                                  # dokument usunięty z repo znika z lustra
    (tmp_path / "docs" / "NOWY.md").write_text("# Nowy\n", encoding="utf-8")
    assert w.main(["--skarbiec", str(sk.root), "--stan", str(tmp_path / "state"), "zasiej", "--docs", str(tmp_path / "docs")]) == 0
    lustro = {x.name for x in (sk.root / "zrodla" / "jarvo-repo").glob("*.md")}
    assert "NOWY.md" in lustro and "PLAN.md" not in lustro


def test_opis_agenta_w_hubie_idzie_za_fleet_yaml(skarbiec, tmp_path):
    """Opis agenta (pogrubiony akapit huba) odświeża się z fleet.yaml przy zasiewie, chyba że człowiek go zmienił."""
    sk = skarbiec
    zasiew = ["--skarbiec", str(sk.root), "--stan", str(tmp_path / "state"), "zasiej", "--fleet", str(tmp_path / "fleet.json")]
    fleet = json.loads((tmp_path / "fleet.json").read_text(encoding="utf-8"))
    fleet["agents"][1]["description"] = "Strony i SEO techniczne, bez researchu rynku."
    (tmp_path / "fleet.json").write_text(json.dumps(fleet, ensure_ascii=False), encoding="utf-8")
    assert w.main(zasiew) == 0
    web = sk.root / "agenci/jarvo-web/_hub-web.md"
    assert "**Strony i SEO techniczne, bez researchu rynku.**" in web.read_text(encoding="utf-8")
    web.write_text(web.read_text(encoding="utf-8").replace("**Strony i SEO techniczne, bez researchu rynku.**",
                                                            "**Mój opis Weba.**"), encoding="utf-8")
    fleet["agents"][1]["description"] = "Jeszcze inny opis."
    (tmp_path / "fleet.json").write_text(json.dumps(fleet, ensure_ascii=False), encoding="utf-8")
    assert w.main(zasiew) == 0
    hub = web.read_text(encoding="utf-8")
    assert "**Mój opis Weba.**" in hub and "Jeszcze inny opis" not in hub                  # ręczna zmiana zostaje


def test_skarbiec_idzie_za_kodem_zmiany_i_nieaktualne_skrypty(skarbiec, tmp_path):
    """Hub agenta pokazuje ostatnie zmiany z CHANGELOG-u; lint wskazuje notatki floty z odwołaniem do skryptu,
    którego nie ma już w repo (notatki o klientach nie są sprawdzane)."""
    sk = skarbiec
    fleet = json.loads((tmp_path / "fleet.json").read_text(encoding="utf-8"))
    fleet["agents"][1]["changes_section"] = "Niewydane"
    fleet["agents"][1]["changes"] = ["Bramka jakości liczona skryptem."]
    fleet["repo_scripts"] = ["odcisk.py"]
    (tmp_path / "fleet.json").write_text(json.dumps(fleet, ensure_ascii=False), encoding="utf-8")
    assert w.main(["--skarbiec", str(sk.root), "--stan", str(tmp_path / "state"), "zasiej", "--fleet", str(tmp_path / "fleet.json")]) == 0
    hub = (sk.root / "agenci/jarvo-web/_hub-web.md").read_text(encoding="utf-8")
    assert "- ostatnie zmiany (CHANGELOG profilu, Niewydane):\n  - Bramka jakości liczona skryptem." in hub
    notatka(sk, "agenci/jarvo-web/audyt skryptem", "Audyt skryptem", "Audyt robi `audit.sh`, a zgody `scripts/odcisk.py --sprawdz`.",
            linki=["agenci/jarvo-web/_hub-web", "pojecia/_hub-pojecia"])
    notatka(sk, "agenci/jarvo-web/stary audyt", "Stary audyt", "Audyt robi `$HERMES_HOME/scripts/stary_audyt.py`.",
            linki=["agenci/jarvo-web/_hub-web", "pojecia/_hub-pojecia"])
    notatka(sk, "projekty/sklep klienta", "Sklep klienta", "Klient ma `manage.py` w Django.", typ="projekt",
            linki=["projekty/_hub-projekty", "pojecia/_hub-pojecia"])
    ix = w.Indeks(sk)
    raport = w.lint(sk, ix)
    ix.zamknij()
    nieaktualne = [o for o in raport["ostrzezenia"] if "nieaktualna wobec repo" in o]
    assert nieaktualne == ["nieaktualna wobec repo: skryptu `stary_audyt.py` nie ma we flocie: [[agenci/jarvo-web/stary audyt]]"]


def test_szukaj_po_polsku_bez_ogonkow_i_krok_po_linkach(skarbiec):
    sk = skarbiec
    notatka(sk, "agenci/jarvo-web/lighthouse tylko w chromium", "Lighthouse tylko w Chromium",
            "Wydajność strony mierzymy Chromium, bo Lightpanda nie renderuje WebGL.", linki=["agenci/jarvo-web/_hub-web", "pojecia/_hub-pojecia"])
    notatka(sk, "pojecia/audyt strony", "Audyt strony", "Audyt strony to Lighthouse, axe i linkinator.", typ="pojecie",
            linki=["pojecia/_hub-pojecia", "agenci/jarvo-web/lighthouse tylko w chromium"])
    notatka(sk, "brands/acme/ton marki", "Ton marki Acme", "Acme mówi krótko i po ludzku.", zrodlo="rozmowa 2026-09-30 jarvo-studio")
    w.dodaj_orzeczenie(sk, "marki/acme", "Przyciski zawsze zaokrąglone", "rozmowa HQ")
    ix = w.Indeks(sk)
    ix.odswiez()
    wyn = ix.szukaj("wydajnosc strony")
    assert wyn and wyn[0]["sciezka"] == "agenci/jarvo-web/lighthouse tylko w chromium"
    assert [r["sciezka"] for r in ix.szukaj("audyt", folder="pojecia")] == ["pojecia/audyt strony"]
    marka = ix.szukaj("Acme")
    assert "brands/acme/ton marki" in [r["sciezka"] for r in marka] and "orzeczenia/marki/acme" in [r["sciezka"] for r in marka]
    assert ix.szukaj("") == [] and ix.szukaj("i a w") == []
    assert not [r for r in ix.szukaj("Plan treść") if r["sciezka"].startswith("zrodla/")]        # źródła poza domyślnym wyszukiwaniem
    assert [r for r in ix.szukaj("Plan treść", zrodla=True) if r["sciezka"] == "zrodla/jarvo-repo/PLAN"]
    assert sk.rozwiaz("audyt strony") == "pojecia/audyt strony" and sk.rozwiaz("nie ma takiej") is None   # jak w Obsidianie: sama nazwa
    ix.zamknij()


@pytest.mark.parametrize("pytanie, termin", [("lodz", "Łódź"), ("shipping", "shipping")])
def test_folder_i_marka_przed_limitem_oraz_link_po_przypomnieniu(skarbiec, pytanie, termin):
    sk = skarbiec
    ix = w.Indeks(sk)
    try:
        for i in range(10):
            notatka(sk, f"brands/beta/{i}", pytanie, pytanie)
        notatka(sk, "brands/acme/cel", "Cel", "Destination")
        ix.odswiez()
        notatka(sk, "brands/acme/start", "Start", f"Destination: {termin}", linki=["brands/acme/cel"])
        ix.db.execute("DELETE FROM meta WHERE klucz = 'odswiezono'")
        ix.odswiez_przed_tura()
        assert ix.szukaj(pytanie, limit=1, folder="brands/acme")[0]["sciezka"] == "brands/acme/start"
        assert not ix.szukaj(pytanie, folder="brands/acme", zakres=("brands/beta/",))
        assert ix.szukaj(pytanie, folder="brands", zakres=("brands/acme/",))[0]["sciezka"] == "brands/acme/start"
        ix.odswiez()
        assert ("brands/acme/start", "brands/acme/cel", 1) in {(r["z"], r["do_"], r["rozwiazany"]) for r in ix.linki()}
    finally:
        ix.zamknij()


@pytest.mark.parametrize("pytanie, awaria", [("Jaki kolor atlasu?", "Błąd atlasu"), ("What color is atlas?", "Atlas failed")])
def test_przypomnienie_nie_przywraca_wycofanych_faktow_ani_dziennika(tmp_path, pytanie, awaria):
    sk = w.Skarbiec(tmp_path / "atlas", tmp_path / "stan")
    sk.root.mkdir()
    ix = w.Indeks(sk)
    try:
        for i, status in enumerate(("sprzeczna", "do-sprawdzenia", "wycofana", "przestarzala")):
            notatka(sk, f"pojecia/atlas{i}", "Atlas", "Atlas v1", status=status)
        notatka(sk, "tematy/dziennik/atlas", "Atlas", "Atlas v0")
        notatka(sk, "bledy/atlas", "Atlas", "Atlas failed", typ="blad")
        notatka(sk, "user/atlas", "Atlas", "Atlas v2")
        ix.odswiez()
        assert [r["sciezka"] for r in w.notatki_przypomnienia(ix, pytanie)] == ["user/atlas"]
        assert "bledy/atlas" in {r["sciezka"] for r in w.notatki_przypomnienia(ix, awaria)}
        assert "pojecia/atlas0" in {r["sciezka"] for r in ix.szukaj("Atlas", limit=20)}
    finally:
        ix.zamknij()


def test_rownolegle_odswiezenie_nie_gubi_nowej_notatki(skarbiec, monkeypatch):
    pierwszy, drugi = w.Indeks(skarbiec), w.Indeks(skarbiec)
    skan = skarbiec.pliki_ze_stanem
    drugi.db.execute("PRAGMA busy_timeout = 0")
    def skanuj():
        pliki = skan()
        monkeypatch.setattr(skarbiec, "pliki_ze_stanem", skan)
        notatka(skarbiec, "pojecia/dodana", "A new note", "Konwalia", aliasy=["lily of the valley"])
        try:
            drugi.odswiez()
        except sqlite3.OperationalError as e:
            assert e.sqlite_errorcode == sqlite3.SQLITE_BUSY
        return pliki
    try:
        pierwszy.odswiez()
        drugi.odswiez()
        monkeypatch.setattr(skarbiec, "pliki_ze_stanem", skanuj)
        pierwszy.odswiez(pelny=True)
        drugi.odswiez()
        assert drugi.szukaj("Konwalia")[0]["sciezka"] == "pojecia/dodana"
        assert "A new note" in drugi.rozszerz("lily of the valley")
    finally:
        pierwszy.zamknij()
        drugi.zamknij()


def test_linki_w_pamieci_jak_z_dysku_i_bez_przeliczania_bez_zmian(skarbiec):
    """Rozwiązywanie z `mapa()` daje to samo co sprawdzanie dysku; odświeżenie bez zmian nie przelicza linków."""
    sk = skarbiec
    notatka(sk, "pojecia/audyt strony", "Audyt strony", "Audyt to Lighthouse.", typ="pojecie", linki=["pojecia/_hub-pojecia"])
    sk.zapisz_plik("SCHEMA", "# Schemat\n")
    zbior, znane = sk.mapa()
    for cel in ("audyt strony", "pojecia/audyt strony", "/pojecia/audyt strony", "nie ma takiej", "pojecia/nie ma",
                "SCHEMA", "pojecia/audyt strony.md", "pojecia/../pojecia/audyt strony", "brands/_szablon/x", ".git/HEAD"):
        assert sk.rozwiaz(cel, znane, zbior) == sk.rozwiaz(cel), cel
    ix = w.Indeks(sk)
    ix.odswiez()
    ix.db.execute("UPDATE linki SET etykieta = 'znacznik'")                    # bez zmian w skarbcu: tabela linków zostaje
    ix.odswiez()
    assert {r[0] for r in ix.db.execute("SELECT etykieta FROM linki")} == {"znacznik"}
    notatka(sk, "pojecia/nowe", "Nowe", "Nowa notatka.", typ="pojecie", linki=["audyt strony"])
    assert ix.odswiez()["nowe"] == 1
    linki = {(r["z"], r["do_"], r["rozwiazany"]) for r in ix.linki()}
    assert ("pojecia/nowe", "pojecia/audyt strony", 1) in linki and "znacznik" not in {r["etykieta"] for r in ix.linki()}
    notatka(sk, "pojecia/do schematu", "Do schematu", "Link do schematu.", typ="pojecie", linki=["SCHEMA"])
    ix.odswiez()
    assert ("pojecia/do schematu", "SCHEMA", 1) in {(r["z"], r["do_"], r["rozwiazany"]) for r in ix.linki()}
    (sk.root / "SCHEMA.md").unlink()                                           # zniknął tylko plik specjalny: linki od nowa
    assert ix.odswiez()["zmienione"] == 0
    assert ("pojecia/do schematu", "SCHEMA", 0) in {(r["z"], r["do_"], r["rozwiazany"]) for r in ix.linki()}
    for pelny in (False, True):                                                # FTS bez zdublowanych wierszy
        notatka(sk, "pojecia/nowe", "Nowe", f"Zmiana {pelny}.", typ="pojecie")
        ix.odswiez(pelny=pelny)
        assert ix.db.execute("SELECT count(*) FROM fts").fetchone()[0] == len(sk.pliki())
    ix.zamknij()


def test_lint_czysty_i_bledy(skarbiec):
    sk = skarbiec
    ix = w.Indeks(sk)
    r = w.lint(sk, ix)
    assert r["bledy"] == [] and r["ostrzezenia"] == []
    notatka(sk, "pojecia/dobra notatka", "Dobra notatka", "Ma źródło, hub, sąsiada i link do innego folderu.", typ="pojecie",
            linki=["pojecia/_hub-pojecia", "pojecia/druga notatka", "agenci/jarvo-web/_hub-web"])
    notatka(sk, "pojecia/druga notatka", "Druga notatka", "Też dobra. Znacznik panelu `[[zgoda-platnosc: 5 zł | sklep.pl]]` "
            "to nie link (9.12 kontrola liczyła go jako martwy).", typ="pojecie",
            linki=["pojecia/_hub-pojecia", "pojecia/dobra notatka", "user/_hub-ty"])
    r = w.lint(sk, ix)
    assert r["bledy"] == [] and r["ostrzezenia"] == []
    notatka(sk, "pojecia/martwy link", "Martwy link", "Linkuje do niczego.", typ="pojecie", linki=["pojecia/nie ma"])
    notatka(sk, "podmioty/bez zrodla", "Bez źródła", "Nikt nie wie skąd.", typ="podmiot", zrodlo="")
    notatka(sk, "podmioty/z sekretem", "Z sekretem", "klucz sk_live_" + "Q7w" * 8, typ="podmiot")
    notatka(sk, "podmioty/zla data", "Zła data", "Data po amerykańsku.", typ="podmiot", utworzono="09/30/2026")
    notatka(sk, "podmioty/przeterminowana", "Przeterminowana", "Cena z zeszłego roku.", typ="podmiot", wazne_do="2026-01-01")
    notatka(sk, "podmioty/dobra notatka", "Dobra notatka", "Ten sam tytuł co w pojęciach.", typ="podmiot")
    notatka(sk, "podmioty/za dluga", "Za długa", "słowo " * 300, typ="podmiot")
    notatka(sk, "podmioty/zly typ", "Zły typ", "Typ spoza schematu.", typ="ciekawostka")
    r = w.lint(sk, ix)
    b = "\n".join(r["bledy"])
    assert "martwy link `[[pojecia/nie ma]]` w [[pojecia/martwy link]]" in b
    assert "brak źródła (`zrodlo:`): [[podmioty/bez zrodla]]" in b
    assert "sekret w treści (klucz Stripe): [[podmioty/z sekretem]]" in b and "sk_live_Q7w" not in b
    assert "data `utworzono: 09/30/2026` nie jest RRRR-MM-DD" in b
    assert "typ spoza schematu `ciekawostka`" in b
    o = "\n".join(r["ostrzezenia"])
    assert "przeterminowana (`wazne_do: 2026-01-01`): [[podmioty/przeterminowana]]" in o
    assert "duplikat tytułu: [[podmioty/dobra notatka]], [[pojecia/dobra notatka]]" in o
    assert re.search(r"za długa \(30\d słów, limit 250\): \[\[podmioty/za dluga\]\]", o)
    assert "sierota (linkuje tylko lista huba): [[podmioty/bez zrodla]]" in o and "bez linku do huba folderu: [[podmioty/bez zrodla]]" in o
    assert (sk.root / "LINT.md").read_text(encoding="utf-8").startswith("# Lint skarbca (2026-09-30)")
    ix.zamknij()


def test_inspiracje_wlasny_format_w_grafie_i_szukaniu(skarbiec):
    """Własna baza stron referencyjnych Weba (skill inspiracje-stron): karta strony + DESIGN.md z dembrandta bez frontmattera.
    Lint nie zgłasza błędów formatu, szukanie z folder="inspiracje" ją znajduje, hub folderu ją listuje, graf ma węzeł."""
    sk = skarbiec
    hub = (sk.root / "inspiracje/_hub-inspiracje.md").read_text(encoding="utf-8")
    assert "inspiracje-stron" in hub and (sk.root / "inspiracje/strony").is_dir()
    assert "[[inspiracje/_hub-inspiracje|Inspiracje]]" in (sk.root / "_hub-skarbiec.md").read_text(encoding="utf-8")
    karta = "inspiracje/strony/nieruchomosci/domy-przyklad.pl"
    notatka(sk, karta, "domy-przyklad.pl (nieruchomości)", "Biuro nieruchomości: hero ze zdjęciem i wyszukiwarką ofert.",
            typ="zrodlo", zrodlo="https://domy-przyklad.pl", agent="jarvo-web",
            linki=["inspiracje/_hub-inspiracje", f"{karta}/DESIGN", "fleet/lekcje"])
    (sk.root / karta).mkdir()
    (sk.root / karta / "DESIGN.md").write_text("# Design system: domy-przyklad.pl\n\nKolory: #1F3A5F, #F4EFE6.\n", encoding="utf-8")
    ix = w.Indeks(sk)
    r = w.lint(sk, ix)
    assert not [b for b in r["bledy"] if "inspiracje/" in b], r["bledy"]
    assert [x["sciezka"] for x in ix.szukaj("nieruchomości wyszukiwarka", folder="inspiracje")] == [karta]
    w.odswiez_listy_hubow(sk, ix)
    assert f"[[{karta}|" in (sk.root / "inspiracje/_hub-inspiracje.md").read_text(encoding="utf-8")
    assert {"z": karta, "do": "inspiracje/_hub-inspiracje", "auto": False} in ix.graf()["linki"]
    ix.zamknij()


def test_te_same_slowa_w_roznych_sesjach_i_markach(skarbiec):
    def zapisz(sesja, marka):
        return w.zapisz_szkic(skarbiec, "fakt", "Launch", "Plan spotkania", "czat", "jarvo",
                              skad=sesja, marka=marka, temat="Projekt")
    a = zapisz("pierwsza", "sowa")
    assert a == zapisz("pierwsza", "sowa")
    b, c = zapisz("druga", "sowa"), zapisz("druga", "fala")
    assert len({a, b, c}) == 3
    assert skarbiec.wczytaj(b).fm["temat"] == "Projekt"
    assert skarbiec.wczytaj(b).fm["marka"] == "sowa"


def test_szkic_i_odmowy(skarbiec, capsys):
    sk = skarbiec
    rel = w.zapisz_szkic(sk, "fakt", "Lightpanda nie renderuje three.js", "Zrzuty przez Chromium.", "karta t_8f2", "jarvo-web", ["web"], skad="sesja s1")
    assert rel.startswith("skrzynka/2026-09-30-jarvo-web-lightpanda-nie-renderuje-three-js-")
    fm, tresc = w.podziel((sk.root / f"{rel}.md").read_text(encoding="utf-8"))
    assert fm["szkic"] is True and fm["typ"] == "fakt" and fm["zrodlo"] == "karta t_8f2" and fm["tagi"] == ["web"] and tresc.startswith("# Lightpanda")
    with pytest.raises(ValueError, match="sekret"):
        w.zapisz_szkic(sk, "fakt", "Klucz", "AKIA" + "A1B2C3D4E5F6G7H8", "karta", "jarvo-web")
    with pytest.raises(ValueError, match="typ spoza schematu"):
        w.zapisz_szkic(sk, "hub", "X", "Y", "karta", "jarvo-web")
    with pytest.raises(ValueError, match="źródło"):
        w.zapisz_szkic(sk, "fakt", "X", "Y", "", "jarvo-web")
    assert w.main(["--skarbiec", str(sk.root), "--stan", str(sk.stan), "zapisz", "--typ", "fakt", "--tytul", "T", "--tresc", "hasło: tajne123", "--zrodlo", "x"]) == 3
    assert "sekret" in capsys.readouterr().err


@pytest.mark.parametrize("pole", ["zrodlo", "tagi", "linki", "tresc"])
def test_dane_dostepowe_nie_trafiaja_do_szkicu_przez_metadane(skarbiec, pole):
    tekst = "Login (demo) sklep@example.invalid"
    pola = dict(tytul="Cennik", tresc="Grosz taniej.", zrodlo="karta")
    pola[pole] = [tekst] if pole in {"tagi", "linki"} else tekst
    with pytest.raises(ValueError, match="sekret") as blad:
        w.zapisz_szkic(skarbiec, "fakt", **pola)
    assert tekst not in str(blad.value)
    assert not list((skarbiec.root / "skrzynka").glob("*cennik*.md"))


def test_orzeczenie_mapuje_profil_i_zapisuje_punkt(skarbiec):
    sk = skarbiec
    linia = w.dodaj_orzeczenie(sk, "jarvo-web", "W stronach użytkownika nie używaj innerHTML", "rozmowa HQ, karta t_3a1")
    assert linia.startswith("- 2026-09-30 · [web] W stronach użytkownika nie używaj innerHTML. (źródło: rozmowa HQ, karta t_3a1;")
    assert linia in (sk.root / "orzeczenia/web.md").read_text(encoding="utf-8")
    w.dodaj_orzeczenie(sk, "wszyscy", "Odpowiadaj po polsku.", "człowiek")
    assert "[wszyscy] Odpowiadaj po polsku." in (sk.root / "orzeczenia/wszyscy.md").read_text(encoding="utf-8")
    w.dodaj_orzeczenie(sk, "marki/Acme", "Przyciski zaokrąglone", "rozmowa")
    assert (sk.root / "orzeczenia/marki/acme.md").exists()
    with pytest.raises(ValueError):
        w.dodaj_orzeczenie(sk, "web", "x" * 401, "")
    with pytest.raises(ValueError, match="sekret"):
        w.dodaj_orzeczenie(sk, "web", "token: " + "a1b2c3d4" * 3, "")
    assert "## [2026-09-30] orzeczenie | orzeczenia/web" in (sk.root / "LOG.md").read_text(encoding="utf-8")
    if GIT:
        log = subprocess.run(["git", "-C", str(sk.root), "log", "--format=%s"], capture_output=True, text=True,
                             encoding="utf-8").stdout
        assert log.splitlines()[0] == "orzeczenie: acme" and "zasiew skarbca" in log
        assert sk.cofnij().startswith("cofnięto punkt zapisu: orzeczenie: acme")
        assert not (sk.root / "orzeczenia/marki/acme.md").exists()
        w.dodaj_orzeczenie(sk, "jarvo-lowca", "Leady tylko z KRS", "rozmowa")      # opis z „ł” wraca z gita bez zmian
        assert sk.git("log", "-1", "--format=%s").stdout.strip() == "orzeczenie: łowca"
        assert sk.cofnij() == "cofnięto punkt zapisu: orzeczenie: łowca"


def test_czytaj_tylko_w_skarbcu(skarbiec, capsys):
    sk = skarbiec
    with pytest.raises(ValueError):
        sk.plik("../../etc/passwd")
    assert w.main(["--skarbiec", str(sk.root), "--stan", str(sk.stan), "czytaj", "../fleet.json"]) == 2
    assert w.main(["--skarbiec", str(sk.root), "--stan", str(sk.stan), "czytaj", "orzeczenia/web", "--json"]) == 0
    out = json.loads(capsys.readouterr().out)
    assert out["tytul"] == "Orzeczenia: Web" and out["fm"]["typ"] == "orzeczenia"


def test_graf_i_status(skarbiec, capsys):
    sk = skarbiec
    notatka(sk, "pojecia/bramka jakości", "Bramka jakości", "Blokuje przy KRYTYCZNE.", typ="pojecie", linki=["pojecia/_hub-pojecia", "agenci/jarvo-web/_hub-web"])
    assert w.main(["--skarbiec", str(sk.root), "--stan", str(sk.stan), "indeksuj"]) == 0
    assert w.main(["--skarbiec", str(sk.root), "--stan", str(sk.stan), "graf"]) == 0
    graf = json.loads(capsys.readouterr().out.splitlines()[-1])
    wezly = {n["id"]: n for n in graf["wezly"]}
    assert wezly["pojecia/_hub-pojecia"]["hub"] and wezly["pojecia/bramka jakości"]["folder"] == "pojecia"
    # surowe źródła poza grafem; kopia repo (docs, zasady agentów) w grafie, połączona z hubem skarbca
    zrodla_w = {n["id"] for n in graf["wezly"] if n["id"].startswith("zrodla/")}
    assert zrodla_w == {"zrodla/jarvo-repo/PLAN"}
    assert any(l["z"] == "_hub-skarbiec" and l["do"] == "zrodla/jarvo-repo/PLAN" for l in graf["linki"])
    reczne = [l for l in graf["linki"] if l["z"] == "pojecia/bramka jakości"]
    assert {l["do"] for l in reczne} == {"pojecia/_hub-pojecia", "agenci/jarvo-web/_hub-web"} and not any(l["auto"] for l in reczne)
    assert any(l["z"] == "pojecia/_hub-pojecia" and l["do"] == "pojecia/bramka jakości" and l["auto"] for l in graf["linki"])   # lista huba
    r = w.status(sk, w.Indeks(sk))
    assert r["wg_folderu"]["pojecia"] == 2 and r["git"] == GIT and r["ostatni_wpis"] == "2026-09-30 zasiew"


def test_nazwy_i_frontmatter():
    assert w.nazwa_pliku("Bramka jakości: blokuje przy KRYTYCZNE/WYSOKIE!") == "bramka jakości blokuje przy krytyczne wysokie"
    assert w.nazwa_pliku("  M&W showcase, audyt 2026-09-30 ") == "m w showcase, audyt 2026-09-30"
    assert len(w.nazwa_pliku("x" * 100)) == 70 and w.slug_ascii("Łowca leadów: KRS") == "lowca-leadow-krs"
    fm = {"typ": "fakt", "tagi": ["a", "b"], "zrodlo": "karta t_1: audyt", "szkic": True, "pusty": ""}
    fm2, tresc = w.podziel(w.sklej(fm, "# T\n\ntreść\n"))
    assert fm2 == fm and tresc == "# T\n\ntreść\n"
    assert w.podziel("bez frontmatteru") == ({}, "bez frontmatteru")
    assert w.zawiera_sekret("hasło: qwerty12") == "hasło w tekście" and w.zawiera_sekret("zwykły tekst o hasłach") is None
    assert w.zawiera_sekret("password=Tr0ub4dor&3") == "hasło w tekście"
    assert w.zawiera_sekret("blokada: hasło: sejf niedostępny w sesji panelu") is None   # opis blokady, nie hasło
    # słowo i jego rdzeń: odmiana też trafia, dokładna forma stoi wyżej
    assert w.Indeks.zapytanie("Jak jest z wydajnością strony?").endswith('"wydajnością"* OR "wydajnoś"* OR "strony"* OR "stro"*')


def test_frontmatter_zawsze_poprawny_yaml_i_lint_lapie_reczny(skarbiec):
    """15.11: ręczna notatka z `zrodlo: … (orzeczen: 3, …)` przerwała budowę Mózgu (Quartz), a `sklej` pisał
    `aliasy: [@nazwa]` i `"…\\"` z ukośnikiem na końcu: YAML (Obsidian, Quartz) tego nie czyta. Teraz `sklej`
    zawsze daje poprawny YAML, `podziel` czyta to z powrotem bez zmian, a lint wskazuje złe nagłówki pisane ręcznie."""
    yaml = pytest.importorskip("yaml")
    sk = skarbiec
    trudne = ["log (orzeczen: 3, znakow: 2200)", "@Numes_ai", "C:\\katalog\\", 'nazwa „KONTEKST\\"', "- punkt", "# nie komentarz"]
    fm = {"typ": "fakt", "zrodlo": trudne[0], "aliasy": trudne[1:] + ["zwykły"], "opis": trudne[2]}
    tekst = w.sklej(fm, "# T\n")
    assert yaml.safe_load(tekst[4:tekst.find("\n---", 4)]) == fm
    assert w.podziel(tekst)[0] == fm and w.sklej(w.podziel(tekst)[0], "# T\n") == tekst and w.zly_naglowek(tekst) == ""
    notatka(sk, "pojecia/dobra", "Dobra", "Nagłówek ze sklej.", typ="pojecie", zrodlo=trudne[0], linki=["pojecia/_hub-pojecia"])
    reczna = ("---\ntyp: pojecie\ntagi: [test]\nutworzono: 2026-09-30\nzmieniono: 2026-09-30\nstatus: aktualna\n"
              "zrodlo: dziennik (orzeczen: 3, znakow: 2200)\n---\n# Ręczna\n\n**Pisana ręcznie.**\n")
    sk.zapisz_plik("pojecia/reczna", reczna)
    ix = w.Indeks(sk)
    bledy = [b for b in w.lint(sk, ix)["bledy"] if "poprawnym YAML" in b]
    ix.zamknij()
    assert bledy == ["frontmatter nie jest poprawnym YAML (wartość w cudzysłów): `zrodlo: dziennik (orzeczen: 3, "
                     "znakow: 2200)` w [[pojecia/reczna]]"]
    assert w.zly_naglowek("---\naliasy: [@Numes_ai, Numes.ai]\n---\n") and not w.zly_naglowek("---\naliasy: [\"@x\"]\n---\n")


def test_agent_usuniety_z_floty_idzie_do_archiwum(skarbiec):
    """14.11 jarvo-operator wypadł z floty, a do 20.11 jego katalog dalej stał w Zespole (Mózg), z martwymi linkami do
    lustra repo. Teraz zasiew przenosi cały `agenci/<agent>/` i plik jego orzeczeń do `archiwum/` (status wycofana),
    linki w notatkach i hubach wskazują archiwum, hub agentów i hub orzeczeń już go nie wymieniają, lint bez błędów."""
    sk = skarbiec
    martwy = "zrodla/jarvo-repo/profiles/jarvo-stary/SOUL"
    sk.zapisz_plik("agenci/jarvo-stary/_hub-stary", w.sklej(w._hub_frontmatter("agent", "fleet.yaml", agent="jarvo-stary"),
                   "# Stary (jarvo-stary)\n\n**Był agent.**\n\nRęczny opis zostaje.\n\n## Powiązane\n- hub: [[agenci/_hub-agenci|Agenci]]\n"
                   "- [[orzeczenia/stary|Orzeczenia: Stary]]\n\n"
                   f"<!-- Jarvo:GEN fleet -->\n## Z rejestru floty (fleet.yaml)\n- z repo: [[{martwy}|zasady (SOUL)]]\n"
                   "<!-- /Jarvo:GEN fleet -->\n"))
    notatka(sk, "agenci/jarvo-stary/stary na serwerze", "Stary na serwerze", "Stary pracował na serwerze.",
            linki=["agenci/jarvo-stary/_hub-stary"])
    sk.zapisz_plik("orzeczenia/stary", w.sklej(w._hub_frontmatter("orzeczenia", "człowiek"),
                   "# Orzeczenia: stary\n\n**Korekty.**\n\n## Powiązane\n- [[agenci/jarvo-stary/_hub-stary|Stary]]\n\n## Linie\n"))
    notatka(sk, "agenci/jarvo/token telefonu", "Token telefonu", "Token ustawia Stary.",
            linki=["agenci/jarvo/_hub-jarvo", "agenci/jarvo-stary/stary na serwerze", "stary na serwerze"])
    r = w.zasiej(sk, FLEET, None, None)
    assert r["archiwum"] == ["agenci/jarvo-stary", "orzeczenia/stary"]
    assert not (sk.root / "agenci/jarvo-stary").exists() and not sk.istnieje("orzeczenia/stary")
    hub = sk.wczytaj("archiwum/agenci/jarvo-stary/_hub-stary")
    assert hub.fm["status"] == "wycofana" and hub.fm["powod"] == "agent wycofany z floty" and hub.fm["wycofano"] == "2026-09-30"
    assert martwy not in hub.tresc and "nie ma już we flocie" in hub.tresc and "Ręczny opis zostaje." in hub.tresc
    assert "[[archiwum/orzeczenia/stary|Orzeczenia: Stary]]" in hub.tresc
    tekst = sk.wczytaj("agenci/jarvo/token telefonu").tresc
    assert "[[archiwum/agenci/jarvo-stary/stary na serwerze]]" in tekst and "[[stary na serwerze]]" in tekst   # nazwa dalej jednoznaczna
    assert sk.wczytaj("agenci/jarvo-stary/stary na serwerze").sciezka == "archiwum/agenci/jarvo-stary/stary na serwerze"
    ix = w.Indeks(sk)
    ix.odswiez()
    w.odswiez_listy_hubow(sk, ix)
    ix.odswiez()
    assert "jarvo-stary" not in sk.plik("agenci/_hub-agenci").read_text(encoding="utf-8")
    assert "orzeczenia/stary" not in sk.plik("orzeczenia/_hub-orzeczenia").read_text(encoding="utf-8")
    assert "[[archiwum/agenci/jarvo-stary/_hub-stary|" in sk.plik("archiwum/_hub-archiwum").read_text(encoding="utf-8")
    raport = w.lint(sk, ix)
    assert not [b for b in raport["bledy"] if "stary" in b], raport["bledy"]
    assert not [o for o in raport["ostrzezenia"] if "archiwum/" in o]                  # archiwum bez sierot i duplikatów
    assert not [x for x in ix.szukaj("stary serwer", limit=20) if x["sciezka"].startswith("archiwum/")]   # poza wyszukiwaniem
    assert ix.szukaj("stary serwer", folder="archiwum")[0]["sciezka"] == "archiwum/agenci/jarvo-stary/stary na serwerze"
    ix.zamknij()
    assert "nie ma już we flocie" not in sk.plik("agenci/jarvo-web/_hub-web").read_text(encoding="utf-8")
    assert w.zasiej(sk, FLEET, None, None)["archiwum"] == []                            # drugi zasiew: nic do przeniesienia


def test_skille_floty_to_wezly_grafu(skarbiec, tmp_path):
    """Każdy skill floty (własny i wspólny) to notatka-węzeł w `fleet/skille/`: linki do hubów agentów, powiązanych skilli
    i skryptów; poza domyślnym szukaniem i przypomnieniami (folder="fleet" je zwraca); zmienia się tylko ze skillem."""
    sk = skarbiec
    fleet = json.loads((tmp_path / "fleet.json").read_text(encoding="utf-8"))
    fleet["agents"][0]["skills"] = [
        {"name": "intake", "description": "Intake: rozumie zlecenie.", "path": "profiles/jarvo/skills/fleet/intake/SKILL.md",
         "version": "1.1.0", "reviewed": "2026-10-02", "related": ["dispatch-playbook", "wywiad"], "mentions": ["schemat", "liczby"],
         "scripts": ["patrol.py"], "sections": ["Kroki", "Format"]},
        {"name": "schemat", "description": "Schemat w rozmowie.", "path": "profiles/jarvo/skills/fleet/schemat/SKILL.md"}]
    graf_kodu = {"name": "graf-kodu", "description": "Mapa kodu.", "path": "shared/skills/graf-kodu/SKILL.md"}
    fleet["agents"][1]["shared_skills"] = [graf_kodu]
    fleet["agents"][2]["shared_skills"] = [graf_kodu]
    (tmp_path / "fleet.json").write_text(json.dumps(fleet, ensure_ascii=False), encoding="utf-8")
    r = w.zasiej(sk, fleet, None, None)
    assert r["skille"] == 3                       # intake (nowe dane), schemat i graf-kodu; nowa-strona bez zmian
    intake = sk.wczytaj("fleet/skille/intake")
    assert intake.typ == "skill" and intake.fm["status"] == "generowane" and intake.fm["agent"] == "jarvo"
    assert intake.fm["zrodlo"] == "profiles/jarvo/skills/fleet/intake/SKILL.md" and intake.streszczenie.startswith("Intake")
    assert "[[agenci/jarvo/_hub-jarvo|Jarvo]]" in intake.tresc and "[[fleet/skille/schemat|schemat]]" in intake.tresc
    assert "`dispatch-playbook`" in intake.tresc and "liczby" not in intake.tresc   # wzmianka bez skilla: pomijana
    assert "skrypty: `patrol.py`" in intake.tresc and "wersja 1.1.0 · przejrzany 2026-10-02" in intake.tresc
    wspolny = sk.wczytaj("fleet/skille/graf-kodu")
    assert "agent" not in wspolny.fm and "[[agenci/jarvo-web/_hub-web|Web]], [[agenci/jarvo-lowca/_hub-łowca|Łowca]]" in wspolny.tresc
    assert "skille wspólne floty (1): [[fleet/skille/graf-kodu|graf-kodu]]" in (sk.root / "agenci/jarvo-web/_hub-web.md").read_text(encoding="utf-8")
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        g = ix.graf()
        assert {"fleet/skille/intake", "fleet/skille/graf-kodu"} <= {n["id"] for n in g["wezly"]}
        krawedzie = {(l["z"], l["do"]) for l in g["linki"]}
        assert ("agenci/jarvo/_hub-jarvo", "fleet/skille/intake") in krawedzie
        assert ("fleet/skille/intake", "fleet/skille/schemat") in krawedzie
        assert not [x for x in ix.szukaj("intake zlecenie") if x["typ"] == "skill"]           # przypomnienia bez skilli
        assert [x["sciezka"] for x in ix.szukaj("intake zlecenie", folder="fleet")] == ["fleet/skille/intake"]
        assert "- skille floty: 4 notatek w `fleet/skille/`" in (w.zbuduj_index(sk, ix) and (sk.root / "INDEX.md").read_text(encoding="utf-8"))
        raport = w.lint(sk, ix)
        assert not [x for x in raport["bledy"] + raport["ostrzezenia"] if "fleet/skille" in x]
    finally:
        ix.zamknij()
    assert w.zasiej(sk, fleet, None, None)["skille"] == 0                 # bez zmian w skillach: pliki nietknięte
    fleet["agents"][0]["skills"] = fleet["agents"][0]["skills"][:1]
    assert w.zasiej(sk, fleet, None, None)["skille"] == 2                 # intake bez linku do schematu + schemat usunięty
    assert not sk.istnieje("fleet/skille/schemat") and "fleet/skille/schemat" not in sk.wczytaj("fleet/skille/intake").tresc


# ------------------------------------------------------------------------------------------------ przenośność (docs/NATYWNIE.md K01)

def test_pliki_skarbca_zawsze_z_lf(skarbiec, tmp_path):
    """Notatki, LOG, INDEX, LINT, .gitignore i pliki stanu z LF także na Windows (tryb tekstowy zamieniałby „\\n” na CRLF)."""
    sk = skarbiec
    notatka(sk, "pojecia/audyt strony", "Audyt strony", "Audyt to Lighthouse.", typ="pojecie", linki=["pojecia/_hub-pojecia"])
    w.dodaj_orzeczenie(sk, "wszyscy", "Odpowiadaj po polsku", "człowiek")
    ix = w.Indeks(sk)
    try:
        w.lint(sk, ix)
    finally:
        ix.zamknij()
    pliki = [sk.root / "pojecia/audyt strony.md", sk.root / "LOG.md", sk.root / "INDEX.md", sk.root / "LINT.md",
             sk.root / "orzeczenia/wszyscy.md", sk.root / "agenci/jarvo-web/_hub-web.md", tmp_path / "state" / "wiedza-agenci.json"]
    for p in pliki + ([sk.root / ".gitignore"] if GIT else []):
        assert b"\r" not in p.read_bytes(), p


def test_zamiana_pliku_ponawiana_gdy_zajety(skarbiec, monkeypatch):
    """Na Windows os.replace pada z WinError 5/32/33, gdy plik trzyma inny program: zapis ponawia; inne błędy od razu."""
    sk = skarbiec
    prawdziwy, proby = os.replace, []

    def zajety(a, b):
        proby.append(a)
        if len(proby) < 3:
            e = PermissionError(13, "plik używany przez inny proces")
            e.winerror = 32
            raise e
        prawdziwy(a, b)
    monkeypatch.setattr(os, "replace", zajety)
    sk.zapisz_plik("pojecia/zajety", "# Zajęty\n")
    assert len(proby) == 3 and (sk.root / "pojecia/zajety.md").read_text(encoding="utf-8") == "# Zajęty\n"

    def odmowa(a, b):
        raise PermissionError(13, "brak uprawnień")                     # bez kodu „plik zajęty”: bez ponawiania
    monkeypatch.setattr(os, "replace", odmowa)
    with pytest.raises(PermissionError):
        sk.zapisz_plik("pojecia/zajety", "# Inny\n")


@pytest.mark.windows_only
def test_nazwy_z_dwukropkiem_i_backslashem_odrzucone_na_windows(skarbiec):
    """Windows: „:” to litera dysku albo strumień NTFS (notatka zniknęłaby w strumieniu pliku), „\\” to drugi separator."""
    sk = skarbiec
    for rel in ("pojecia/a:b", "C:/Windows/win", "pojecia\\..\\..\\x", "pojecia\\audyt"):
        with pytest.raises(ValueError, match="Windows"):
            sk.plik(rel)
        assert not sk.istnieje(rel)
    with pytest.raises(ValueError):
        sk.zapisz_plik("pojecia/notatka:strumien", "# x\n")
    assert not list((sk.root / "pojecia").glob("notatka*"))
    assert w.main(["--skarbiec", str(sk.root), "--stan", str(sk.stan), "czytaj", "orzeczenia/web:x"]) == 2


@pytest.mark.posix_only
def test_nazwy_z_dwukropkiem_na_posix_bez_zmian(skarbiec):
    """Linux i macOS: „:” w nazwie to zwykły znak, jak dotąd w kontenerze (lint i tak zgłasza go jako zakazany)."""
    sk = skarbiec
    sk.zapisz_plik("pojecia/a:b", "# A:B\n")
    assert sk.istnieje("pojecia/a:b") and sk.plik("pojecia/a:b").name == "a:b.md"


def test_gitignore_ze_smieciami_systemu(skarbiec):
    """.gitignore: *.tmp i śmieci menedżera plików tego systemu; skarbiec z innego systemu dostaje brakujące wpisy
    (na Linuksie lista jest pusta, więc plik zostaje bez zmian)."""
    if not GIT:
        pytest.skip("brak git")
    sk = skarbiec
    linie = (sk.root / ".gitignore").read_text(encoding="utf-8").splitlines()
    assert linie == ["*.tmp", *w.GITIGNORE_SYSTEMU]
    assert ("Thumbs.db" in linie) == (os.name == "nt") and (".DS_Store" in linie) == (sys.platform == "darwin")
    (sk.root / ".gitignore").write_text("*.tmp\n", encoding="utf-8", newline="\n")      # skarbiec przeniesiony z kontenera
    assert sk.git_init()
    assert (sk.root / ".gitignore").read_text(encoding="utf-8").splitlines() == ["*.tmp", *w.GITIGNORE_SYSTEMU]


def test_sciezki_nfc_na_macos(skarbiec):
    """Nazwa pliku w NFD (stare HFS+, niektóre programy): na macOS ścieżka w NFC, jak linki w notatkach; na Linuksie
    i Windows NFC i NFD to różne nazwy, więc ścieżka zostaje taka jak na dysku."""
    sk = skarbiec
    nfd = unicodedata.normalize("NFD", "pojecia/żółć")
    (sk.root / f"{nfd}.md").write_text("# Żółć\n\n**Notatka z nazwą w NFD.**\n", encoding="utf-8", newline="\n")
    oczekiwana = unicodedata.normalize("NFC", nfd) if sys.platform == "darwin" else nfd
    assert oczekiwana in sk.pliki()
    assert sk.rel(sk.plik(oczekiwana)) == oczekiwana and sk.wczytaj(oczekiwana).tytul == "Żółć"


def test_wczytaj_sciezke_bez_polskich_znakow(skarbiec):
    """Model podaje ścieżkę bez ogonków („przegladarce”): wczytaj znajduje notatkę z ogonkami w tym samym folderze."""
    sk = skarbiec
    (sk.root / "pojecia").mkdir(exist_ok=True)
    (sk.root / "pojecia" / "spacer 3d w przeglądarce.md").write_text("# Spacer 3D w przeglądarce\n\n**Splat.**\n",
                                                                       encoding="utf-8", newline="\n")
    n = sk.wczytaj("pojecia/spacer 3d w przegladarce")
    assert n.sciezka == "pojecia/spacer 3d w przeglądarce" and n.tytul == "Spacer 3D w przeglądarce"
    with pytest.raises(FileNotFoundError):
        sk.wczytaj("pojecia/nie ma takiej")


def test_domyslny_skarbiec(monkeypatch, tmp_path):
    """Bez --skarbiec: JARVO_KNOWLEDGE_DIR; potem <dane>/jarvo/knowledge z HERMES_HOME (profil: dwa katalogi wyżej) na
    każdym systemie, z JARVO_ROOT, a bez obu z domyślnego korzenia
    Jarva: Windows %LOCALAPPDATA%\\Jarvo, macOS ~/.jarvo, Linux ~/.local/share/jarvo."""
    monkeypatch.setenv("JARVO_KNOWLEDGE_DIR", str(tmp_path / "k"))
    assert w._domyslny_skarbiec() == str(tmp_path / "k")
    monkeypatch.delenv("JARVO_KNOWLEDGE_DIR")
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "dane" / "profiles" / "jarvo"))
    assert Path(w._domyslny_skarbiec()) == tmp_path / "dane" / "jarvo" / "knowledge"
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "dane"))
    assert Path(w._domyslny_skarbiec()) == tmp_path / "dane" / "jarvo" / "knowledge"
    monkeypatch.delenv("HERMES_HOME")
    monkeypatch.setenv("JARVO_ROOT", str(tmp_path / "Michał Żółć"))
    assert Path(w._domyslny_skarbiec()) == tmp_path / "Michał Żółć" / "dane" / "jarvo" / "knowledge"
    monkeypatch.delenv("JARVO_ROOT")
    if os.name == "nt" or sys.platform == "darwin":
        korzen = Path(os.environ["LOCALAPPDATA"]) / "Jarvo" if os.name == "nt" else Path.home() / ".jarvo"
        assert Path(w._domyslny_skarbiec()) == korzen / "dane" / "jarvo" / "knowledge"
    else:
        monkeypatch.setenv("XDG_DATA_HOME", str(tmp_path / "xdg"))
        assert Path(w._domyslny_skarbiec()) == tmp_path / "xdg" / "jarvo" / "dane" / "jarvo" / "knowledge"


def test_odswiezenie_bez_zmian_nie_rozwiazuje_sciezek(skarbiec, monkeypatch):
    """Odświeżenie indeksu przed każdą turą agenta: pliki z pliki() bez Skarbiec.plik() i resolve() (na Windows resolve
    otwiera każdy plik)."""
    sk = skarbiec
    ix = w.Indeks(sk)
    try:
        ix.odswiez()

        def nie_wolno(rel):
            raise AssertionError(f"plik({rel}) przy odświeżeniu bez zmian")
        monkeypatch.setattr(sk, "plik", nie_wolno)
        assert ix.odswiez() == {"pliki": len(sk.pliki()), "nowe": 0, "zmienione": 0, "usuniete": 0}
    finally:
        ix.zamknij()


def test_notatka_znika_miedzy_lista_a_odczytem(skarbiec, monkeypatch):
    """13.12 po wgraniu Mózg na telefonie dostał 404 z `/graph` i pusty ekran: notatka zniknęła (kompilacja, zasiew)
    między listą plików a odczytem i odświeżenie indeksu padło na FileNotFoundError. Taka notatka jest jak usunięta."""
    sk = skarbiec
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        znikajaca = sk.pliki()[0]
        prawdziwe = sk.wczytaj

        def wczytaj(rel):
            if rel == znikajaca:
                raise FileNotFoundError(rel)
            return prawdziwe(rel)
        monkeypatch.setattr(sk, "wczytaj", wczytaj)
        wynik = ix.odswiez(pelny=True)
        assert wynik["pliki"] == len(sk.pliki()) - 1 and wynik["usuniete"] == 1
        assert znikajaca not in {n["id"] for n in ix.graf()["wezly"]}
    finally:
        ix.zamknij()


def test_notatka_znika_w_drugim_przebiegu_indeksu_zostaje_spojny(skarbiec, monkeypatch):
    """Notatka A niezmieniona, B zmieniona z linkiem do A; A znika przed odbudową linków (drugi przebieg).
    Indeks musi usunąć A ze wszystkich tabel (pliki, fts, aliasy, sekcje, wektory) i oznaczyć link z B jako martwy."""
    sk = skarbiec
    notatka(sk, "pojecia/cel a", "Cel A", "Opis celu A.\n\n## Sekcja A\nTreść sekcji A dłuższa niż trochę słów.\n" * 15,
            typ="pojecie", aliasy=["celik-a"])
    notatka(sk, "pojecia/zrodlo b", "Źródło B", "Odwołuje się do [[pojecia/cel a]].", typ="pojecie")
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        ix.db.execute("INSERT OR REPLACE INTO wektory VALUES ('pojecia/cel a', 'h', 'm', X'0000803f', 0.0, 0)")
        ix.db.commit()
        # zmieniamy tylko B; A jest niezmieniona (pominięta w pierwszym przebiegu), ale znika przy odbudowie linków
        notatka(sk, "pojecia/zrodlo b", "Źródło B", "Zmieniona treść z linkiem [[pojecia/cel a]].", typ="pojecie")
        prawdziwe = sk.wczytaj

        def wczytaj(rel):
            if rel == "pojecia/cel a":
                raise FileNotFoundError(rel)
            return prawdziwe(rel)

        monkeypatch.setattr(sk, "wczytaj", wczytaj)
        wynik = ix.odswiez()
        assert wynik["usuniete"] == 1
        for tabela, kol in (("pliki", "sciezka"), ("fts", "sciezka"), ("aliasy", "sciezka"),
                            ("sekcje", "rodzic"), ("wektory", "sciezka")):
            ile = ix.db.execute(f"SELECT COUNT(*) FROM {tabela} WHERE {kol} = ?", ("pojecia/cel a",)).fetchone()[0]
            assert ile == 0, f"{tabela} nadal zawiera znikniętą notatkę"
        link = ix.db.execute("SELECT rozwiazany FROM linki WHERE z = ? AND do_ = ?",
                             ("pojecia/zrodlo b", "pojecia/cel a")).fetchone()
        assert link is not None and link[0] == 0
    finally:
        ix.zamknij()


def test_archiwizacja_i_brak_ogonkow_w_trakcie_indeksowania_jak_usuniecie(skarbiec, monkeypatch):
    """Notatka przeniesiona do archiwum albo zastąpiona dopasowaniem bez ogonków w trakcie Indeks.odswiez
    (n.sciezka != rel) musi być traktowana jak usunięta, zarówno w pierwszym, jak i w drugim przebiegu."""
    sk = skarbiec
    notatka(sk, "projekty/cel arch", "Cel arch",
            "Opis celu.\n\n## Sekcja arch\nTreść sekcji dłuższa niż kilka słów.\n" * 15,
            typ="projekt", aliasy=["cel-arch"])
    notatka(sk, "projekty/linkujaca", "Linkująca", "Wskazuje na [[projekty/cel arch]].", typ="projekt")
    notatka(sk, "pojecia/łódź", "Łódź", "Miasto z ogonkami.", typ="pojecie")
    notatka(sk, "pojecia/lodz", "Lodz", "Inna notatka bez ogonków.", typ="pojecie")
    notatka(sk, "pojecia/inna", "Inna", "Link do [[pojecia/łódź]].", typ="pojecie")
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        # 1. Pierwszy przebieg: przeniesienie do archiwum między sk.pliki() a sk.wczytaj()
        prawdziwe = sk.wczytaj
        przeniesiono = False

        def wczytaj_z_archiwizacja(rel):
            nonlocal przeniesiono
            if rel == "projekty/cel arch" and not przeniesiono:
                przeniesiono = True
                cel = sk.root / "archiwum" / "projekty" / "cel arch.md"
                cel.parent.mkdir(parents=True, exist_ok=True)
                (sk.root / "projekty" / "cel arch.md").replace(cel)
            return prawdziwe(rel)

        monkeypatch.setattr(sk, "wczytaj", wczytaj_z_archiwizacja)
        wynik = ix.odswiez(pelny=True)
        assert wynik["usuniete"] == 1
        assert ix.db.execute("SELECT COUNT(*) FROM pliki WHERE sciezka = ?", ("projekty/cel arch",)).fetchone()[0] == 0
        assert ix.db.execute("SELECT COUNT(*) FROM sekcje WHERE rodzic IN (?, ?)",
                             ("projekty/cel arch", "archiwum/projekty/cel arch")).fetchone()[0] == 0
        link1 = ix.db.execute("SELECT rozwiazany FROM linki WHERE z = ? AND do_ = ?",
                              ("projekty/linkujaca", "projekty/cel arch")).fetchone()
        assert link1 is not None and link1[0] == 0

        # 2. Drugi przebieg: pojecia/łódź znika, a wczytaj dopasowuje bez ogonków pojecia/lodz (n.sciezka != rel)
        monkeypatch.setattr(sk, "wczytaj", prawdziwe)
        ix.odswiez()
        notatka(sk, "pojecia/inna", "Inna", "Zmieniona treść z linkiem [[pojecia/łódź]].", typ="pojecie")
        usunieto = False

        def wczytaj_z_usunieciem_lodz(rel):
            nonlocal usunieto
            if rel == "pojecia/łódź" and not usunieto:
                usunieto = True
                (sk.root / "pojecia" / "łódź.md").unlink()
            return prawdziwe(rel)

        monkeypatch.setattr(sk, "wczytaj", wczytaj_z_usunieciem_lodz)
        wynik2 = ix.odswiez()
        assert wynik2["usuniete"] == 1
        assert ix.db.execute("SELECT COUNT(*) FROM pliki WHERE sciezka = ?", ("pojecia/łódź",)).fetchone()[0] == 0
        link2 = ix.db.execute("SELECT rozwiazany FROM linki WHERE z = ? AND do_ = ?",
                              ("pojecia/inna", "pojecia/łódź")).fetchone()
        assert link2 is not None and link2[0] == 0
    finally:
        ix.zamknij()


def test_skarbiec_w_katalogu_ze_spacja_i_ogonkami(tmp_path, monkeypatch):
    """Katalog danych ze spacją, „#” i polskimi znakami (np. C:\\Users\\Michał Żółć\\…): zasiew, indeks, szukanie, lint, git."""
    monkeypatch.setenv("WIEDZA_DZIS", "2026-09-30")
    root = tmp_path / "Michał Żółć #1" / "jarvo" / "knowledge"
    stan = root.parent / "state"
    fleet = tmp_path / "fleet.json"
    fleet.write_text(json.dumps(FLEET, ensure_ascii=False), encoding="utf-8")
    assert w.main(["--skarbiec", str(root), "--stan", str(stan), "zasiej", "--fleet", str(fleet)]) == 0
    sk = w.Skarbiec(root, stan)
    notatka(sk, "pojecia/łódź żółć", "Łódź żółć", "Notatka z ogonkami w nazwie pliku.", typ="pojecie",
            linki=["pojecia/_hub-pojecia", "agenci/jarvo-web/_hub-web"])
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        assert [r["sciezka"] for r in ix.szukaj("ogonkami w nazwie")] == ["pojecia/łódź żółć"]
        assert w.lint(sk, ix)["bledy"] == []
    finally:
        ix.zamknij()
    if GIT:
        assert sk.punkt_zapisu("notatka: łódź żółć") and sk.git("log", "-1", "--format=%s").stdout.strip() == "notatka: łódź żółć"


def test_cli_pisze_utf8_takze_do_potoku(tmp_path):
    """Wyjście CLI w UTF-8 także do potoku: na Windows bez trybu UTF-8 Pythona stdout ma stronę kodową (cp1250),
    w której „✓” się nie mieści, a wywołujący (panel, instalator) czyta UTF-8."""
    env = {k: v for k, v in os.environ.items() if k not in ("PYTHONUTF8", "PYTHONIOENCODING")}
    env.update(PYTHONUTF8="0", WIEDZA_DZIS="2026-09-30")
    r = subprocess.run([sys.executable, str(Path(w.__file__)), "--skarbiec", str(tmp_path / "k"), "--stan", str(tmp_path / "s"),
                        "zasiej"], capture_output=True, env=env, timeout=120)
    assert r.returncode == 0, r.stderr.decode("utf-8", "replace")
    assert r.stdout.decode("utf-8").startswith("✓ zasiew:")


# ---------------------------------------------------------------- nazwy przenośne (docs/NATYWNIE.md K07)

def _surowy(p: Path) -> str:
    """Ścieżka do utworzenia nazwy, której Win32 nie przyjmie wprost (urządzenie CON, NUL…): prefiks \\\\?\\ na
    Windows omija zamianę nazw urządzeń; na POSIX bez zmian."""
    return "\\\\?\\" + str(p.resolve()) if os.name == "nt" else str(p)


def test_nazwa_pliku_bez_nazw_urzadzen_i_w_nfc():
    """Tytuł → nazwa, która przejdzie na każdy system: nazwy urządzeń Windows dostają dopisek, kropka i spacja na
    końcu znikają, zapis polskich liter w NFC (NFD z macOS daje tę samą nazwę co NFC)."""
    assert w.nazwa_pliku("CON") == "con (notatka)" and w.nazwa_pliku("Nul.txt") == "nul.txt (notatka)"
    assert w.nazwa_pliku("Com1") == "com1 (notatka)" and w.nazwa_pliku("Konsola CON") == "konsola con"
    assert w.nazwa_pliku("Kropka na końcu. ") == "kropka na końcu"
    assert w.nazwa_pliku(unicodedata.normalize("NFD", "Żółw")) == "żółw" == unicodedata.normalize("NFC", "żółw")
    assert w.urzadzenie_windows("aux") and w.urzadzenie_windows("LPT9.md") and w.urzadzenie_windows("nul .md")
    assert not w.urzadzenie_windows("auxy") and not w.urzadzenie_windows("com10")
    assert w.nieprzenosna("katalog.") and w.nieprzenosna("katalog ") and not w.nieprzenosna("zwykła nazwa.md")


def test_lint_zglasza_nazwy_nieprzenosne(skarbiec):
    """Lint (K07): nazwa urządzenia Windows, katalog z kropką albo spacją na końcu, zapis spoza NFC i pełna ścieżka
    dłuższa niż 240 znaków to ostrzeżenia (stary skarbiec z kontenera dostaje je przy pierwszym lincie)."""
    sk = skarbiec
    tresc = "---\ntyp: fakt\nutworzono: 2026-09-30\nzmieniono: 2026-09-30\nstatus: aktualna\nzrodlo: test\n---\n# X\n\n**X.**\n"
    with open(_surowy(sk.root / "pojecia" / "nul.md"), "w", encoding="utf-8", newline="\n") as f:
        f.write(tresc)
    nfd = unicodedata.normalize("NFD", "żółw")
    (sk.root / "pojecia" / f"{nfd}.md").write_text(tresc, encoding="utf-8", newline="\n")
    if os.name != "nt":                                   # Win32 obetnie spację na końcu katalogu przy tworzeniu
        (sk.root / "projekty " / "x.md").parent.mkdir()
        (sk.root / "projekty " / "x.md").write_text(tresc, encoding="utf-8")
    gleboki = sk.root / "projekty" / ("d" * 60) / ("e" * 60)
    gleboki.mkdir(parents=True)
    dlugi = gleboki / (("f" * max(1, 245 - len(str(gleboki)) - 4)) + ".md")
    dlugi.write_text(tresc, encoding="utf-8")
    assert len(str(dlugi)) > w.MAX_SCIEZKI
    ix = w.Indeks(sk)
    try:
        r = w.lint(sk, ix)
    finally:
        ix.zamknij()
    ostrz = "\n".join(r["ostrzezenia"])
    assert "nazwa nieprzenośna (nazwa urządzenia Windows): `pojecia/nul.md`" in ostrz
    assert f"`pojecia/{nfd}.md`" in ostrz and "spoza NFC" in ostrz
    assert f"ścieżka dłuższa niż {w.MAX_SCIEZKI} znaków" in ostrz
    if os.name != "nt":
        assert "kropka albo spacja na końcu" in ostrz and "`projekty `" in ostrz
    stan = json.loads((sk.stan / w.LINT_JSON).read_text(encoding="utf-8"))
    assert stan["ostrzezenia"] == len(r["ostrzezenia"]) and stan["bledy"] == len(r["bledy"]) and stan["data"] == "2026-09-30"


def test_lint_zglasza_nazwy_rozne_tylko_wielkoscia_liter(skarbiec):
    """Dwie nazwy różne tylko wielkością liter w jednym katalogu (Linux) to jeden plik na Windows i macOS."""
    sk = skarbiec
    (sk.root / "pojecia" / "Audyt.md").write_text("# A\n", encoding="utf-8")
    if (sk.root / "pojecia" / "audyt.md").exists():
        pytest.skip("system plików bez rozróżniania wielkości liter (Windows, macOS)")
    (sk.root / "pojecia" / "audyt.md").write_text("# a\n", encoding="utf-8")
    ostrz = "\n".join(w.nazwy_nieprzenosne(sk))
    assert "różnią się tylko wielkością liter" in ostrz and "`pojecia/Audyt.md`" in ostrz and "`pojecia/audyt.md`" in ostrz


@pytest.mark.windows_only
def test_nazwy_urzadzen_odrzucone_na_windows(skarbiec):
    """Windows: zapis do „nul.md” albo „aux/…” połknąłby treść albo trafił do urządzenia, więc Skarbiec.plik odmawia."""
    sk = skarbiec
    for rel in ("pojecia/nul", "pojecia/CON.md", "aux/notatka", "pojecia/com1"):
        with pytest.raises(ValueError, match="urządzenia"):
            sk.plik(rel)
    assert not sk.istnieje("pojecia/nul")


TRZYMAJ_PLIK = """import sys, time
f = open(sys.argv[1], "rb")
print("otwarty", flush=True)
time.sleep(float(sys.argv[2]))
f.close()
"""


def test_lint_gdy_drugi_proces_trzyma_lint_md(skarbiec, tmp_path):
    """LINT.md otwarty w drugim procesie (Obsidian, antywirus, podgląd): na Windows zamiana pliku pada z WinError 5/32,
    więc zapis ponawia, aż czytelnik puści plik; na POSIX zamiana przechodzi od razu."""
    sk = skarbiec
    skrypt = tmp_path / "trzymaj.py"
    skrypt.write_text(TRZYMAJ_PLIK, encoding="utf-8")
    p = subprocess.Popen([sys.executable, str(skrypt), str(sk.root / "LINT.md"), "0.6"], stdout=subprocess.PIPE, text=True)
    try:
        assert p.stdout.readline().strip() == "otwarty"
        ix = w.Indeks(sk)
        try:
            w.lint(sk, ix)
        finally:
            ix.zamknij()
    finally:
        p.wait(timeout=30)
    assert (sk.root / "LINT.md").read_text(encoding="utf-8").startswith("# Lint skarbca (2026-09-30)")
    assert not list(sk.root.glob("*.tmp"))


def test_dlugie_pytanie_zostawia_najrzadsze_slowa(skarbiec):
    """Długie zapytanie (zlecenie karty, prompt rutyny): zamiast pierwszych 12 słów zostają słowa najrzadsze w skarbcu;
    słowo bez żadnej notatki odpada. Krótkie pytanie zostaje bez zmian."""
    sk = skarbiec
    sk.zapisz_plik("projekty/kampania zielonka", w.sklej({"typ": "projekt", "tagi": [], "utworzono": "2026-09-30", "zmieniono": "2026-09-30",
                                                        "status": "aktualna", "zrodlo": "karta t_1"},
                                                       "# Kampania Zielonka\n\n**Kampania marki Zielonka ruszyła we wrześniu.**\n"))
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        assert ix.slowa_informacyjne("kampania marki Acme") == ["kampania", "marki", "acme"]
        dlugie = " ".join(f"slowo{i}" for i in range(20)) + " agent strona hub Zielonka"
        wybrane = ix.slowa_informacyjne(dlugie)
        assert "zielonka" in wybrane and len(wybrane) <= w.MAX_SLOW_ZAPYTANIA and not any(s.startswith("slowo") for s in wybrane)
        assert ix.szukaj(dlugie, limit=3)[0]["sciezka"] == "projekty/kampania zielonka"
        assert ix.slowa_informacyjne(" ".join(f"brak{i}" for i in range(15))) == [f"brak{i}" for i in range(12)]
    finally:
        ix.zamknij()


@pytest.mark.parametrize("poza,filtry", [
    ("skrzynka/szkic", {}), ("zrodla/artykul", {}), ("archiwum/dawne", {"zrodla": True}),
    ("brands/druga/notatka", {"zakres": ("brands/pierwsza/",)}),
    ("podmioty/inne", {"folder": "brands/pierwsza"}),
    ("agenci/jarvo-web/obca", {"agent": "jarvo-ads"}),
])
def test_obce_slowa_nie_wypieraja_trafienia_w_dlugim_pytaniu(skarbiec, poza, filtry):
    dlugie = "Updated opening hours from October until December bakery closes later every Saturday afternoon"
    cel = "brands/pierwsza/kalina"
    notatka(skarbiec, cel, "Kalina", "W soboty zakład jest czynny do piętnastej.")
    notatka(skarbiec, poza, "Inne", dlugie, agent="jarvo-web")
    ix = w.Indeks(skarbiec)
    try:
        ix.odswiez()
        assert ix.szukaj(dlugie + " Kalina", **filtry)[0]["sciezka"] == cel
        if poza.startswith("archiwum/"):
            assert ix.szukaj(dlugie, folder="archiwum")[0]["sciezka"] == poza
        if poza.startswith("zrodla/"):
            assert ix.szukaj(dlugie, zrodla=True)[0]["sciezka"] == poza
    finally:
        ix.zamknij()


def test_bm25_remisy_jak_w_zlaczeniu_z_wpisami(tmp_path):
    """Ranking BM25 liczony na samym FTS5 (metadane z widoku `wpisy` dopiero dla wybranych, 14.12) daje kolejność
    dawnego złączenia z `wpisy` przed LIMIT także przy remisach, częstych przy krótkich wpisach z jednym trafionym
    słowem: przy równym bm25 notatka przed sekcją, dalej w kolejności dodania; na granicy limitu tak samo, a zakres
    liczy się przed limitem."""
    sk = w.Skarbiec(tmp_path / "knowledge", tmp_path / "state")
    sk.root.mkdir(parents=True)
    ix = w.Indeks(sk)
    try:
        with ix.db:
            for s, tytul in (("b/n0", "x"), ("a/dluga#S1", "x"), ("a/n1", "x"), ("a/dluga#S2", "x"), ("a/n2", "x"),
                             ("a/n3", "x"), ("a/lepsza", "zebra")):            # rowid po kolei; poza a/lepsza ten sam wynik
                ix.db.execute("INSERT INTO fts(sciezka, tytul, streszczenie, tresc, tagi) VALUES (?, ?, '', 'zebra', '')", (s, tytul))
                if "#" in s:
                    ix.db.execute("INSERT INTO sekcje(sciezka, rodzic, tytul, typ) VALUES (?, 'a/dluga', ?, 'fakt')", (s, tytul))
                else:
                    ix.db.execute("INSERT INTO pliki(sciezka, tytul, typ) VALUES (?, ?, 'fakt')", (s, tytul))

        def bm25(ile, zakres=()):
            return [r["sciezka"] for r, _w in ix._bm25('"zebra"*', ile, zakres, "p.sciezka")]
        assert bm25(10) == ["a/lepsza", "b/n0", "a/n1", "a/n2", "a/n3", "a/dluga#S1", "a/dluga#S2"]
        assert bm25(3) == ["a/lepsza", "b/n0", "a/n1"]
        assert bm25(6) == ["a/lepsza", "b/n0", "a/n1", "a/n2", "a/n3", "a/dluga#S1"]
        assert bm25(3, ("a/",)) == ["a/lepsza", "a/n1", "a/n2"]
        assert [r["sciezka"] for r in ix.szukaj("zebra", limit=3)] == ["a/lepsza", "b/n0", "a/n1"]
    finally:
        ix.zamknij()


def test_porzadki_fts_bez_zmiany_wynikow(tmp_path, capsys):
    """`porzadkuj_fts` (indeksuj, raz na przebieg kompilacji) scala FTS5 po serii zmian i usunięć notatek: szukanie daje
    te same wyniki co przed scaleniem. Baza zajęta przez inny proces: ostrzeżenie, bez wyjątku."""
    sk = w.Skarbiec(tmp_path / "knowledge", tmp_path / "state")
    sk.root.mkdir(parents=True)
    ix = w.Indeks(sk)
    try:
        for runda in range(6):
            for i in range(12):
                notatka(sk, f"pojecia/notatka {i}", f"Notatka {i} o stronach",
                        f"Runda {runda}: strona klienta {i}, kopie co noc, formularze bez spamu, wersja {runda * i}.")
            if runda % 2:
                (sk.root / "pojecia" / f"notatka {runda}.md").unlink()
            ix.odswiez()
        pytania = ("kopie stron co noc", "formularze bez spamu", "strona klienta 7", "wersja runda")
        przed = [ix.szukaj(q, limit=8) for q in pytania]
        assert all(przed) and ix.porzadkuj_fts()
        assert [ix.szukaj(q, limit=8) for q in pytania] == przed
        inny = sqlite3.connect(sk.stan / "wiedza.db")
        inny.execute("BEGIN EXCLUSIVE")
        ix.db.execute("PRAGMA busy_timeout = 0")
        try:
            assert ix.porzadkuj_fts() is False and "porządki indeksu FTS5 nieudane" in capsys.readouterr().err
        finally:
            inny.rollback()
            inny.close()
    finally:
        ix.zamknij()


def test_ocena_przypomnien(skarbiec, tmp_path, capsys):
    """`wiedza.py ocena <plik.json>`: syntetyczny zestaw pytań (zestaw właściciela leży poza repo), to samo szukanie co
    wtyczka; hit@5, MRR, mediana i max ms, lista chybionych; `--json`; zły plik = kod 2."""
    sk = skarbiec
    sk.zapisz_plik("projekty/kod strony enigmalabz", w.sklej({"typ": "fakt", "tagi": [], "utworzono": "2026-09-30", "zmieniono": "2026-09-30",
                                                              "status": "aktualna", "zrodlo": "rozmowa"},
                                                             "# Kod strony enigmalabz\n\n**Kod strony enigmalabz.com leży w repo enigmalabz na GitHubie.**\n"))
    zestaw = [{"pytanie": "gdzie jest kod źródłowy strony enigmalabz.com?", "wzor": ["projekty/kod strony enigmalabz.md"]},
              {"pytanie": "jakie kolory ma marka Acme?", "wzor": ["brands/acme/BRAND"]},
              {"pytanie": "xyzzy plugh", "wzor": ["projekty/nie ma"]}]
    plik = tmp_path / "zestaw.json"
    plik.write_text(json.dumps(zestaw, ensure_ascii=False), encoding="utf-8")
    argv = ["--skarbiec", str(sk.root), "--stan", str(sk.stan), "ocena", str(plik)]
    assert w.main(argv + ["--json"]) == 0
    r = json.loads(capsys.readouterr().out)
    assert r["pytan"] == 3 and r["k"] == 5 and r["trafione"] == 2 and r["hit_at_k"] == round(2 / 3, 3)
    poz = [p["pozycja"] for p in r["pytania"]]
    assert poz[0] == 1 and poz[1] >= 1 and poz[2] == 0
    assert r["mrr"] == round((1 + 1 / poz[1]) / 3, 3)
    assert r["pytania"][0]["wzor"] == ["projekty/kod strony enigmalabz"]                       # „.md” w zestawie bez znaczenia
    assert r["ms_max"] >= r["ms_mediana"] >= 0 and all(p["ms"] >= 0 for p in r["pytania"])
    assert w.main(argv) == 0
    out = capsys.readouterr().out
    assert out.startswith("ocena: 3 pytań · hit@5: 2/3 (0.667) · MRR ") and "ms: mediana" in out and "✗ xyzzy plugh → (nic)" in out
    plik.write_text('[{"pytanie": "x"}]', encoding="utf-8")
    assert w.main(argv) == 2 and "zestaw to lista" in capsys.readouterr().err


# ---------------------------------------------------------------- klucze notatek (.klucze.json)

MUZYKA = "podmioty/serwer muzyki navidrome"


def _muzyka(sk):
    notatka(sk, MUZYKA, "Serwer muzyki Navidrome", "Navidrome na serwerze domowym gra bibliotekę FLAC przez przeglądarkę, port 4533.",
            typ="podmiot")


def _wyniki(ix, q):
    return [r["sciezka"] for r in ix.szukaj(q)]


def test_klucze_notatki_w_szukaniu_i_w_sekcjach(skarbiec):
    """Klucze notatki (pytania, którymi właściciel mógłby o nią zapytać, i słowa spoza notatki) liczą się w indeksie słów:
    notatka o serwerze muzyki wraca na potoczne „nutki znowu nie ida” dopiero z kluczami, bo żadnego z tych słów w niej
    nie ma. Długa notatka w indeksie sekcjami wraca swoją sekcją, bo każda sekcja ma klucze notatki."""
    sk = skarbiec
    _muzyka(sk)
    czesc = "Ta część opisuje konfigurację, kopie i dostęp z telefonu w sieci domowej. " * 10
    notatka(sk, "projekty/domowy serwer", "Domowy serwer", "Serwer stoi w szafie.\n\n"
            + "".join(f"## Część {i}\n{czesc}\n\n" for i in range(3)), typ="projekt")
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        assert MUZYKA not in _wyniki(ix, "nutki znowu nie ida") and _wyniki(ix, "homelab") == []
        w.zapisz_klucze(sk, {MUZYKA: {"pytania": ["czemu nutki znowu nie idą?"], "slowa": ["nutki", "odtwarzacz"]},
                             "projekty/domowy serwer": {"pytania": ["gdzie stoi blaszak"], "slowa": ["homelab"]}})
        ix.odswiez()
        assert _wyniki(ix, "nutki znowu nie ida")[0] == MUZYKA
        wyn = _wyniki(ix, "homelab")
        assert len(wyn) == 1 and wyn[0].startswith("projekty/domowy serwer#Część ")
    finally:
        ix.zamknij()


def test_zmiana_kluczy_bez_czytania_notatek_i_bez_wektorow(skarbiec, monkeypatch):
    """Zmiana samego pliku kluczy (inne klucze, plik usunięty): odświeżenie indeksu przestawia ranking (nowe klucze
    trafiają, zdjęte już nie), nie czyta żadnej notatki od nowa i nie rusza wektorów (tekst wektora nie ma kluczy):
    tabela `wektory` bez zmian, a osadzanie po nim nie ma nic do zrobienia."""
    from atrapa_wektorow import AtrapaWektorow
    sk = skarbiec
    _muzyka(sk)
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        a = AtrapaWektorow()
        assert ix.odswiez_wektory(a)["nowe"] > 0
        wektory = [tuple(r) for r in ix.db.execute("SELECT * FROM wektory ORDER BY sciezka")]
        monkeypatch.setattr(sk, "wczytaj", lambda rel: pytest.fail(f"wczytaj({rel}) przy zmianie samych kluczy"))
        w.zapisz_klucze(sk, {MUZYKA: {"pytania": ["czemu nutki nie grają"], "slowa": ["odtwarzacz"]}})
        ix.odswiez()
        assert _wyniki(ix, "nutki")[:1] == [MUZYKA]
        w.zapisz_klucze(sk, {MUZYKA: {"pytania": ["gdzie leci muzyka"], "slowa": ["grajek"]}})
        ix.odswiez()
        assert MUZYKA not in _wyniki(ix, "nutki") and _wyniki(ix, "grajek") == [MUZYKA]
        (sk.root / w.PLIK_KLUCZY).unlink()
        ix.odswiez()
        assert _wyniki(ix, "grajek") == []
        a.wywolania.clear()
        assert ix.odswiez_wektory(a)["nowe"] == 0 and a.wywolania == []
        assert [tuple(r) for r in ix.db.execute("SELECT * FROM wektory ORDER BY sciezka")] == wektory
    finally:
        ix.zamknij()


def test_klucze_notatki_spoza_skarbca_pominiete_i_sprzatniete(skarbiec):
    """Wpis kluczy ścieżki, której nie ma w skarbcu (notatka usunięta, przeniesiona, literówka): indeks go pomija,
    status go nie liczy, a najbliższy zapis kluczy usuwa go z pliku. Notatka, która przybywa, dostaje swój wpis."""
    sk = skarbiec
    _muzyka(sk)
    (sk.root / w.PLIK_KLUCZY).write_text(json.dumps({MUZYKA: {"pytania": ["czemu nutki nie grają"], "slowa": []},
                                                    "podmioty/nie ma takiej": {"pytania": ["zebra pasiasta"], "slowa": ["zebra"]}},
                                                   ensure_ascii=False), encoding="utf-8")
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        assert _wyniki(ix, "zebra") == [] and _wyniki(ix, "nutki") == [MUZYKA]
        assert w.status(sk, ix)["klucze"]["z_kluczami"] == 1
        w.zapisz_klucze(sk, {MUZYKA: {"pytania": ["gdzie leci muzyka"], "slowa": ["grajek"]}})
        assert list(json.loads((sk.root / w.PLIK_KLUCZY).read_text(encoding="utf-8"))) == [MUZYKA]
    finally:
        ix.zamknij()


def test_zepsuty_plik_kluczy_nie_psuje_szukania(skarbiec, capsys):
    """Zepsuty plik kluczy (urwany JSON, lista zamiast słownika): ostrzeżenie zamiast wyjątku, szukanie po treści działa
    (także po pełnej przebudowie), kluczy w indeksie nie ma, a najbliższy zapis kluczy pisze plik od nowa."""
    sk = skarbiec
    _muzyka(sk)
    ix = w.Indeks(sk)
    try:
        w.zapisz_klucze(sk, {MUZYKA: {"pytania": ["czemu nutki nie grają"], "slowa": ["odtwarzacz"]}})
        ix.odswiez()
        assert _wyniki(ix, "odtwarzacz") == [MUZYKA]
        for zepsuty in ('{"podmioty/serwer muzyki navidrome": {"pytania": ["urwa', "[1, 2]"):
            (sk.root / w.PLIK_KLUCZY).write_text(zepsuty, encoding="utf-8")
            for pelny in (False, True):
                ix.odswiez(pelny=pelny)
                assert _wyniki(ix, "navidrome flac")[0] == MUZYKA and _wyniki(ix, "odtwarzacz") == []
            assert "plik kluczy" in capsys.readouterr().err and w.czytaj_klucze(sk) == {}
        w.zapisz_klucze(sk, {MUZYKA: {"pytania": ["gdzie leci muzyka"], "slowa": ["grajek"]}})
        ix.odswiez()
        assert _wyniki(ix, "grajek") == [MUZYKA]
    finally:
        ix.zamknij()


def test_zapis_kluczy_w_limitach_bez_sekretow_posortowany(skarbiec):
    """Plik kluczy: wpis w limitach (liczba pytań i słów, pytanie do 200 znaków, fraza do 60, bez powtórzeń bez względu na
    wielkość liter, odstępy i ogonki, tylko teksty), posortowany po ścieżce, UTF-8 bez sekwencji \\u; wpis z sekretem
    odrzucony, a dotychczasowy wpis tej notatki zostaje."""
    sk = skarbiec
    _muzyka(sk)
    notatka(sk, "pojecia/audyt strony", "Audyt strony", "Audyt to Lighthouse.", typ="pojecie")
    audyt = {"pytania": ["kto sprawdza strony"], "slowa": ["kontrola"]}
    assert w.zapisz_klucze(sk, {
        "pojecia/audyt strony": audyt,
        MUZYKA: {"pytania": ["czemu nutki nie idą", "Czemu  nutki nie IDA",
                             *(f"pytanie {i}: " + "x" * 300 for i in range(w.MAX_PYTAN_KLUCZY + 1))],
                 "slowa": ["nutki", "Nutki", 7, "y" * 100, *(f"slowo{i}" for i in range(w.MAX_SLOW_KLUCZY + 2))]}}) == []
    tekst = (sk.root / w.PLIK_KLUCZY).read_text(encoding="utf-8")
    dane = json.loads(tekst)
    assert list(dane) == [MUZYKA, "pojecia/audyt strony"] and "czemu nutki nie idą" in tekst
    pytania, slowa = dane[MUZYKA]["pytania"], dane[MUZYKA]["slowa"]
    assert pytania[0] == "czemu nutki nie idą" and len(pytania) == w.MAX_PYTAN_KLUCZY and len(pytania[1]) == 200
    assert slowa[:3] == ["nutki", "y" * 60, "slowo0"] and len(slowa) == w.MAX_SLOW_KLUCZY
    tajne = {"pytania": ["jaki jest klucz sk-ant-api03-" + "A" * 30], "slowa": ["klucz"]}
    assert w.zapisz_klucze(sk, {"pojecia/audyt strony": tajne}) == ["pojecia/audyt strony"]
    tekst = (sk.root / w.PLIK_KLUCZY).read_text(encoding="utf-8")
    assert "sk-ant" not in tekst and json.loads(tekst)["pojecia/audyt strony"] == audyt


def test_streszczenie_zachowuje_nazwy_takze_przy_odswiezeniu_starego_indeksu(skarbiec):
    sk = skarbiec
    rel = "projekty/odczyt"
    notatka(sk, rel, "Moduł `__init__`", "Otwórz src/_dane/__init__.py, **`_kod_zrodla`** i `plik_`. _Gotowe_.")
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        with ix.db:
            ix.db.execute("UPDATE pliki SET streszczenie = 'błędna nazwa' WHERE sciezka = ?", (rel,))
            ix.db.execute("UPDATE meta SET wartosc = '6-classic' WHERE klucz = 'wersja'")
    finally:
        ix.zamknij()
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        r = ix.db.execute("SELECT tytul, streszczenie FROM pliki WHERE sciezka = ?", (rel,)).fetchone()
        assert tuple(r) == ("Moduł __init__", "Otwórz src/_dane/__init__.py, _kod_zrodla i plik_. Gotowe.")
    finally:
        ix.zamknij()


def test_stary_indeks_bez_kolumny_kluczy_przebudowuje_sie_raz(skarbiec, monkeypatch):
    """Indeks sprzed kluczy (wersja 4, FTS bez kolumny `klucze`): szukanie działa jeszcze przed odświeżeniem, pierwsze
    odświeżenie raz buduje tabelę od nowa (klucze w rankingu), a kolejny proces już niczego nie przebudowuje."""
    sk = skarbiec
    _muzyka(sk)
    w.zapisz_klucze(sk, {MUZYKA: {"pytania": ["czemu nutki nie grają"], "slowa": ["odtwarzacz"]}})
    ix = w.Indeks(sk)
    ix.odswiez()
    ix.zamknij()
    db = sqlite3.connect(sk.stan / "wiedza.db")
    db.executescript("""
        CREATE TABLE stare AS SELECT sciezka, tytul, streszczenie, tresc, tagi FROM fts;
        DROP TABLE fts;
        CREATE VIRTUAL TABLE fts USING fts5(sciezka UNINDEXED, tytul, streszczenie, tresc, tagi,
            tokenize='unicode61 remove_diacritics 2');
        INSERT INTO fts(sciezka, tytul, streszczenie, tresc, tagi) SELECT * FROM stare;
        DROP TABLE stare;
        DROP TABLE klucze;
        DELETE FROM meta WHERE klucz = 'klucze';
        UPDATE meta SET wartosc = '4' WHERE klucz = 'wersja';
    """)
    db.close()
    ix = w.Indeks(sk)
    try:
        assert _wyniki(ix, "navidrome")[:1] == [MUZYKA] and _wyniki(ix, "odtwarzacz") == []
        ix.odswiez()
        assert _wyniki(ix, "odtwarzacz") == [MUZYKA]
        assert ix.db.execute("SELECT wartosc FROM meta WHERE klucz = 'wersja'").fetchone()[0] == w.WERSJA_INDEKSU
    finally:
        ix.zamknij()
    monkeypatch.setattr(sk, "wczytaj", lambda rel: pytest.fail(f"druga przebudowa: wczytaj({rel})"))
    ix = w.Indeks(sk)
    try:
        assert ix.odswiez()["zmienione"] == 0 and _wyniki(ix, "odtwarzacz") == [MUZYKA]
    finally:
        ix.zamknij()


def _skarbiec_kluczy(tmp_path, monkeypatch, model):
    """Skarbiec bez zasiewu z notatkami pojęć (`tytuly`) i notatkami, których nadrabianie kluczy nie bierze (hub, brief,
    źródło, szkic, archiwum); model nadrabiania = atrapa (zamiast model_profilu z kompilacja.py)."""
    sk = w.Skarbiec(tmp_path / "knowledge", tmp_path / "state")
    sk.root.mkdir(parents=True)
    for rel in ("pojecia/_hub-pojecia", "briefy/B-2026-09-30", "zrodla/pliki/surowy plik", "skrzynka/szkic", "archiwum/pojecia/stare"):
        notatka(sk, rel, rel.rsplit("/", 1)[-1], "Poza kluczami.")
    monkeypatch.setattr(w._modul_kompilacji(), "model_profilu", lambda _profil: model)
    return sk, ["--skarbiec", str(sk.root), "--stan", str(sk.stan), "klucze"]


def test_nadrabianie_pytan_w_jezyku_wlasciciela(tmp_path, monkeypatch):
    prompty = []

    def model(system, user):
        prompty.append(system)
        return json.dumps({"pytania": ["which flour"]})
    sk, argv = _skarbiec_kluczy(tmp_path, monkeypatch, model)
    sk.zapisz_plik("user/USER", "# User\n- **Language:** English\n")
    notatka(sk, "pojecia/bakery", "Bakery", "Bakery notes.")
    assert w.main(argv) == 0
    assert w.czytaj_klucze(sk)["pojecia/bakery"]["pytania"] == ["which flour"]
    assert prompty and all("in English" in tekst for tekst in prompty)


def test_nadrabianie_kluczy_brakujace_limit_i_blad_jednej_notatki(tmp_path, monkeypatch, capsys):
    """`wiedza.py klucze`: tylko notatki wyszukiwalne bez kluczy (bez hubów, briefów, źródeł, szkiców, archiwum i notatek,
    które klucze już mają); model dostaje tytuł, folder i początek treści (KLUCZE_TRESC znaków). `--limit` ogranicza
    przebieg, błąd jednej notatki nie zatrzymuje reszty (kod 1), kolejny przebieg robi tylko brakujące, a status liczy
    notatki z kluczami."""
    prompty = []

    def model(system, user):
        assert system == w._modul_kompilacji().SYSTEM_KLUCZE
        prompty.append(user)
        tytul = user.split("\n", 1)[0].removeprefix("Tytuł: ")
        if tytul == "Gamma":
            raise TimeoutError("model nie odpowiada")
        return "```json\n" + json.dumps({"pytania": [f"gdzie jest {tytul.lower()}"], "slowa": [f"{tytul.lower()}x"]}) + "\n```"
    sk, argv = _skarbiec_kluczy(tmp_path, monkeypatch, model)
    for tytul in ("Alfa", "Beta", "Gamma"):
        notatka(sk, f"pojecia/{tytul.lower()}", tytul, f"{tytul}: pojęcie do testu kluczy.", typ="pojecie")
    notatka(sk, "pojecia/delta", "Delta", "Delta: " + "długa treść notatki o pojęciu. " * 120, typ="pojecie")
    w.zapisz_klucze(sk, {"pojecia/alfa": {"pytania": ["co z alfą"], "slowa": []}})
    tytuly = lambda: sorted(p.split("\n", 1)[0].removeprefix("Tytuł: ") for p in prompty)      # noqa: E731

    assert w.main(argv + ["--limit", "2", "--watki", "2"]) == 0
    assert tytuly() == ["Beta", "Delta"]
    delta = next(p for p in prompty if p.startswith("Tytuł: Delta\n"))
    assert delta.startswith("Tytuł: Delta\nFolder: pojecia\n\n# Delta\n") and len(delta.split("\n\n", 1)[1]) == w.KLUCZE_TRESC
    assert w.czytaj_klucze(sk)["pojecia/beta"] == {"pytania": ["gdzie jest beta"], "slowa": ["betax"]}
    assert sorted(w.czytaj_klucze(sk)) == ["pojecia/alfa", "pojecia/beta", "pojecia/delta"]

    notatka(sk, "pojecia/epsilon", "Epsilon", "Epsilon: nowe pojęcie.", typ="pojecie")
    prompty.clear()
    capsys.readouterr()
    assert w.main(argv + ["--watki", "2"]) == 1
    out = capsys.readouterr().out
    assert tytuly() == ["Epsilon", "Gamma"] and "✗ pojecia/gamma: TimeoutError: model nie odpowiada" in out
    assert "pojecia/epsilon" in w.czytaj_klucze(sk) and "bez kluczy zostało 1 notatek" in out

    prompty.clear()
    assert w.main(argv) == 1 and tytuly() == ["Gamma"]
    capsys.readouterr()
    assert w.main(["--skarbiec", str(sk.root), "--stan", str(sk.stan), "status", "--json"]) == 0
    assert json.loads(capsys.readouterr().out)["klucze"] == {"notatek": 5, "z_kluczami": 4}


def test_nadrabianie_kluczy_przerwane_nie_traci_zrobionych(tmp_path, monkeypatch):
    """Przerwanie nadrabiania (Ctrl+C przy trzeciej notatce): klucze dwóch zrobionych wcześniej są w pliku, a następny
    przebieg pyta model tylko o resztę."""
    prompty, przerwij = [], ["A3"]

    def model(system, user):
        tytul = user.split("\n", 1)[0].removeprefix("Tytuł: ")
        prompty.append(tytul)
        if tytul in przerwij:
            raise KeyboardInterrupt
        return json.dumps({"pytania": [f"co z {tytul}"], "slowa": []})
    sk, argv = _skarbiec_kluczy(tmp_path, monkeypatch, model)
    for i in (1, 2, 3):
        notatka(sk, f"pojecia/a{i}", f"A{i}", f"Pojęcie A{i}.", typ="pojecie")
    with pytest.raises(KeyboardInterrupt):
        w.main(argv + ["--watki", "1"])
    assert sorted(w.czytaj_klucze(sk)) == ["pojecia/a1", "pojecia/a2"]
    prompty.clear()
    przerwij.clear()
    assert w.main(argv) == 0 and prompty == ["A3"] and len(w.czytaj_klucze(sk)) == 3


def test_zadanie_bez_kredytow_idzie_do_zapasowego_dostawcy(monkeypatch):
    """Command Code 17.12 odpowiadał 400 „insufficient credits”: wyciąg i kompilacja idą do zapasowego z config.yaml,
    a inny błąd (np. zły format prośby) nie przeskakuje do zapasowego."""
    class Blad(Exception):
        def __init__(self, tekst, status):
            super().__init__(tekst)
            self.status_code = status

    wolania = []

    def call_llm(task=None, provider=None, model=None, **kw):
        wolania.append(provider)
        if provider is None:
            raise Blad("Error code: 400 - You have insufficient credits to make this request.", 400)
        return {"provider": provider, "model": model}

    cfg = {"auxiliary": {"jarvo_wiedza": {"provider": "commandcode"}},
           "fallback_providers": [{"provider": "commandcode", "model": "deepseek/deepseek-v4-flash"},
                                  {"provider": "numes", "model": "deepseek/deepseek-v4.1-flash:free"}]}
    monkeypatch.setitem(sys.modules, "agent.auxiliary_client", types.SimpleNamespace(call_llm=call_llm))
    monkeypatch.setitem(sys.modules, "hermes_cli.config", types.SimpleNamespace(load_config_readonly=lambda: cfg))
    assert w.zadanie_z_zapasem("jarvo_wiedza", messages=[]) == {"provider": "numes",
                                                                "model": "deepseek/deepseek-v4.1-flash:free"}
    assert wolania == [None, "numes"]

    def zly_format(task=None, provider=None, model=None, **kw):
        raise Blad("Error code: 400 - invalid message format", 400)

    monkeypatch.setitem(sys.modules, "agent.auxiliary_client", types.SimpleNamespace(call_llm=zly_format))
    with pytest.raises(Blad, match="invalid message format"):
        w.zadanie_z_zapasem("jarvo_wiedza", messages=[])
