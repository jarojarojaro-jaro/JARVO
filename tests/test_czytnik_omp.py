"""hq/plugin/czytnik_omp.py: aktywna gałąź, obwiednie skrzynki, kompresja kroków, brak wyników i argumentów narzędzi
na osi, szczegóły kroku na żądanie (z offsetów, przyrostowo), nieznany format, odczyt przyrostowy."""
from __future__ import annotations

import json
from datetime import datetime

import pytest

from conftest import load_script

cz = load_script("hq/plugin/czytnik_omp.py", "jarvo_test_czytnik_omp")


def msg(i, rodzic, rola, tresc, **reszta):
    return {"type": "message", "id": i, "parentId": rodzic, "timestamp": f"t{i}",
            "message": {"role": rola, "content": tresc, **reszta}}


def zapisz(plik, wpisy):
    with plik.open("a", encoding="utf-8") as f:
        for w in wpisy:
            f.write(json.dumps(w, ensure_ascii=False) + "\n")


@pytest.fixture(autouse=True)
def _czysto():
    cz.zapomnij()


def sesja(tmp_path):
    p = tmp_path / "2026_01a13b13.jsonl"
    zapisz(p, [
        {"type": "title", "v": 1, "title": "x"},
        {"type": "session", "version": 3, "id": "01a13b13", "timestamp": "t", "cwd": "/tmp", "parentSession": "01a0"},
        msg("u1", None, "user", [{"type": "text", "text":
            "Wiadomości od właściciela (panel, telegram). Zrób je.\n\n[Panel · gpu · 2026-11-17 · wiadomość 1/2]\n"
            "sprawdź GPU\n\n---\n\n[Telegram · gpu · 2026-11-17 · wiadomość 2/2]\nlink"}]),
        msg("a1", "u1", "assistant", [{"type": "thinking", "thinking": "myślę SEKRET"},
                                      {"type": "toolCall", "id": "c1", "name": "bash", "intent": "Sprawdzam GPU",
                                       "arguments": {"command": "cat SEKRET"}}]),
        msg("r1", "a1", "toolResult", [{"type": "text", "text": "SEKRET wynik"}], toolCallId="c1"),
        msg("a2", "r1", "assistant", [{"type": "toolCall", "id": "c2", "name": "read", "intent": "Czytam log",
                                       "arguments": {"path": "/SEKRET"}}]),
        msg("r2", "a2", "toolResult", [{"type": "text", "text": "SEKRET"}]),
        msg("x1", "r2", "assistant", [{"type": "text", "text": "porzucona gałąź"}]),
        {"type": "compaction", "id": "c9", "parentId": "r2", "timestamp": "t", "shortSummary": "streszczenie",
         "summary": "długie SEKRET", "tokensBefore": 611035, "tokensAfter": 43506},
        msg("a3", "c9", "assistant", [{"type": "text", "text": "Plan: restart bramy. [[czeka-na-tak]]"}]),
        msg("u2", "a3", "user", [{"type": "text", "text": "tak z terminala"}]),
    ])
    return p


def test_os_aktywnej_galezi_bez_wynikow_narzedzi(tmp_path):
    o = cz.os_sesji(sesja(tmp_path))
    assert o["blad"] is None and o["pelny"] is True and o["sesja"] == "01a13b13"
    assert [w["typ"] for w in o["wpisy"]] == ["uzytkownik", "kroki", "streszczenie", "asystent", "uzytkownik"]
    u, kroki, s, a, t = o["wpisy"]
    assert (s["przed"], s["po"]) == (611035, 43506)               # panel pisze „611k → 44k”
    assert u["zrodlo"] == "panel" and u["tekst"] == "sprawdź GPU\n\nlink"
    assert kroki["kroki"] == [{"nazwa": "bash", "intencja": "Sprawdzam GPU", "id": "c1", "wpis": "a1"},
                              {"nazwa": "read", "intencja": "Czytam log", "id": "c2", "wpis": "a2"}]
    assert a["czeka_na_tak"] is True and a["tekst"] == "Plan: restart bramy."
    assert t["zrodlo"] == "terminal"
    calosc = json.dumps(o, ensure_ascii=False)
    assert "SEKRET" not in calosc and "porzucona" not in calosc


def test_oddane_w_trakcie_tury_osobna_wiadomosc(tmp_path):
    """Tekst z [[oddaj]] (skończona sprawa w trakcie tury) jest na osi bez znacznika i z `oddane`, także gdy niesie
    wywołanie narzędzia (panel stawia go jako osobną odpowiedź, 15-os.js zlozTury)."""
    p = tmp_path / "2026_01a13b13.jsonl"
    zapisz(p, [{"type": "session", "version": 3, "id": "01a13b13", "timestamp": "t", "cwd": "/tmp"},
               msg("u1", None, "user", [{"type": "text", "text": "dwie rzeczy"}]),
               msg("a1", "u1", "assistant", [{"type": "text", "text": "[[oddaj]] Pierwsza gotowa."},
                                             {"type": "toolCall", "id": "c1", "name": "bash", "arguments": {"command": "ls"}}]),
               msg("r1", "a1", "toolResult", [{"type": "text", "text": "x"}], toolCallId="c1"),
               msg("a2", "r1", "assistant", [{"type": "text", "text": "Druga gotowa."}])])
    a1, k1, a2 = cz.os_sesji(p)["wpisy"][1:]
    assert (a1["tekst"], a1.get("oddane"), k1["typ"]) == ("Pierwsza gotowa.", True, "kroki")
    assert a2["tekst"] == "Druga gotowa." and "oddane" not in a2


