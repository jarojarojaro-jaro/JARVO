"""Czytnik sesji Hermesa (hq/plugin/czytnik.py): droga zapasowa na atrapie state.db (tests/stan_hermesa.py, schemat
zrzucony z obrazu) daje to, co projekcja Hermesa; state.db zostaje bajt w bajt ten sam. Porównanie z projekcją
Hermesa: tutaj, gdy Hermes jest do zaimportowania, a w kontenerze `python3 czytnik.py --porownaj` (docs/HQ.md)."""
from contextlib import contextmanager
from enum import Enum
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import types

import pytest

import stan_hermesa
from conftest import load_script

REPO = Path(__file__).resolve().parent.parent
HERMES_SRC = os.environ.get("JARVO_TEST_HERMES_SRC")
HERMES_PY = os.environ.get("JARVO_HERMES_PYTHON")
cz = load_script("hq/plugin/czytnik.py", "jarvo_test_czytnik")


@pytest.fixture
def baza(tmp_path):
    return stan_hermesa.zbuduj(tmp_path / "state.db")


def _skrot(wiersze):
    return [(w["id"], w["rola"], w["tresc"], w["rodzaj"], w["podsumowanie"]) for w in wiersze]


OCZEKIWANE_INDEKS = [
    (1, "user", "Zrób stronę dla piekarni", None, False),
    (2, "assistant", "", None, False),
    (3, "tool", "index.html", None, False),
    (4, "assistant", "Gotowe, strona jest.", None, False),
    (8, "user", "Dodaj stopkę", None, False),           # kopia ogona w nowym pokoleniu zastępuje wiersz 5
    (9, "assistant", "Dodam stopkę.", None, False),
    (7, "user", "", "hidden", True),                      # samo przekazanie po kompresji
    (10, "user", "Popraw to\n[screenshot]", None, False),
    (12, "assistant", "(podwójnie)", None, False),        # metadane zakodowane dwa razy: SQL Hermesa ich nie widzi
    (13, "assistant", stan_hermesa.NIEUDANA, "failed_turn", False),
    (14, "user", "dopisz NIP", "steer", False),
    (15, "user", "Background task finished: raport.md", "async_delegation_complete", False),
    (16, "user", "Wcześniejsza wiadomość", None, True),   # streszczenie scalone: zostaje prawdziwa treść
    (17, "user", "A teraz kolory?", None, True),          # znacznik końca: żywe pytanie po streszczeniu
    (19, "assistant", "Kolory zmienione.", None, False),
]


def test_prosba_z_api_hermesa_10_jest_wiadomoscia_rozmowy():
    """Hermes 1.0 zapisuje prośbę z `/v1/runs` jako `internal_notification` z identyfikatorem przebiegu: na osi to
    dalej wiadomość rozmowy (inaczej prośba stoi jako „Komunikat systemowy”, a odpowiedź pokazuje się drugi raz);
    komunikat samego Hermesa (bez przebiegu) i inne rodzaje zostają."""
    api = {"gateway_input_owner": "19677576", "submission_id": "run_736bd3b6c9334699ad0c25f65aeb1846"}
    assert cz.rodzaj_wiersza("user", "internal_notification", api) is None
    assert cz.rodzaj_wiersza("user", "internal_notification", {"gateway_input_owner": "x"}) == "internal_notification"
    assert cz.rodzaj_wiersza("user", "internal_notification", None) == "internal_notification"
    assert cz.rodzaj_wiersza("user", "steer", api) == "steer"
    assert cz.rodzaj_wiersza("assistant", "internal_notification", api) == "internal_notification"
    assert cz.rodzaj_wiersza("user", None, api) is None
    w = cz.normalizuj({"id": 7, "role": "user", "content": "Zrób stronę", "timestamp": 5.0,
                       "display_kind": "internal_notification", "display_metadata": json.dumps(api)}, "s1")
    assert w["rodzaj"] is None and w["tresc"] == "Zrób stronę" and w["meta"]["submission_id"].startswith("run_")