def test_odpowiedz_na_dopisek_w_trakcie_tury_to_osobna_wiadomosc(tmp_path):
    """9.12: właściciel trzy razy pytał w trakcie dwugodzinnej tury, jak otworzyć panel, bo odpowiedzi na dopiski
    (tekst przed kolejnym narzędziem) panel chował w zwiniętych krokach. Pierwszy tekst agenta po dopisku jest na osi
    jako `oddane` (osobna wiadomość), kolejne komentarze tej tury zostają zwykłe, a zwykły początek tury się nie zmienia."""
    dopisek = ("<system-notice>\nUser interjection during work\n</system-notice>\n"
               "Dopisek od właściciela w trakcie Twojej pracy: zanim zrobisz następny krok, napisz mu jedno zdanie.\n\n"
               "[Panel · op · 2026-12-09 16:30:48 · #p_001a25b6dbeb · wiadomość 1/1]\nJak odpalić panel na minion?")
    p = tmp_path / "2026_01a13b14.jsonl"
    zapisz(p, [{"type": "session", "version": 3, "id": "01a13b14", "timestamp": "t", "cwd": "/tmp"},
               msg("u1", None, "user", [{"type": "text", "text": "napraw instalator"}]),
               msg("a1", "u1", "assistant", [{"type": "text", "text": "Czytam instalator."},
                                             {"type": "toolCall", "id": "c1", "name": "bash", "arguments": {"command": "ls"}}]),
               msg("r1", "a1", "toolResult", [{"type": "text", "text": "x"}], toolCallId="c1"),
               msg("u2", "r1", "user", [{"type": "text", "text": dopisek}]),
               msg("a2", "u2", "assistant", [{"type": "text", "text": "Otwórz link z kluczem, podaję go niżej."},
                                             {"type": "toolCall", "id": "c2", "name": "bash", "arguments": {"command": "jarvo panel klucz"}}]),
               msg("r2", "a2", "toolResult", [{"type": "text", "text": "x"}], toolCallId="c2"),
               msg("a3", "r2", "assistant", [{"type": "text", "text": "Wracam do instalatora."},
                                             {"type": "toolCall", "id": "c3", "name": "bash", "arguments": {"command": "ls"}}]),
               msg("r3", "a3", "toolResult", [{"type": "text", "text": "x"}], toolCallId="c3"),
               msg("a4", "r3", "assistant", [{"type": "text", "text": "Gotowe."}])])
    wpisy = {w["id"]: w for w in cz.os_sesji(p)["wpisy"]}
    assert wpisy["u2"]["tekst"] == "Jak odpalić panel na minion?" and "dopisek" not in wpisy["u2"]
    assert wpisy["a2"]["oddane"] is True and wpisy["a2"]["tekst"] == "Otwórz link z kluczem, podaję go niżej."
    assert all("oddane" not in wpisy[i] for i in ("a1", "a3", "a4"))
    assert cz.os_sesji(p)["wpisy"] == cz.os_sesji(p)["wpisy"]                # drugi odczyt z pamięci czytnika: to samo


@pytest.mark.parametrize("final,oczekiwane", [
    ("Wynik: 17.", []),
    ("Wynik: 17.\n\nDrugi: 20.", ["Drugi: 20."]),
    ("Wynik: 18.", ["Wynik: 18."]),
    ("Wynik: 17. [[czeka-na-tak]]", ["Wynik: 17."]),
])
def test_powtorzenie_raportu_po_oddaniu_nie_gubi_zmian_i_kolejnej_tury(tmp_path, final, oczekiwane):
    p = tmp_path / "os.jsonl"
    zapisz(p, [{"type": "session", "version": 3, "id": "s", "timestamp": "t", "cwd": "/tmp"},
               msg("u", None, "user", [{"type": "text", "text": "wynik?"}]),
               msg("a", "u", "assistant", [{"type": "toolCall", "id": "c", "name": "bash",
                                           "arguments": {"command": "jarvo oddaj 'Wynik: 17.'"}}]),
               msg("b", "a", "assistant", [{"type": "text", "text": final}]),
               msg("v", "b", "user", [{"type": "text", "text": "powtórz"}]),
               msg("c", "v", "assistant", [{"type": "text", "text": "Wynik: 17."}])])
    odpowiedzi = [w for w in cz.os_sesji(p)["wpisy"] if w["typ"] == "asystent"]
    assert [w["tekst"] for w in odpowiedzi] == ["Wynik: 17.", *oczekiwane, "Wynik: 17."]
    if "[[czeka-na-tak]]" in final:
        assert odpowiedzi[1]["czeka_na_tak"]


def test_wiadomosc_poleceniem_jarvo_oddaj_jest_na_osi(tmp_path):
    """9.12: tekst do właściciela pisany przed narzędziem lądował w pliku sesji jako blok `thinking` i nie było go
    w rozmowie. Wywołanie `jarvo oddaj <<'EOF'` daje na osi osobną wiadomość z treścią polecenia; zwykłe polecenia
    bash i samo rozumowanie nie."""
    p = tmp_path / "2026_01a13b15.jsonl"
    oddaj = "jarvo oddaj <<'EOF'\n**Panel:** otwórz `100.102.239.120:9119/jarvo`.\n\n1. Wpisz klucz.\nEOF"
    zapisz(p, [{"type": "session", "version": 3, "id": "01a13b15", "timestamp": "t", "cwd": "/tmp"},
               msg("u1", None, "user", [{"type": "text", "text": "jak otworzyć panel?"}]),
               msg("a1", "u1", "assistant", [{"type": "thinking", "thinking": "Na minion otwórz panel pod adresem…"},
                                             {"type": "toolCall", "id": "c1", "name": "bash", "arguments": {"command": oddaj}}]),
               msg("r1", "a1", "toolResult", [{"type": "text", "text": "oddane właścicielowi (52 znaków)"}], toolCallId="c1"),
               msg("a2", "r1", "assistant", [{"type": "thinking", "thinking": "Sprawdzam status."},
                                             {"type": "toolCall", "id": "c2", "name": "bash", "arguments": {"command": "jarvo status"}}]),
               msg("r2", "a2", "toolResult", [{"type": "text", "text": "x"}], toolCallId="c2"),
               msg("a3", "r2", "assistant", [{"type": "text", "text": "Koniec."}])])
    wpisy = cz.os_sesji(p)["wpisy"]
    a1 = next(w for w in wpisy if w["id"] == "a1")
    assert a1["typ"] == "asystent" and a1["oddane"] is True
    assert a1["tekst"] == "**Panel:** otwórz `100.102.239.120:9119/jarvo`.\n\n1. Wpisz klucz."
    assert [w["typ"] for w in wpisy] == ["uzytkownik", "asystent", "kroki", "asystent"]      # `jarvo status`: zwykły krok
    assert "oddane" not in wpisy[-1]                                         # ostatnia odpowiedź: zwykła, tura się kończy
    # sesja pracuje dalej po tej odpowiedzi (wynik zadania w tle budzi ją bez nowej wiadomości): odpowiedź jest
    # skończoną wiadomością i panel pokazuje ją od razu
    zapisz(p, [msg("a4", "a3", "assistant", [{"type": "toolCall", "id": "c4", "name": "bash", "arguments": {"command": "ls"}}])])
    dalej = {w["id"]: w for w in cz.os_sesji(p)["wpisy"]}
    assert dalej["a3"]["oddane"] is True and dalej["a3"]["tekst"] == "Koniec."
    assert cz.tekst_oddania("bash", {"command": 'jarvo oddaj "Jedno zdanie."'}) == "Jedno zdanie."


def test_jarvo_oddaj_w_srodku_wywolania_dochodzi_bez_reszty_polecen():
    """9.12: cztery wiadomości Operatora i jedna Kernela nie doszły do właściciela, bo `jarvo oddaj` stało po innym
    poleceniu w tym samym wywołaniu (a samo odpowiadało „oddane właścicielowi”); wiadomości z poleceniami PO heredocu
    dochodziły z „<<EOF” i resztą wywołania. Liczy się każde `jarvo oddaj` na pozycji polecenia, sama treść."""
    o = lambda polecenie: cz.teksty_oddania("bash", {"command": polecenie})  # noqa: E731
    assert o("sed -i 's/a/b/' plik; jarvo oddaj <<'EOF'\n**Wgranie 193 na żywo.**\n\n- punkt\nEOF\ncd ~/dev && grep x y") == [
        "**Wgranie 193 na żywo.**\n\n- punkt"]
    assert o("jarvo oddaj <<'EOF'\nKontrola zgłosiła czerwone testy.\nEOF\ncd ~/dev/JARVO && gh run view 1") == [
        "Kontrola zgłosiła czerwone testy."]
    assert o("ssh host 'ls' && jarvo oddaj \"Pobrane 118 z 232, zostało ok. 20 minut.\"; sleep 5") == [
        "Pobrane 118 z 232, zostało ok. 20 minut."]
    assert o("kolejka zamknij 1 \"x\" | tail -1\njarvo oddaj <<EOF\npierwsza\nEOF\nls\njarvo oddaj <<'K'\ndruga\nK") == [
        "pierwsza", "druga"]
    assert o("echo x || jarvo oddaj 'dwie\nlinie w cudzysłowie' && ls") == ["dwie\nlinie w cudzysłowie"]
    assert o("cat >> DZIENNIK.md <<'EOF'\n| wiersz dziennika |\nEOF\njarvo oddaj <<'EOF'\nStan fundamentu.\nEOF") == ["Stan fundamentu."]
    assert o("(cd /tmp && jarvo oddaj 'z nawiasu')") == ["z nawiasu"]
    # nie na pozycji polecenia: szukanie w plikach, tekst w cudzysłowie, treść heredocu innego polecenia (9.12 22:20:
    # skrypt z testem `"echo x && jarvo oddaj y"` w heredocu poszedł do właściciela jako wiadomość), wyjście potoku
    for nie in ("grep -n 'jarvo oddaj' plik.py", "echo \"napisz: jarvo oddaj tekst\"", "man jarvo oddaj", "jarvo oddaj",
                "jarvo oddajemy cos", "python3 - <<'PY'\nx = 'a && jarvo oddaj y'\njarvo oddaj z pliku\nPY\nls",
                "echo \"a; jarvo oddaj b\" && ls", "echo tekst | jarvo oddaj", "jarvo-oddaj x", "# jarvo oddaj komentarz"):
        assert o(nie) == [], nie
    assert cz.teksty_oddania("eval", {"command": "jarvo oddaj x"}) == [] and cz.tekst_oddania("bash", {"command": "ls"}) is None
    assert cz.tekst_oddania("bash", {"command": "jarvo oddaj a; jarvo oddaj b"}) == "a\n\nb"