def test_wynik_dotyczy_jednej_tury(baza):
    with sqlite3.connect(baza) as db:
        def wpis(rola, tekst, rodzaj=None, calls=None, meta=None):
            return db.execute("INSERT INTO messages (session_id,role,content,display_kind,tool_calls,display_metadata,"
                              "timestamp) VALUES ('s-pusta',?,?,?,?,?,100)", (rola, tekst, rodzaj, calls, meta)).lastrowid
        start = wpis("user", "Pierwsze")
        wpis("assistant", "Sprawdzam", calls="[{}]")
        wpis("assistant", "Ukryty", "hidden")
        wpis("assistant", "Tylko model", meta='{"model_only":true}')
        drugie = wpis("user", "Drugie")
        wpis("user", "Dodatek", "steer")
        wpis("assistant", "Wynik")
    assert not cz.odpowiedz_po(baza, ["s-pusta"], start)
    assert cz.odpowiedz_po(baza, ["s-pusta"], drugie)


def test_dopisek_w_zwyklym_wierszu_i_niepelny_rodowod(baza):
    znak = "[Panel: dopisek p_0123456789abcdef01234]"
    with sqlite3.connect(baza) as db:
        db.execute("INSERT INTO messages (session_id,role,content,timestamp) VALUES ('s-pusta','user',?,101)",
                   ("Add blue\n" + znak,))
    assert cz.steery_po(baza, ["s-pusta"], 102) == []
    assert cz.steery_po(baza, ["s-pusta", "utracona"], 102) is None
    tekst, = cz.steery_po(baza, ["s-pusta"], 100)
    assert znak in tekst and cz.tekst_steera(tekst) == "Add blue"


@pytest.mark.skipif(os.name != "posix", reason="sprawdzenie istnienia PID sygnałem 0")
def test_martwy_proces_nie_blokuje_nowej_tury(baza, monkeypatch):
    def sygnal(pid, numer):
        assert numer == 0
        if pid == 11:
            raise ProcessLookupError
        raise PermissionError

    with sqlite3.connect(baza) as db:
        for i, sid in enumerate(("s-pusta", "s-indeks"), 11):
            db.execute("INSERT INTO session_turn_leases (conversation_id,holder,acquired_at,expires_at) "
                       "VALUES (?,?,1,200)", (sid, f"pid={i}:turn=x:platform=api_server"))
    monkeypatch.setattr(cz.os, "kill", sygnal)
    assert [d["sesja_id"] for d in cz.dzierzawy(baza, ["s-pusta", "s-indeks"], 100)] == ["s-indeks"]


def test_sesja_z_indeksem_wyswietlania(baza):
    wiersze = cz.czytaj_zapasowo(baza, "s-indeks")
    assert _skrot(wiersze) == OCZEKIWANE_INDEKS
    pierwszy = wiersze[1]
    assert pierwszy["tool_calls"] == stan_hermesa.WYWOLANIE and pierwszy["skompaktowany"] and not pierwszy["aktywny"]
    assert wiersze[2]["tool_call_id"] == "call_1" and wiersze[2]["tool_name"] == "terminal"
    assert wiersze[-1]["meta"] == {"reactions": ["👍"]}
    assert all(set(w) == {"id", "sesja_id", "rola", "tresc", "tool_calls", "mysl", "tool_call_id", "tool_name", "ts",
                          "rodzaj", "meta", "podsumowanie", "aktywny", "skompaktowany", "klucz"} for w in wiersze)
    assert len({w["klucz"] for w in wiersze}) == len(wiersze)


def test_stara_sesja_bez_indeksu_deduplikuje_po_tozsamosci(baza):
    wiersze = cz.czytaj_zapasowo(baza, "s-stara")
    # te same pozycje (id przesunięte o 19), ale „(podwójnie)” znika: Python Hermesa dekoduje metadane dwa razy
    oczekiwane = [(i + 19, *reszta) for i, *reszta in OCZEKIWANE_INDEKS if i != 12]
    assert _skrot(wiersze) == oczekiwane


def test_pusta_i_brakujaca_sesja(baza):
    assert cz.czytaj_zapasowo(baza, "s-pusta") == []
    assert cz.czytaj_zapasowo(baza, "s-nie-ma") is None


def test_odczyt_nie_zmienia_state_db(baza):
    przed = (baza.read_bytes(), baza.stat().st_mtime_ns, sorted(p.name for p in baza.parent.iterdir()))
    for sid in ("s-indeks", "s-stara", "s-pusta", "s-nie-ma"):
        cz.czytaj_zapasowo(baza, sid)
    cz.sprawdz_schemat(baza)
    assert (baza.read_bytes(), baza.stat().st_mtime_ns, sorted(p.name for p in baza.parent.iterdir())) == przed


def test_porownaj_bez_hermesa_mowi_ze_nierowne_ale_baza_bez_zmian(baza):
    if cz.hermes_dostepny():
        pytest.skip("Hermes jest do zaimportowania: test niżej porównuje naprawdę")
    wynik = cz.porownaj(baza, "s-indeks")
    assert wynik["state_db_bez_zmian"] and wynik["zapasowo"] == len(OCZEKIWANE_INDEKS)
    assert not wynik["rowne"] and wynik["blad_hermesa"]


@pytest.mark.skipif(not cz.hermes_dostepny(), reason="Hermes nie do zaimportowania (porównanie w kontenerze)")
@pytest.mark.parametrize("sid", ["s-indeks", "s-stara", "s-pusta", "s-nie-ma"])
def test_projekcja_hermesa_rowna_zapasowej(baza, sid):
    wynik = cz.porownaj(baza, sid)
    assert wynik["rowne"] and wynik["state_db_bez_zmian"], wynik


def test_streszczenia_i_nieudana_tura_jak_w_hermesie():
    assert cz.czy_streszczenie("[CONTEXT SUMMARY]: x")
    assert cz.czy_streszczenie(f"poprzednie\n{cz.GRANICA_SCALENIA}\n[CONTEXT COMPACTION — REFERENCE ONLY] …")
    assert not cz.czy_streszczenie(f"poprzednie\n{cz.GRANICA_SCALENIA}\nzwykły tekst")
    assert not cz.czy_streszczenie("cytuję [CONTEXT SUMMARY]: w środku")
    for komunikat in cz.NIEUDANA_TURA:
        m = cz.projektuj({"role": "assistant", "content": f"  {komunikat}\n"})
        assert m["display_kind"] == "failed_turn"
    assert len(cz.NIEUDANA_TURA) == 4
    # odpowiedź, która tylko cytuje komunikat, zostaje odpowiedzią; oznaczony wiersz nie dostaje nowego typu
    assert "display_kind" not in cz.projektuj({"role": "assistant", "content": "Hermes: " + cz.NIEUDANA_TURA[0]})
    assert cz.projektuj({"role": "assistant", "content": cz.NIEUDANA_TURA[0], "display_kind": "x"})["display_kind"] == "x"
    # streszczenie z typem innym niż hidden i bez treści do pokazania zachowuje swój typ
    assert cz.projektuj({"role": "user", "content": "[CONTEXT SUMMARY]: a", "display_kind": "auto_continue"}
                        )["display_kind"] == "auto_continue"


def test_tekst_tresci_z_obrazami():
    assert cz.tekst_tresci([{"type": "text", "text": "Popraw"}, {"type": "image_url", "image_url": {"url": "x"}},
                            {"type": "input_image"}]) == "Popraw\n[screenshot]\n[screenshot]"
    assert cz.tekst_tresci(None) == "" and cz.tekst_tresci(5) == "5"


def test_tresc_listowa_zakodowana_przez_hermesa(tmp_path):
    baza = stan_hermesa.zbuduj(tmp_path / "state.db")
    conn = sqlite3.connect(baza)
    czesci = [{"type": "text", "text": "z obrazem"}, {"type": "image_url", "image_url": {"url": "data:,"}}]
    conn.execute("INSERT INTO messages (session_id, role, content, timestamp) VALUES ('s-pusta', 'user', ?, 5.0)",
                 (cz.PREFIKS_JSON + json.dumps(czesci),))
    conn.commit()
    conn.close()
    (w,) = cz.czytaj_zapasowo(baza, "s-pusta")
    assert w["tresc"] == "z obrazem\n[screenshot]"