def test_przyrostowo_i_kompresja_bez_mutacji(tmp_path):
    p = sesja(tmp_path)
    cz.os_sesji(p)
    zapisz(p, [msg("a4", "u2", "assistant", [{"type": "toolCall", "id": "c", "name": "grep", "intent": "Szukam",
                                              "arguments": {}}]),
               msg("a5", "a4", "assistant", [{"type": "text", "text": "Znalazłem."}])])
    o1 = cz.os_sesji(p)
    o2 = cz.os_sesji(p)
    assert o1 == o2 and o1["wpisy"][-1]["tekst"] == "Znalazłem." and o1["wpisy"][-2]["kroki"][0]["nazwa"] == "grep"
    assert len(cz.os_sesji(p, ostatnie=2)["wpisy"]) == 2


def test_nieznany_format(tmp_path):
    p = tmp_path / "s.jsonl"
    zapisz(p, [{"type": "session", "version": 99, "id": "x"}])
    assert cz.os_sesji(p)["blad"] == "nieznany format"
    q = tmp_path / "q.jsonl"
    zapisz(q, [msg("u1", None, "user", "bez nagłówka")])
    assert cz.os_sesji(q)["blad"] == "nieznany format"
    assert cz.os_sesji(tmp_path / "brak.jsonl")["blad"] == "brak pliku sesji"
    assert cz.os_sesji(None)["blad"] == "brak pliku sesji"


def test_partia_panel_i_telegram_z_kluczami(tmp_path):
    """Partia skrzynki: blok panelu niesie klucz (= id przebiegu), blok z Telegrama zostaje osobno (scalanie pokaże
    go jako dymek 📱, a wiadomość panelu pokazuje jej wpis)."""
    p = tmp_path / "2026_s2.jsonl"
    zapisz(p, [
        {"type": "session", "version": 3, "id": "s2", "timestamp": "t", "cwd": "/tmp"},
        msg("u1", None, "user", [{"type": "text", "text":
            "Wstęp.\n\n[Panel · op · 2026-11-17 12:00:00 · #p_abc123 · wiadomość 1/2]\nz panelu\n\n---\n\n"
            "[Telegram · op · 2026-11-17 12:00:01 · wiadomość 2/2]\nz telefonu"}]),
        msg("a1", "u1", "assistant", [{"type": "text", "text": "ok"}]),
    ])
    u, a = cz.os_sesji(p)["wpisy"]
    assert u["klucze"] == ["p_abc123"] and u["tekst"] == "z panelu\n\nz telefonu"
    assert u["bloki"] == [{"zrodlo": "panel", "tekst": "z panelu"}, {"zrodlo": "telegram", "tekst": "z telefonu"}]
    sc = load_script("hq/plugin/scalanie.py", "jarvo_test_czytnik_omp_scalanie")
    poz = sc.pozycje_omp({"klucz": "s:op"}, cz.os_sesji(p))
    assert [(x["rodzaj"], x.get("zrodlo"), x["tekst"]) for x in poz] == [("wlasciciel", "telegram", "z telefonu"),
                                                                           ("agent", None, "ok")]
    assert poz[1]["przebieg_id"] == "p_abc123" and poz[1]["przebiegi"] == ["p_abc123"]


def test_pobudki_po_limicie_nie_sa_wiadomosciami_wlasciciela(tmp_path):
    p = tmp_path / "op.jsonl"
    pobudka = "[Limit · op · 07:34 · wiadomość 1/1]\nwznowienie"
    zapisz(p, [
        {"type": "session", "version": 3, "id": "op", "timestamp": "t", "cwd": "/tmp"},
        msg("u1", None, "user", pobudka),
        msg("u2", "u1", "user", pobudka + "\n\n---\n\n[Panel · op · 08:06 · #p_a · wiadomość 2/2]\npytanie"),
        msg("a2", "u2", "assistant", "wynik"),
        msg("u3", "a2", "user", pobudka),
        msg("a3", "u3", "assistant", "po wznowieniu"),
        msg("u4", "a3", "user", "wznowienie"),
    ])
    sc = load_script("hq/plugin/scalanie.py", "jarvo_test_czytnik_omp_scalanie")
    poz = sc.pozycje_omp({"klucz": "s:op"}, cz.os_sesji(p))
    assert [(x["rodzaj"], x["tekst"], x.get("przebieg_id")) for x in poz] == [
        ("agent", "wynik", "p_a"), ("agent", "po wznowieniu", None), ("wlasciciel", "wznowienie", None)]