def test_czytnik_profili_sprawdza_nazwe_i_schemat(tmp_path):
    root = tmp_path / "profiles"
    (root / "test-e2e-a").mkdir(parents=True)
    stan_hermesa.zbuduj(root / "test-e2e-a" / "state.db")
    logi = []
    c = cz.Czytnik(root, lambda: ["test-e2e-a", "jarvo-web"], tryb="zapasowy", log=logi.append)
    assert c.tryb == "zapasowy"
    assert _skrot(c.sesja("test-e2e-a", "s-indeks")) == OCZEKIWANE_INDEKS
    assert c.sesja("jarvo-web", "s-indeks") is None                     # profil bez state.db
    linia = c.linia("test-e2e-a", ["s-nie-ma", "s-pusta"])
    assert [(x["sesja_id"], x["stan"]) for x in linia] == [("s-nie-ma", cz.BRAK_SESJI), ("s-pusta", "ok")]
    for zly in ("jarvo-ads", "../etc", "Test", ""):
        with pytest.raises(ValueError):
            c.sesja(zly, "s-indeks")
    # schemat po aktualizacji Hermesa bez wymaganej kolumny
    (root / "jarvo-web").mkdir()
    conn = sqlite3.connect(root / "jarvo-web" / "state.db")
    conn.executescript("CREATE TABLE sessions (id TEXT); CREATE TABLE messages (id INTEGER, session_id TEXT);")
    conn.close()
    with pytest.raises(cz.SchematZmieniony):
        c.sesja("jarvo-web", "x")
    assert "messages.display_order" in c.schemat("jarvo-web")


def test_pula_polaczen_i_pamiec_sesji(tmp_path):
    """Połączenia tylko do odczytu wracają do puli (bez otwartej transakcji). Sesja z pamięci tylko przy tej samej
    wersji state.db: zapis bramy (inne połączenie) = świeży odczyt."""
    root = tmp_path / "profiles"
    (root / "test-e2e-a").mkdir(parents=True)
    baza = stan_hermesa.zbuduj(root / "test-e2e-a" / "state.db")
    with cz._odczyt(baza) as a:
        assert not a.in_transaction
    with cz._odczyt(baza) as b:
        assert b is a                                              # z puli, bez ponownego parsowania schematu
        with cz._odczyt(baza) as c:                                # równoległe użycie: osobne połączenie
            assert c is not a
    with pytest.raises(sqlite3.OperationalError):
        with cz._odczyt(baza) as d:
            d.execute("SELECT * FROM nie_ma_takiej")
    with cz._odczyt(baza) as e:
        assert e is not d                                          # połączenie po błędzie nie wraca do puli
    czyt = cz.Czytnik(root, lambda: ["test-e2e-a"], tryb="zapasowy")
    pierwsza = czyt.sesja("test-e2e-a", "s-pusta")
    assert pierwsza == [] and czyt.sesja("test-e2e-a", "s-pusta") is pierwsza
    assert czyt.zuzycie("test-e2e-a", ["s-pusta"])["znaki"] == 0
    conn = sqlite3.connect(baza)
    conn.execute("INSERT INTO messages (session_id, role, content, timestamp) VALUES ('s-pusta', 'user', 'nowa', 5.0)")
    conn.commit()
    conn.close()
    assert [w["tresc"] for w in czyt.sesja("test-e2e-a", "s-pusta")] == ["nowa"]
    assert czyt.zuzycie("test-e2e-a", ["s-pusta"])["znaki"] == 4
    cz.zamknij_pule()


@pytest.mark.posix_only
def test_podmieniony_state_db_to_nowe_polaczenie_i_swiezy_odczyt(tmp_path):
    """state.db podmieniony pod działającym panelem (odtworzenie z kopii): inny i-węzeł, pula i pamięć go nie mylą.
    Tylko POSIX: Windows nie pozwala podmienić pliku z otwartym połączeniem (SQLite otwiera go bez FILE_SHARE_DELETE,
    `os.replace` kończy się WinError 5), więc do podmiany pod działającym panelem tam nie dochodzi."""
    root = tmp_path / "profiles"
    (root / "test-e2e-a").mkdir(parents=True)
    baza = stan_hermesa.zbuduj(root / "test-e2e-a" / "state.db")
    conn = sqlite3.connect(baza)
    conn.execute("INSERT INTO messages (session_id, role, content, timestamp) VALUES ('s-pusta', 'user', 'nowa', 5.0)")
    conn.commit()
    conn.close()
    czyt = cz.Czytnik(root, lambda: ["test-e2e-a"], tryb="zapasowy")
    with cz._odczyt(baza) as a:
        assert a.execute("SELECT COUNT(*) FROM messages WHERE session_id = 's-pusta'").fetchone()[0] == 1
    assert [w["tresc"] for w in czyt.sesja("test-e2e-a", "s-pusta")] == ["nowa"]
    nowa = stan_hermesa.zbuduj(tmp_path / "inna.db")
    nowa.replace(baza)
    assert czyt.sesja("test-e2e-a", "s-pusta") == []
    with cz._odczyt(baza) as f:
        assert f is not a
        assert f.execute("SELECT COUNT(*) FROM messages WHERE session_id = 's-pusta'").fetchone()[0] == 0
    cz.zamknij_pule()


def test_schemat_atrapy_ma_wymagane_kolumny(baza):
    assert cz.sprawdz_schemat(baza) == []


def test_tryb_auto_bez_hermesa_to_zapasowy(tmp_path):
    if cz.hermes_dostepny():
        pytest.skip("Hermes dostępny")
    assert cz.Czytnik(tmp_path, lambda: [], tryb="auto").tryb == "zapasowy"
    with pytest.raises(RuntimeError):
        cz.Czytnik(tmp_path, lambda: [], tryb="hermes")
    with pytest.raises(ValueError):
        cz.Czytnik(tmp_path, lambda: [], tryb="inny")


def test_cli(baza, capsys):
    assert cz.main(["--schemat", str(baza)]) == 0
    assert cz.main(["--zapasowo", str(baza), "s-pusta"]) == 0
    assert "[]" in capsys.readouterr().out


def test_kontekst_tury_dopisany_do_wiersza_z_obrazem_nie_jest_tekstem_wlasciciela():
    """Hermes utrwala kontekst tury (pamięć) w wierszu z obrazem: bez jego zdjęcia skrót nie pasował do `payload_sha`,
    więc panel pokazywał naszą wiadomość drugi raz, z odznaką „z Telegrama” i surowym blokiem <memory-context>."""
    kontekst = "<memory-context>\n[System note: recalled memory]\n## Nowe orzeczenia\n- x\n</memory-context>"
    utrwalona = "Sluchaj, dodaj to\n[screenshot]\n" + kontekst
    lista = [{"type": "text", "text": "Sluchaj, dodaj to"}, {"type": "image_url", "image_url": {"url": "data:"}},
             {"type": "text", "text": kontekst}]
    for tresc in (utrwalona, lista):
        assert cz.normalizuj({"role": "user", "content": tresc}, "s")["tresc"] == "Sluchaj, dodaj to\n[screenshot]"
    # odpowiedź asystenta (np. atrapa powtarzająca prośbę) zostaje cała: linie po znaczniku to jej treść
    odp = "Atrapa: x\n<memory-context>\n...\n</memory-context>\nPlik: /tmp/a.html"
    assert cz.normalizuj({"role": "assistant", "content": odp}, "s")["tresc"] == odp


def test_state_db_z_pamieci_i_uniewaznienie_po_zmianie(tmp_path, monkeypatch):
    """Powtarzane `state_db(profil)` bez zmian nie woła `Path.resolve()`; zmiana katalogu albo dowiązania
    unieważnia pamięć i ponownie sprawdza granicę katalogu profili."""
    from pathlib import Path

    root = tmp_path / "profiles"
    (root / "test-e2e-a").mkdir(parents=True)
    baza = stan_hermesa.zbuduj(root / "test-e2e-a" / "state.db")
    lista = ["test-e2e-a", "jarvo-web"]
    c = cz.Czytnik(root, lambda: list(lista), tryb="zapasowy")

    assert c.state_db("test-e2e-a") == baza.resolve()
    assert c.state_db("jarvo-web") == (root / "jarvo-web" / "state.db").resolve()

    wywolania = [0]
    oryg_resolve = Path.resolve

    def licz_resolve(self_p, *a, **k):
        wywolania[0] += 1
        return oryg_resolve(self_p, *a, **k)

    monkeypatch.setattr(Path, "resolve", licz_resolve)

    for _ in range(10):
        assert c.state_db("test-e2e-a") == oryg_resolve(baza)
        assert c.state_db("jarvo-web") == oryg_resolve(root / "jarvo-web" / "state.db")
    assert wywolania[0] == 0

    # Podmiana state.db na dowiązanie poza katalogiem profili unieważnia pamięć i odrzuca profil
    if hasattr(Path, "symlink_to"):
        obcy = tmp_path / "obcy.db"
        obcy.write_text("x", encoding="utf-8")
        baza.unlink()
        baza.symlink_to(obcy)
        with pytest.raises(ValueError):
            c.state_db("test-e2e-a")
        assert wywolania[0] >= 1

        # Przywrócenie zwykłego pliku wraca do poprawnej ścieżki i znowu trafia do pamięci
        baza.unlink()
        stan_hermesa.zbuduj(baza)
        wywolania[0] = 0
        assert c.state_db("test-e2e-a") == oryg_resolve(baza)
        assert wywolania[0] >= 1
        wywolania[0] = 0
        assert c.state_db("test-e2e-a") == oryg_resolve(baza)
        assert wywolania[0] == 0

        # Katalog profilu podmieniony na dowiązanie poza root
        obcy_kat = tmp_path / "obcy_profil"
        obcy_kat.mkdir()
        (root / "jarvo-web").symlink_to(obcy_kat)
        with pytest.raises(ValueError):
            c.state_db("jarvo-web")

    # Usunięcie agenta z listy dalej odrzuca mimo wpisu w pamięci
    lista.remove("test-e2e-a")
    with pytest.raises(ValueError):
        c.state_db("test-e2e-a")