def test_pozycje_tury_bez_wiadomosci_z_panelu_naleza_do_jej_przebiegu(tmp_path):
    """30.11 właściciel: Operator „pracuje”, a w rozmowie nie widać, co robi. Turę, którą omp zaczął sam, plik sesji
    dopisuje bez wpisu użytkownika, więc jej kroki niosły przebieg poprzedniej tury z panelu. Z przedziałem tury
    (przebiegi.Rejestr.tura_omp) pozycje z jej czasu należą do jej przebiegu, a dopisek z panelu zostaje ostatnim."""
    def o(i, rodzic, rola, tresc, sek):
        return {"type": "message", "id": i, "parentId": rodzic, "timestamp": f"2026-11-30T10:52:{sek:02d}.000Z",
                "message": {"role": rola, "content": tresc}}
    p = tmp_path / "2026_s3.jsonl"
    zapisz(p, [
        {"type": "session", "version": 3, "id": "s3", "timestamp": "t", "cwd": "/tmp"},
        o("u1", None, "user", [{"type": "text", "text": "Wstęp.\n\n[Panel · op · 11:50 · #p_stara · wiadomość 1/1]\nco z Math?"}], 1),
        o("a1", "u1", "assistant", [{"type": "text", "text": "Masz rację."}], 11),
        o("a2", "a1", "assistant", [{"type": "text", "text": "Zakładam fork."},
                                    {"type": "toolCall", "id": "c1", "name": "bash", "intent": "Fork repo", "arguments": {}}], 47),
        o("u2", "a2", "user", [{"type": "text", "text": "Wstęp.\n\n[Panel · op · 11:58 · #p_dopisek · wiadomość 1/1]\nco robisz?"}], 50),
        o("a3", "u2", "assistant", [{"type": "text", "text": "Fork gotowy."}], 55),
        o("a4", "a3", "assistant", [{"type": "text", "text": "Następna tura."}], 59),
    ])
    sc = load_script("hq/plugin/scalanie.py", "jarvo_test_czytnik_omp_scalanie_tury")
    t = datetime.fromisoformat("2026-11-30T10:52:00+00:00").timestamp()
    bez = sc.pozycje_omp({"klucz": "s:op"}, cz.os_sesji(p))
    assert [x["przebieg_id"] for x in bez if x["rodzaj"] != "wlasciciel"] == ["p_stara", "p_stara", "p_stara", "p_dopisek", "p_dopisek"]
    poz = sc.pozycje_omp({"klucz": "s:op"}, cz.os_sesji(p), tury=[(t + 36, t + 57, "p_tura")])
    assert [(x["rodzaj"], x["przebieg_id"], x["przebiegi"]) for x in poz] == [
        ("agent", "p_stara", ["p_stara"]),                          # poprzednia tura z panelu: bez zmian
        ("agent", "p_tura", ["p_tura"]), ("kroki", "p_tura", ["p_tura"]),   # tura, którą omp zaczął sam
        ("agent", "p_dopisek", ["p_tura", "p_dopisek"]),           # po dopisku z panelu: jego przebieg i przebieg tury
        ("agent", "p_dopisek", ["p_dopisek"])]                      # po końcu tury: jak dotąd
    trwa = sc.pozycje_omp({"klucz": "s:op"}, cz.os_sesji(p), tury=[(t + 36, None, "p_tura")])
    assert [x["przebiegi"][0] for x in trwa] == ["p_stara", "p_tura", "p_tura", "p_tura", "p_tura"]