# ---------------------------------------------------------------- regresje interfejsu persistence_assembly (1.0.8)

def _zbuduj_atrape_persistence(baza_ref: list[Path], zdarzenia: list[tuple]):
    """Minimalne atrapy `persistence_assembly.open_persistence_reader`, `TranscriptRead`, `TranscriptView`
    i `_project_for_display`, wiernie odzwierciedlające kontrakt Hermesa 1.0.8."""
    class _View(Enum):
        ACTIVE = "active"
        DISPLAY = "display"
        ALL = "all"

    class _Read:
        def __init__(self, view=_View.ACTIVE):
            self.view = view

    class _Row:
        def __init__(self, d: dict):
            self._d = d

        def as_wire_row(self) -> dict:
            return dict(self._d)

    class _Sessions:
        def __init__(self, sciezka: Path):
            self._sciezka = sciezka

        def get(self, sid: str):
            zdarzenia.append(("sessions.get", sid))
            with cz._odczyt(self._sciezka) as conn:
                r = conn.execute("SELECT id FROM sessions WHERE id = ?", (sid,)).fetchone()
            return {"id": r["id"]} if r is not None else None

    class _Messages:
        def __init__(self, sciezka: Path):
            self._sciezka = sciezka

        def read_transcript(self, sid: str, request=None):
            zdarzenia.append(("messages.read_transcript", sid, request.view if request is not None else None))
            assert request is not None and request.view is _View.DISPLAY
            with cz._odczyt(self._sciezka) as conn:
                return tuple(_Row(cz._jak_hermes(r)) for r in cz._wiersze_widoku(conn, sid))

    class _Store:
        def __init__(self, sciezka: Path):
            self.sessions = _Sessions(sciezka)
            self.messages = _Messages(sciezka)

    @contextmanager
    def open_reader(target, *, record_init_error=True):
        zdarzenia.append(("open", Path(target), record_init_error))
        baza_ref.append(Path(target))
        try:
            yield _Store(Path(target))
        finally:
            zdarzenia.append(("close", Path(target)))

    def projekcja(rows, *, home=None):
        zdarzenia.append(("project", home, len(rows)))
        return [cz.projektuj(m) for m in rows]

    return open_reader, _Read, _View, projekcja


def test_czytnik_nie_importuje_hermes_state_i_laduje_persistence_assembly(monkeypatch):
    """`_hermes()` ładuje wyłącznie `persistence_assembly`, `persistence.conversation.messages` i
    `hermes_cli.web_routers.sessions` (nigdy `hermes_state`)."""
    zrodlo = (REPO / "hq" / "plugin" / "czytnik.py").read_text(encoding="utf-8")
    assert "hermes_state" not in zrodlo and "SessionDB" not in zrodlo

    baza_ref, zdarzenia = [], []
    open_reader, _Read, _View, projekcja = _zbuduj_atrape_persistence(baza_ref, zdarzenia)

    mod_pa = types.ModuleType("persistence_assembly")
    mod_pa.open_persistence_reader = open_reader
    mod_p = types.ModuleType("persistence")
    mod_pc = types.ModuleType("persistence.conversation")
    mod_pcm = types.ModuleType("persistence.conversation.messages")
    mod_pcm.TranscriptRead = _Read
    mod_pcm.TranscriptView = _View
    mod_hc = types.ModuleType("hermes_cli")
    mod_wr = types.ModuleType("hermes_cli.web_routers")
    mod_ws = types.ModuleType("hermes_cli.web_routers.sessions")
    mod_ws._project_for_display = projekcja

    for nazwa, mod in (
        ("persistence_assembly", mod_pa),
        ("persistence", mod_p),
        ("persistence.conversation", mod_pc),
        ("persistence.conversation.messages", mod_pcm),
        ("hermes_cli", mod_hc),
        ("hermes_cli.web_routers", mod_wr),
        ("hermes_cli.web_routers.sessions", mod_ws),
        ("hermes_state", None),
    ):
        monkeypatch.setitem(sys.modules, nazwa, mod)

    assert cz.hermes_dostepny() is True
    assert cz._hermes() == (open_reader, _Read, _View, projekcja)