@pytest.mark.parametrize("dane", [{"dopisane_do": "p_tura"}, {}], ids=["panel", "skrzynka"])
def test_pozycje_po_dopisku_z_panelu_naleza_tez_do_tury(tmp_path, dane):
    """17.12: panel po przeładowaniu nie ma w sklepie przebiegów dopisków (skończone, `wlaczony`), a pozycje po dopisku
    niosły tylko jego przebieg, więc dalsza praca trwającej tury Operatora stała na osi i drugi raz w odcinkach jej
    żywego dymka. Pozycje po dopisku z panelu (wpis z `dane.dopisane_do`) niosą też przebieg tury, do której go
    dopisano, jak w turze bez wiadomości z panelu."""
    sc = load_script("hq/plugin/scalanie.py", "jarvo_test_czytnik_omp_scalanie_dopisane")

    def o(i, rodzic, rola, tresc, sek):
        return {"type": "message", "id": i, "parentId": rodzic, "timestamp": f"2026-12-17T20:41:{sek:02d}.000Z",
                "message": {"role": rola, "content": tresc}}
    p = tmp_path / "2026_s4.jsonl"
    zapisz(p, [
        {"type": "session", "version": 3, "id": "s4", "timestamp": "t", "cwd": "/tmp"},
        o("u1", None, "user", [{"type": "text", "text": "Wstęp.\n\n[Panel · op · 21:41 · #p_tura · wiadomość 1/1]\nsprawdź"}], 1),
        o("a1", "u1", "assistant", [{"type": "toolCall", "id": "c1", "name": "bash", "arguments": {"command": "ls"}}], 5),
        o("u2", "a1", "user", [{"type": "text", "text": f"{cz.WSTEP_DOPISKU}\n\n"
                                                        "[Panel · op · 21:42 · #p_dopisek · wiadomość 1/1]\nco z kontem?"}], 10),
        o("a2", "u2", "assistant", [{"type": "text", "text": "Konto ma plan."},
                                    {"type": "toolCall", "id": "c2", "name": "bash", "arguments": {"command": "ls"}}], 15),
    ])
    t = datetime.fromisoformat("2026-12-17T20:41:00+00:00").timestamp()
    wpisy_ = [{"id": "e1", "rodzaj": "wlasciciel", "utworzony_at": t + 1, "tekst": "sprawdź", "dane": {}},
              {"id": "e2", "rodzaj": "wlasciciel", "utworzony_at": t + 10, "tekst": "co z kontem?",
               "dane": dane}]
    przebiegi_ = [{"id": "p_tura", "wpis_id": "e1", "stan": "pracuje", "utworzony_at": t + 1},
                  {"id": "p_dopisek", "wpis_id": "e2", "stan": "wlaczony", "utworzony_at": t + 10}]

    class Db:
        watek = staticmethod(lambda wid: {"zaplecze": "omp"})
        wpisy = staticmethod(lambda wid, limit=0: wpisy_)
        przebiegi_watku = staticmethod(lambda wid: [dict(x) for x in przebiegi_])
        rozmowca_watku = staticmethod(lambda wid: {"klucz": "s:op"})

    poz = sc.os_watku(Db(), None, "w", omp_os=lambda r: cz.os_sesji(p))["pozycje"]
    assert [(x["id"], x["przebieg_id"], x.get("przebiegi"), bool(x.get("oddane"))) for x in poz] == [
        ("e1", None, None, False), ("o:s:op:a1", "p_tura", ["p_tura"], False),
        ("e2", None, None, False),
        ("o:s:op:a2", "p_dopisek", ["p_tura", "p_dopisek"], True),       # odpowiedź na dopisek: wiadomość z turą
        ("o:s:op:a2:k", "p_dopisek", ["p_tura", "p_dopisek"], False)]
    if not dane:
        # Ten sam dopisek po rozpoczęciu następnej pracy nie może przesunąć jej nagłówka.
        przebiegi_[0].update(id="p_nowa", przyjety_at=t + 20)
        poz = sc.os_watku(Db(), None, "w", omp_os=lambda r: cz.os_sesji(p))["pozycje"]
        assert poz[-1]["przebiegi"] == ["p_dopisek"]


def test_tresc_linkow_nie_w_dymku_wlasciciela():
    """20.11: panel pokazywał w dymku właściciela całą treść pobraną spod linku (i błąd pobierania), choć wysłał
    tylko link z dopiskiem. Dopisek skrzynki to kontekst dla modelu; załączniki po nim zostają."""
    from pathlib import Path
    zrodlo = (Path(__file__).resolve().parents[1] / "jarvo" / "sesje_omp.py").read_text(encoding="utf-8")
    assert f"\\n\\n{cz.ZNACZNIK_LINKOW}\\n" in zrodlo           # ten sam napis co w prompt() skrzynki
    tekst = ("Wiadomości od właściciela (telegram). Zrób je według zasad sesji. Na końcu jedna odpowiedź.\n\n"
             "[Telegram · gpu · 03:55 · wiadomość 1/1]\nhttps://x.com/a/status/1 o co w tym chodzi sprawdz dokladnie"
             f"\n\n{cz.ZNACZNIK_LINKOW}\n{{\"error\": \"pobieranie linków: brak pliku\"}}\n(załącznik: /tmp/a.jpg)")
    (blok,) = cz.bloki_obwiedni(tekst)
    assert blok["tekst"] == "https://x.com/a/status/1 o co w tym chodzi sprawdz dokladnie\n(załącznik: /tmp/a.jpg)"


def zapisz_zwarte(plik, wpisy):
    """Jak omp: JSON bez spacji (wyniki narzędzi idą szybką ścieżką, bez parsowania treści)."""
    with plik.open("a", encoding="utf-8") as f:
        for w in wpisy:
            f.write(json.dumps(w, ensure_ascii=False, separators=(",", ":")) + "\n")


def wpis(i, rodzic, rola, tresc, czas, **reszta):
    return {"type": "message", "id": i, "parentId": rodzic, "timestamp": czas,
            "message": {"role": rola, "content": tresc, **reszta}}


@pytest.mark.parametrize("zwarte", [False, True])
def test_szczegoly_kroku_na_zadanie_i_przyrostowo(tmp_path, zwarte):
    """Rozwinięty krok: argumenty, myśl od poprzedniego wywołania, wynik dopiero, gdy dojdzie (przyrostowo, z offsetów);
    oś dalej bez argumentów i wyników, a linie wyników w zapisie omp nie są parsowane."""
    p = tmp_path / "2026_s3.jsonl"
    z = zapisz_zwarte if zwarte else zapisz
    z(p, [
        {"type": "session", "version": 3, "id": "s3", "timestamp": "2026-11-20T10:00:00Z", "cwd": "/tmp"},
        wpis("u1", None, "user", [{"type": "text", "text": "napraw"}], "2026-11-20T10:00:00Z"),
        wpis("a1", "u1", "assistant", [
            {"type": "thinking", "thinking": "Najpierw sprawdzę log."},
            {"type": "toolCall", "id": "c1", "name": "bash", "intent": "Czytam log",
             "arguments": {"command": "tail -n 5 log", "i": "Czytam log"}},
            {"type": "text", "text": "I jeszcze plik."},
            {"type": "toolCall", "id": "c2", "name": "edit", "intent": "Poprawiam", "arguments": {"path": "a.py"}}],
            "2026-11-20T10:00:01Z"),
    ])
    kroki = cz.os_sesji(p)["wpisy"][-1]["kroki"]
    assert [(k["id"], k["wpis"]) for k in kroki] == [("c1", "a1"), ("c2", "a1")]
    k1 = cz.szczegoly(p, "a1", "c1")
    assert (k1["argumenty"]["command"], k1["mysl"], k1["wynik"]) == ("tail -n 5 log", "Najpierw sprawdzę log.", None)
    k2 = cz.szczegoly(p, "a1", "c2")
    assert (k2["narzedzie"], k2["mysl"], k2["wynik"]) == ("edit", "I jeszcze plik.", None)

    nr = cz.nr_liscia(p)
    # Plik rośnie, ale wcześniejszy wpis na osi ma pochodzić z pierwszego odczytu.
    with p.open("r+b") as f:
        f.seek(f.read().index(b"napraw"))
        f.write(b"zmiana")
    z(p, [
        wpis("r1", "a1", "toolResult", [{"type": "text", "text": "linia 1\nlinia 2"}], "2026-11-20T10:00:03Z",
             toolCallId="c1", toolName="bash", details={"exitCode": 0, "wallTimeMs": 120}, isError=False),
        wpis("r2", "r1", "toolResult", [{"type": "text", "text": "Edit rejected"}], "2026-11-20T10:00:04Z",
             toolCallId="c2", toolName="edit", details={"diff": "-a\n+b"}, isError=True),
    ])
    k1 = cz.szczegoly(p, "a1", "c1")
    assert (k1["wynik"], k1["kod"], k1["czas_ms"], k1["blad"]) == ("linia 1\nlinia 2", 0, 120, False)
    k2 = cz.szczegoly(p, "a1", "c2")
    assert (k2["wynik"], k2["zmiana"], k2["blad"], k2["czas_ms"]) == ("Edit rejected", "-a\n+b", True, 3000)
    assert cz.nr_liscia(p) == nr + 2
    assert "napraw" in json.dumps(cz.os_sesji(p))
    assert cz.szczegoly(p, "a1", "c1") is k1               # gotowy krok z pamięci
    assert cz.szczegoly(p, "a1", "c9") is None and cz.szczegoly(p, "u1", "c1") is None
    assert cz.szczegoly(p, "brak", "c1") is None and cz.szczegoly(tmp_path / "brak.jsonl", "a1", "c1") is None
    assert "linia 1" not in json.dumps(cz.os_sesji(p))     # oś nadal bez wyników

    # Uszkodzony ogon wyniku nie przeszkadza w indeksowaniu zwartego nagłówka.
    # W zapisie ze spacjami czytnik musi odczytać JSON, więc odrzuci całą linię.
    wynik = wpis("r3", "r2", "toolResult", [], "2026-11-20T10:00:05Z", toolCallId="c3")
    with p.open("a", encoding="utf-8") as f:
        f.write(json.dumps(wynik, separators=(",", ":") if zwarte else None)[:-1] + "\n")
    assert cz.nr_liscia(p) == nr + (3 if zwarte else 2)


def test_opis_kroku_bez_intencji():
    """23.11 właściciel o Kernelu: „pokazują się tylko jakieś wyrazy, nie wiadomo, co jest robione”; Kernel nie podaje
    intencji, więc linia kroku bierze polecenie, plik albo zadania z argumentów."""
    assert cz.opis_kroku("bash", {"command": "ssh -n jaroserverai 'tail -2 q.out'\nexit"}) == "ssh -n jaroserverai 'tail -2 q.out'"
    assert cz.opis_kroku("bash", {"command": "ls", "i": "Listing files"}) == "Listing files"
    assert cz.opis_kroku("write", {"path": "/tmp/a.py", "content": "x" * 5000}) == "/tmp/a.py"
    assert cz.opis_kroku("edit", {"input": "[/home/x/y.py#AB12]\nPUT 1:"}) == "/home/x/y.py"
    assert cz.opis_kroku("task", {"tasks": [{"name": "A"}, {"name": "B"}]}) == "A, B"
    assert cz.opis_kroku("wait", {}) == ""