@pytest.mark.parametrize("sid", ["s-indeks", "s-stara", "s-pusta", "s-nie-ma"])
def test_czytaj_hermes_i_porownaj_przez_open_persistence_reader(baza, monkeypatch, sid):
    """Droga Hermesa (czytaj_hermes i porownaj) otwiera `open_persistence_reader(..., record_init_error=False)`,
    sprawdza `store.sessions.get(sid)`, czyta `TranscriptView.DISPLAY` przez `as_wire_row()`, zamyka uchwyt
    i daje wynik identyczny z drogą zapasową bez dotykania pliku `state.db`."""
    baza_ref, zdarzenia = [], []
    open_reader, _Read, _View, projekcja = _zbuduj_atrape_persistence(baza_ref, zdarzenia)
    monkeypatch.setattr(cz, "_hermes", lambda: (open_reader, _Read, _View, projekcja))

    wynik = cz.porownaj(baza, sid)
    assert wynik["rowne"] is True and wynik["blad_hermesa"] is None and wynik["state_db_bez_zmian"] is True
    assert ("open", baza, False) in zdarzenia and ("close", baza) in zdarzenia
    assert ("sessions.get", sid) in zdarzenia
    if sid == "s-nie-ma":
        assert not any(z[0] == "messages.read_transcript" for z in zdarzenia)
    else:
        assert ("messages.read_transcript", sid, _View.DISPLAY) in zdarzenia


def test_czytnik_tryb_hermes_spada_na_zapasowy_po_bledzie_readera(tmp_path, monkeypatch):
    """Gdy `open_persistence_reader` rzuci wyjątek (np. uszkodzony store), `Czytnik` w trybie `hermes`
    loguje awarię, przełącza się na `zapasowy` i nadal zwraca poprawne pozycje sesji."""
    baza_ref, zdarzenia = [], []
    _open, _Read, _View, projekcja = _zbuduj_atrape_persistence(baza_ref, zdarzenia)

    @contextmanager
    def padajacy_reader(_target, *, record_init_error=True):
        raise RuntimeError("boom reader")
        yield  # pragma: no cover

    monkeypatch.setattr(cz, "_hermes", lambda: (padajacy_reader, _Read, _View, projekcja))
    root = tmp_path / "profiles"
    (root / "jarvo").mkdir(parents=True)
    stan_hermesa.zbuduj(root / "jarvo" / "state.db")
    logi: list[str] = []
    c = cz.Czytnik(root, lambda: ["jarvo"], tryb="hermes", log=logi.append)
    try:
        assert c.tryb == "hermes"
        wiersze = c.sesja("jarvo", "s-indeks")
        assert _skrot(wiersze) == OCZEKIWANE_INDEKS
        assert c.tryb == "zapasowy"
        assert any("RuntimeError" in wpis for wpis in logi)
    finally:
        c.zamknij()
        cz.zamknij_pule()