def test_kursor_osi_po_dlugiej_sesji(tmp_path):
    """28.11 „odpowiedź na czerwono”: oś omp to okno ostatnich 200 wpisów, a pozycje miały indeks w oknie, więc przy
    dłuższej sesji `GET /os?po=` po turze wracał pusty: odpowiedź nie dochodziła do osi i skończony żywy dymek
    (czerwona krawędź pracy) zostawał zamiast niej. Stały numer wpisu (`n`) z czytnika: `?po=` przynosi nowe wpisy,
    a otwarta grupa kroków (tura w toku) przychodzi jeszcze raz, gdy rośnie."""
    sc = load_script("hq/plugin/scalanie.py", "jarvo_test_czytnik_omp_kursor")
    p, linie, st = tmp_path / "2026_d.jsonl", [], {"r": None, "n": 0}

    def m(rola, tresc):
        st["n"] += 1
        i = f"m{st['n']}"
        linie.append(wpis(i, st["r"], rola, tresc, 1795900000 + st["n"]))
        st["r"] = i

    def krok(k, j):
        m("assistant", [{"type": "toolCall", "id": f"c{k}_{j}", "name": "bash", "arguments": {"command": "ls"}}])
        m("toolResult", [{"type": "text", "text": "ok"}])

    def tura(k, odpowiedz=True):
        m("user", [{"type": "text", "text": f"pytanie {k}"}])
        for j in range(3):
            krok(k, j)
        if odpowiedz:
            m("assistant", [{"type": "text", "text": f"odpowiedź {k}"}])

    def dopisz():
        zapisz(p, linie)
        linie.clear()

    class Db:
        watek = staticmethod(lambda wid: {"zaplecze": "omp"})
        wpisy = staticmethod(lambda wid, limit=0: [])
        przebiegi_watku = staticmethod(lambda wid: [])
        rozmowca_watku = staticmethod(lambda wid: {"klucz": "s:op"})

    os_ = lambda **kw: sc.os_watku(Db(), None, "w", omp_os=lambda r: cz.os_sesji(p), **kw)
    linie.append({"type": "session", "version": 3, "id": "d", "timestamp": "t", "cwd": "/tmp"})
    for k in range(300):
        tura(k)
    dopisz()
    a = os_()
    assert a["pozycje"][-1]["tekst"] == "odpowiedź 299"
    tura(300, odpowiedz=False)                   # tura w toku: grupa kroków na końcu
    dopisz()
    b = os_(po=a["po"])
    assert [x["rodzaj"] for x in b["pozycje"]] == ["wlasciciel", "kroki"] and len(b["pozycje"][1]["kroki"]) == 3
    krok(300, 3)
    m("assistant", [{"type": "text", "text": "odpowiedź 300"}])
    dopisz()
    c = os_(po=b["po"])
    assert [(x["rodzaj"], len(x["kroki"]) if x["rodzaj"] == "kroki" else x["tekst"]) for x in c["pozycje"]] \
        == [("kroki", 4), ("agent", "odpowiedź 300")]
    assert c["pozycje"][0]["id"] == b["pozycje"][1]["id"]          # ta sama pozycja: front podmienia ją w miejscu
    assert os_(po=c["po"])["pozycje"] == []


def test_intencja_kroku_redagowana_raz_na_proces():
    """Oś sesji omp liczy pozycje całego okna przy każdym zapytaniu: intencja kroku przechodzi redakcję raz, wynik
    jest ten sam co bez pamięci (redakcja przed przycięciem), a inna funkcja redakcji nie dostaje cudzego wyniku."""
    sc = load_script("hq/plugin/scalanie.py", "jarvo_test_czytnik_omp_intencje")
    klucz = "ghp_" + "Z" * 36
    dluga = "x" * 130 + " " + klucz
    os_ = {"wpisy": [{"id": "a1", "czas": "2026-12-14T10:00:00Z", "typ": "kroki", "n": 0, "kroki": [
        {"nazwa": "bash", "intencja": f"export T={klucz}", "id": "c1", "wpis": "a1"},
        {"nazwa": "bash", "intencja": f"export T={klucz}", "id": "c2", "wpis": "a1"},
        {"nazwa": "bash", "intencja": dluga, "id": "c3", "wpis": "a1"}]}]}
    wolania = []

    def utajnij(t):
        wolania.append(t)
        return t.replace(klucz, "[ukryte]")

    def detale(fn):
        return [k["detail"] for p in sc.pozycje_omp({"klucz": "s:op"}, os_, fn) for k in p["kroki"]]

    wzor = ["export T=[ukryte]", "export T=[ukryte]", ("x" * 130 + " [ukryte]")[:140]]
    assert detale(utajnij) == wzor and detale(utajnij) == wzor
    assert sorted(wolania) == sorted([f"export T={klucz}", dluga])
    assert detale(lambda t: t.upper()) == [f"EXPORT T={klucz.upper()}"] * 2 + [dluga.upper()[:140]]
    assert detale(None) == [f"export T={klucz}"] * 2 + [dluga[:140]]