PROBA_HERMESA_108 = r'''
import importlib.util, json, os, sys
from pathlib import Path

home = Path(sys.argv[3])
os.environ["HERMES_HOME"] = str(home)
sys.path.insert(0, str(Path(sys.argv[2]).parent))

def _load(sciezka, nazwa):
    spec = importlib.util.spec_from_file_location(nazwa, sciezka)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod

cz = _load(sys.argv[1], "jarvo_czytnik_108")
stan = _load(sys.argv[2], "jarvo_stan_108")

wynik = {"dostepny": cz.hermes_dostepny(), "hermes_state_przed": "hermes_state" in sys.modules}
prof_atrapa = home / "profiles" / "jarvo"
prof_atrapa.mkdir(parents=True, exist_ok=True)
baza = stan.zbuduj(prof_atrapa / "state.db")
wynik["porownaj"] = {sid: cz.porownaj(baza, sid) for sid in ("s-indeks", "s-stara", "s-pusta", "s-nie-ma")}

from persistence_assembly import open_persistence, profile_scope
from persistence.conversation.messages import NewMessage
from persistence.conversation.sessions import NewSession

prof_live = home / "profiles" / "probe"
prof_live.mkdir(parents=True, exist_ok=True)
with open_persistence(profile_scope(home=prof_live), eager=True) as store:
    store.sessions.create(NewSession(session_id="s-live", source="api_server"))
    store.messages.append("s-live", NewMessage(role="user", content="Cześć"))
    store.messages.append("s-live", NewMessage(role="assistant", content="Hej"))
    store.messages.append("s-live", NewMessage(
        role="user",
        content=[{"type": "text", "text": "Obraz"}, {"type": "image_url", "image_url": {"url": "data:image/png;base64,AA=="}}],
    ))

czyt = cz.Czytnik(home / "profiles", lambda: ["probe"], tryb="hermes")
try:
    p1 = czyt.sesja("probe", "s-live")
    por_live = cz.porownaj(prof_live / "state.db", "s-live", home=prof_live)
    with open_persistence(profile_scope(home=prof_live), eager=True) as store:
        store.messages.append("s-live", NewMessage(role="assistant", content="Widzę obraz"))
    p2 = czyt.sesja("probe", "s-live")
    pelny2 = cz.czytaj_hermes(prof_live / "state.db", "s-live", home=prof_live)
    wynik["live"] = {
        "tryb": czyt.tryb,
        "odczyty": dict(czyt.odczyty),
        "tresci_1": [w["tresc"] for w in p1],
        "tresci_2": [w["tresc"] for w in p2],
        "przyrost_rowny_pelnemu": p2 == pelny2,
        "porownaj": por_live,
    }
finally:
    czyt.zamknij()
    cz.zamknij_pule()

wynik["hermes_state_po"] = "hermes_state" in sys.modules
print(json.dumps(wynik, ensure_ascii=False))
'''


@pytest.mark.skipif(
    not (HERMES_SRC and HERMES_PY),
    reason="ustaw JARVO_TEST_HERMES_SRC i JARVO_HERMES_PYTHON, aby sprawdzić czytnik na prawdziwym Hermesie 1.0.8",
)
def test_prawdziwy_hermes_108_czyta_przez_persistence_assembly(tmp_path):
    """Pełna próba z prawdziwym kodem Hermesa 1.0.8 offline (w tmp, bez sieci): `porownaj` na bazie z atrapy
    oraz pełny i przyrostowy odczyt sesji zapisanej przez `persistence_assembly.open_persistence` bez importu
    `hermes_state`."""
    r = subprocess.run(
        [HERMES_PY, "-c", PROBA_HERMESA_108, str(REPO / "hq" / "plugin" / "czytnik.py"),
         str(REPO / "tests" / "stan_hermesa.py"), str(tmp_path / "dane")],
        capture_output=True, text=True, cwd=HERMES_SRC, timeout=180,
        env={**os.environ, "PYTHONPATH": HERMES_SRC, "HERMES_HOME": str(tmp_path / "dane")},
    )
    assert r.returncode == 0, r.stderr[-3000:]
    w = json.loads(r.stdout.strip().splitlines()[-1])
    assert w["dostepny"] is True
    assert w["hermes_state_przed"] is False and w["hermes_state_po"] is False
    for sid, por in w["porownaj"].items():
        assert por["rowne"] is True and por["state_db_bez_zmian"] is True, (sid, por)
    live = w["live"]
    assert live["tryb"] == "hermes"
    assert live["tresci_1"] == ["Cześć", "Hej", "Obraz\n[screenshot]"]
    assert live["tresci_2"] == ["Cześć", "Hej", "Obraz\n[screenshot]", "Widzę obraz"]
    assert live["przyrost_rowny_pelnemu"] is True
    assert live["odczyty"].get("pelny") == 1 and live["odczyty"].get("przyrost") == 1
    assert live["porownaj"]["rowne"] is True and live["porownaj"]["state_db_bez_zmian"] is True
