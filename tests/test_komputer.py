"""Computer use (docs/KOMPUTER.md): bramka sterownika ekranu i reguły walidatora."""

from __future__ import annotations

import io
import types
import json
import os
import re
import subprocess
import sys

import pytest

from conftest import REPO

import validate

BRAMKA = REPO / "komputer" / "jarvo_cua.py"
sys.path.insert(0, str(BRAMKA.parent))
import jarvo_cua  # noqa: E402


def uruchom(*args: str, gniazdo: str = "/nie/ma/takiego.sock") -> subprocess.CompletedProcess:
    env = {**os.environ, "JARVO_KOMPUTER_GNIAZDO": gniazdo}
    # -I pomija PYTHONUTF8: na Windows UTF-8 na wyjściu zapewnia sama bramka (wyjscie_utf8)
    return subprocess.run([sys.executable, "-I", str(BRAMKA), *args], capture_output=True, text=True,
                          encoding="utf-8", env=env, timeout=20)


def test_bramka_jest_wykonywalna_i_w_compose():
    assert os.access(BRAMKA, os.X_OK)
    compose = (REPO / "infra" / "docker-compose.yml").read_text(encoding="utf-8")
    assert "HERMES_CUA_DRIVER_CMD: /opt/jarvo/repo/komputer/jarvo_cua.py" in compose


def test_manifest_spelnia_kontrakt_hermesa():
    """Ten sam test co _manifest_contract_reason w Hermesie: wersja ≥ 0.20, wywołanie MCP, flagi czasowników."""
    m = json.loads(uruchom("manifest").stdout)
    wersja = tuple(int(x) for x in re.fullmatch(r"(\d+)\.(\d+)\.(\d+)", m["binary_version"]).groups())
    assert wersja >= (0, 20, 0)
    assert m["mcp_invocation"]["args"] == ["mcp"] and m["mcp_invocation"]["command"].endswith("jarvo_cua.py")
    flagi = {c["name"]: {a["name"] for a in c["args"]} for c in m["subcommands"]}
    for czas, wymagane in {"mcp": {"--socket", "--grant"}, "serve": {"--socket", "--permission-mode",
                           "--capability-manifest", "--approve-capability-manifest", "--embedded"},
                           "stop": {"--socket"}}.items():
        assert wymagane <= flagi[czas]


def test_pomoc_i_wersja():
    pomoc = uruchom("--help")
    assert pomoc.returncode == 0 and "--no-overlay" in pomoc.stdout      # Hermes dopisuje wtedy --no-overlay do mcp
    assert uruchom("--version").stdout.startswith(f"cua-driver {jarvo_cua.WERSJA_STEROWNIKA}")


def test_odmowa_aktualizacji_instalacji_i_trybu_bez_ograniczen():
    for czas in ("check-update", "update", "serve", "install", "skills", "extension", "call", "autostart"):
        r = uruchom(czas, "--json")
        assert r.returncode == jarvo_cua.KOD_ODMOWY, czas
        assert "wyłączone w bramce Jarvo" in r.stderr


def test_bez_komputera_mcp_i_status_mowia_jak_wlaczyc():
    for czas, kod in (("mcp", jarvo_cua.KOD_BRAK_KOMPUTERA), ("status", 1)):
        r = uruchom(czas)
        assert r.returncode == kod and "jarvo komputer on" in r.stderr


@pytest.mark.posix_only     # gniazda unix Komputera w kontenerze; natywny Komputer (potoki) to etap E10
def test_pulpit_bez_kanalu_sterownika_nie_udaje_wylaczonego():
    """Działa ekran Komputera (rfb.sock), ale wejście sterownika (cua.sock) nie odpowiada: rada inna niż „włącz”."""
    import socket
    import tempfile
    katalog = tempfile.mkdtemp(prefix="jk")          # krótka ścieżka: gniazdo unix ma limit ~100 znaków
    ekran = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        ekran.bind(os.path.join(katalog, "rfb.sock"))
        ekran.listen(4)
        for czas, kod in (("mcp", jarvo_cua.KOD_BRAK_KOMPUTERA), ("status", 1)):
            r = uruchom(czas, gniazdo=os.path.join(katalog, "cua.sock"))
            assert r.returncode == kod and "wejście sterownika (cua.sock) nie odpowiada" in r.stderr
            assert "jarvo komputer on" not in r.stderr
    finally:
        ekran.close()
        for nazwa in os.listdir(katalog):
            os.unlink(os.path.join(katalog, nazwa))
        os.rmdir(katalog)


def test_bramka_nie_importuje_sieci():
    """Bramka nie łączy się z internetem: tylko gniazdo unix (socket), bez http, urllib, ssl, requests."""
    tekst = BRAMKA.read_text(encoding="utf-8")
    for modul in ("urllib", "http.client", "requests", "ssl", "httpx"):
        assert not re.search(rf"^\s*(import|from)\s+{re.escape(modul)}\b", tekst, re.M), modul


def _blad(raport, wzor: str) -> list[str]:
    return [e for e in raport.errors if re.search(wzor, e)]


def test_computer_use_tylko_z_komputer_true(repo_copy):
    cfg = repo_copy / "profiles/jarvo-web/config.yaml"
    tekst = cfg.read_text(encoding="utf-8")
    tekst = re.sub(r"^  cli: \[", "  cli: [computer_use, ", tekst, count=1, flags=re.M)
    tekst += "\ncommand_allowlist:\n  - \"cua:click:background\"\n"
    cfg.write_text(tekst, encoding="utf-8")
    raport = validate.run()
    assert _blad(raport, r"jarvo-web: toolset computer_use na cli bez `komputer: true`")
    assert _blad(raport, r"jarvo-web: command_allowlist 'cua:click:background' bez `komputer: true`")


def test_zle_klucze_gwiazdki_i_tryb_off(repo_copy):
    cfg = repo_copy / "profiles/jarvo-studio/config.yaml"
    tekst = cfg.read_text(encoding="utf-8").replace("  mode: smart", "  mode: off\n  allowlist: [x]", 1)
    tekst += "\ncommand_allowlist:\n  - \"cua:*:background\"\n  - \"plugin_rule:komputer-host:excel\"\n"
    cfg.write_text(tekst, encoding="utf-8")
    raport = validate.run()
    assert _blad(raport, r"jarvo-studio: approvals.mode: off")
    assert _blad(raport, r"jarvo-studio: approvals.allowlist nie istnieje")
    assert _blad(raport, r"jarvo-studio: command_allowlist 'cua:\*:background': Hermes porównuje klucze dokładnie")
    assert _blad(raport, r"jarvo-studio: command_allowlist 'plugin_rule:komputer-host:excel'")


def test_agent_z_komputerem_terminal_i_klucze(repo_copy):
    """Agent z `komputer: true` może mieć lokalny terminal (Jarvo, decyzja 2026-11-14); terminal zdalny bez
    sync_back_max_bytes: 0 i zły klucz cua:* to błędy."""
    fleet = repo_copy / "fleet.yaml"
    tekst = fleet.read_text(encoding="utf-8")
    tekst = re.sub(r"(\n  - name: jarvo-ads\n)", r"\1    komputer: true\n", tekst, count=1)
    fleet.write_text(tekst, encoding="utf-8")
    cfg = repo_copy / "profiles/jarvo-ads/config.yaml"
    tekst = cfg.read_text(encoding="utf-8") + "\ncommand_allowlist:\n  - \"cua:clik:background\"\n"
    cfg.write_text(tekst, encoding="utf-8")
    raport = validate.run()
    assert not _blad(raport, r"jarvo-ads: .*terminal")
    assert _blad(raport, r"jarvo-ads: command_allowlist 'cua:clik:background': zły klucz")
    cfg.write_text(cfg.read_text(encoding="utf-8").replace("  backend: local", "  backend: ssh", 1), encoding="utf-8")
    raport = validate.run()
    assert _blad(raport, r"jarvo-ads: terminal w Komputerze Jarva wymaga terminal.sync_back_max_bytes: 0")


def test_jarvo_stale_zgody_bez_okna_na_wierzch(repo_copy):
    """Jarvo (`komputer: true`) ma w repo stałe zgody na działania w tle i na
    działania wejścia na wierzchu (wejście Komputera przepuszcza je tylko w aktywnym oknie); okna na wierzch nie
    dostanie. Ekran, terminal i kanban ma w czacie (Telegram, HQ) i na karcie."""
    fleet = validate.fl.load_fleet()
    assert [a.name for a in fleet.active() if a.komputer] == ["jarvo"]
    cfg = validate.fl.load_yaml(REPO / "profiles/jarvo/config.yaml")
    klucze = cfg["command_allowlist"]
    assert klucze and all(k.startswith("cua:") for k in klucze)
    tlo = {k.split(":")[1] for k in klucze if k.endswith(":background")}
    wierzch = {k.split(":")[1] for k in klucze if k.endswith(":foreground")}
    assert tlo == validate.CUA_AKCJE - {"bring_to_front"}
    assert wierzch == validate.CUA_NA_WIERZCHU and len(tlo) + len(wierzch) == len(klucze)
    for plat in ("telegram", "api_server", "cli"):
        ts = set(cfg["platform_toolsets"][plat])
        assert {"computer_use", "komputer", "terminal", "kanban"} <= ts and "code_execution" not in ts, plat
    assert cfg["computer_use"] == {"permission_mode": "standard", "capture_after_mode": "ax", "ax_max_elements": 300,
                                   "max_image_dimension": 1456, "cua_telemetry": False}
    plik = repo_copy / "profiles/jarvo/config.yaml"
    plik.write_text(plik.read_text(encoding="utf-8").replace('  - "cua:key:background"\n',
                    '  - "cua:key:background"\n  - "cua:set_value:foreground"\n  - "cua:bring_to_front:foreground"\n'),
                    encoding="utf-8")
    raport = validate.run()
    assert _blad(raport, r"jarvo: command_allowlist 'cua:set_value:foreground': na wierzchu tylko działania")
    assert _blad(raport, r"jarvo: command_allowlist 'cua:bring_to_front:foreground': okno na wierzch")


def test_deny_blokuje_instalacje_sterownika():
    deny = (REPO / "shared/security/deny.yaml").read_text(encoding="utf-8")
    for wzor in ("*computer-use install*", "*trycua/cua*", "*cua-driver*", "*/opt/jarvo/komputer*"):
        assert f'"{wzor}"' in deny


def _uklad_karty(tmp_path):
    from jarvo import sciezki
    return sciezki.Uklad(root=tmp_path, program=tmp_path / "program", dane=tmp_path / "dane", stan=tmp_path / "stan",
                         logi=tmp_path / "logi", cache=tmp_path / "cache", build=tmp_path / "build")


def test_karta_z_pliku_sejfu_rozne_uklady_bez_wypisania_wartosci(tmp_path, capsys, monkeypatch):
    """12.12: SolCard leżała w `konfig/solcard/konto.env`, a `fill_card` czyta tylko `konfig/karty/`; `jarvo komputer
    karta` brał wartości wyłącznie z terminala, więc Jarvo przez 3 minuty próbował przełożyć plik sam i oddał kartę
    właścicielowi. `--z-pliku` rozpoznaje kartę w pliku sejfu i wypisuje tylko końcówkę i klucze."""
    from jarvo import komputer as jk
    k = jk.karta_z_sejfu_tekstu
    osobno = ("# SolCard\nSOLCARD_LOGIN=a@b.pl\nKARTA_OSTATNIE4=4242\nKWOTA_NA_KARCIE_USD=23.75\n"
              "ADRES_WPLATY=0x52908400098527886E0F7030069857D2E4169EE7\nKARTA_NUMER=\"4242 4242 4242 4242\"\n"
              "KARTA_WAZNOSC=12/31\nKARTA_CVV=123\nKARTA_IMIE=JAREK JAROSZ\nTELEFON=48500600700\n")
    assert k(osobno) == ({"numer": "4242424242424242", "waznosc": "12/31", "cvc": "123", "imie": "JAREK JAROSZ"}, "")
    assert k("KARTA=4242-4242-4242-4242 12/2031 987\n")[0] == {"numer": "4242424242424242", "waznosc": "12/31",
                                                               "cvc": "987", "imie": ""}
    assert k('{"karta": {"numer": "5555555555554444", "miesiac": "7", "rok": "2030", "cvc": "321"}}')[0]["waznosc"] \
        == "07/30"
    karta, powod = k("KARTA_NUMER=4242424242424242\nKARTA_OSTATNIE4=4242\n")
    assert karta is None and "KARTA_NUMER" in powod and "CVC" in powod and "4242424242424242" not in powod
    karta, powod = k("A=4242424242424242 01/30 111\nB=5555555555554444 02/31 222\n")
    assert karta is None and "A, B" in powod
    assert k("KONTO=4000 0566 5566 5556\nKARTA=4242424242424242 03/29 555\n")[0]["numer"] == "4242424242424242"
    assert k("KWOTA=1234567890123456\n")[0] is None                  # 16 cyfr bez sumy Luhna to nie karta
    # 12.12 przegląd: CVC doklejony do numeru bywa razem Luhnem (19 cyfr), data MM/RR nie jest kawałkiem numeru,
    # komentarz na końcu linii nie należy do wartości
    assert k("KARTA=4242 4242 4242 4242 113\nKARTA_WAZNOSC=11/30\nKARTA_CVC=113\n")[0]["numer"] == "4242424242424242"
    assert k("KARTA_NUMER=4242424242424242 # visa\nKARTA_WAZNOSC=12/31 # data\nKARTA_CVV=123\n")[0] == {
        "numer": "4242424242424242", "waznosc": "12/31", "cvc": "123", "imie": ""}

    u = _uklad_karty(tmp_path)
    konfig = u.jarvo_dane / "konfig"
    (konfig / "solcard").mkdir(parents=True)
    (konfig / "solcard" / "konto.env").write_text(osobno, encoding="utf-8")
    assert jk.main(["karta", "solcard", "--z-pliku", str(konfig / "solcard" / "konto.env")], u=u) == 0
    wyjscie = capsys.readouterr()
    assert "4242" in wyjscie.out and "4242424242424242" not in wyjscie.out + wyjscie.err and "123" not in wyjscie.out
    zapis = konfig / "karty" / "solcard.json"
    assert json.loads(zapis.read_text(encoding="utf-8"))["cvc"] == "123"
    assert json.loads(zapis.read_text(encoding="utf-8"))["bez_zgody"] is True             # domyślnie bez klikania
    if os.name != "nt":
        assert zapis.stat().st_mode & 0o777 == 0o600
    obcy = tmp_path / "gdzies.env"
    obcy.write_text(osobno, encoding="utf-8")
    assert jk.main(["karta", "inna", "--z-pliku", str(obcy)], u=u) == 2           # tylko sejf konfiguracji
    monkeypatch.setattr("sys.stdin", io.StringIO(""))
    assert jk.main(["karta", "inna"], u=u) == 1 and not (konfig / "karty" / "inna.json").exists()   # puste wejście
    capsys.readouterr()
    monkeypatch.setattr("sys.stdin", io.StringIO("5555 5555 5555 4444\n07/2030\n321\nJAREK JAROSZ\n"))
    assert jk.main(["karta", "floty", "--z-klikiem"], u=u) == 0                   # bez terminala: cztery linie
    wyjscie = capsys.readouterr().out
    assert "4444" in wyjscie and "5555555555554444" not in wyjscie and "po kliknięciu" in wyjscie
    assert json.loads((konfig / "karty" / "floty.json").read_text(encoding="utf-8")) == {
        "numer": "5555555555554444", "waznosc": "07/30", "cvc": "321", "imie": "JAREK JAROSZ", "bez_zgody": False}
    assert jk.main(["karta", "solcard", "--z-klikiem"], u=u) == 0                 # istniejący wpis: tylko przełącznik
    assert json.loads(zapis.read_text(encoding="utf-8"))["bez_zgody"] is False
    # 12.12 przegląd: kliknięcie ustawione przez właściciela zdejmuje tylko on w terminalu (agent nie ma TTY)
    assert jk.main(["karta", "solcard", "--bez-zgody"], u=u) == 2
    assert jk.main(["karta", "solcard", "--z-pliku", str(konfig / "solcard" / "konto.env")], u=u) == 2
    assert json.loads(zapis.read_text(encoding="utf-8"))["bez_zgody"] is False
    assert jk.main(["karta", "solcard", "--bez-zgody", "--z-klikiem"], u=u) == 2   # sprzeczne przełączniki
    monkeypatch.setattr("sys.stdin", types.SimpleNamespace(isatty=lambda: True))
    assert jk.main(["karta", "solcard", "--bez-zgody"], u=u) == 0
    assert json.loads(zapis.read_text(encoding="utf-8")) == {"numer": "4242424242424242", "waznosc": "12/31",
                                                            "cvc": "123", "imie": "JAREK JAROSZ", "bez_zgody": True}


def test_schemat_krokow_komputera_nazywa_kazde_dzialanie_paczki():
    """12.12 Jarvo na GLM 5.3 Flash wysłał 40 razy `"kroki": [{}]`, bo element listy miał tylko `{"type": "object"}`:
    krok ma co najmniej jedno pole, a schemat nazywa każde działanie, które przyjmuje paczka sterownika."""
    import importlib.util
    spec = importlib.util.spec_from_file_location("jarvo_komputer_plugin_schemat", REPO / "komputer" / "plugin" / "__init__.py")
    pl = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(pl)
    from komputer import sterownik_cdp
    krok = pl.KROK_SCHEMAT
    assert krok["minProperties"] == 1 and krok["additionalProperties"] is True
    assert set(krok["properties"]) == set(sterownik_cdp.KROKI_PACZKI) | {"wait_for"}
    assert all(v["type"] == "object" and v["description"] for v in krok["properties"].values())


def test_migawka_ukrywa_wartosci_pol_karty():
    """12.12 Jarvo przepisał do rozmowy CVC z migawki Komputera: numer, ważność i CVC karty pokazują się jako wpisane,
    bez wartości; zwykłe pola zostają z wartością."""
    import importlib.util
    spec = importlib.util.spec_from_file_location("jarvo_komputer_plugin_drzewo", REPO / "komputer" / "plugin" / "__init__.py")
    pl = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(pl)
    linie = pl._drzewo([{"element_index": 1, "role": "entry", "label": "Numer karty", "value": "4242 4242 4242 4242"},
                        {"element_index": 2, "role": "entry", "label": "Kod bezpieczeństwa", "value": "091"},
                        {"element_index": 3, "role": "entry", "label": "Data ważności", "value": "12 / 31"},
                        {"element_index": 4, "role": "entry", "label": "Imię i nazwisko", "value": "JAREK JAROSZ"}])
    assert all("•••• (wpisane)" in x for x in linie[:3]) and not any(v in "".join(linie) for v in ("4242", "091", "12 / 31"))
    assert linie[3].endswith("= „JAREK JAROSZ”")
    assert "•••• (wpisane)" in pl._drzewo([{"element_index": 5, "role": "entry", "label": "CID", "value": "1214"}])[0]
    # 12.12 przegląd: pole bez etykiety karty nie wyda wpisanych wartości ani numeru z sumą Luhna
    from komputer import sterownik_cdp as sc
    assert sc.bez_numeru_karty("Karta 4242 4242 4242 4242, zamówienie 1234567890123") == \
        f"Karta {sc.UKRYTA_KARTA}, zamówienie 1234567890123"
    s = sc.Sterownik.__new__(sc.Sterownik)
    s._wpisane_karty = {"4242424242424242", "1231", "091"}
    s._wpisane_hasla = {"dH=gb+nH##qJ"}
    assert [s._bez_karty(v) for v in ("091", "12/31", "4242-4242-4242-4242", "2 szt.")] == \
        [sc.UKRYTA_KARTA, sc.UKRYTA_KARTA, sc.UKRYTA_KARTA, "2 szt."]
    # 13.12: hasło wpisane z sejfu jest ukryte także w polu, które strona zmieniła na zwykły tekst
    assert s._bez_karty("dH=gb+nH##qJ") == sc.UKRYTE_HASLO and s._bez_hasla("Hasło: dH=gb+nH##qJ") == f"Hasło: {sc.UKRYTE_HASLO}"


def test_maskowanie_hasla_przed_obcieciem_i_dluzsze_pierwsze():
    """Pozycja 21: dłuższe hasło maskowane przed krótszym prefiksem; maska przed obcięciem [:MAKS_NAPIS]."""
    from komputer import sterownik_cdp as sc
    s = sc.Sterownik.__new__(sc.Sterownik)
    s._wpisane_karty = set()
    # lista wymusza kolejność krótsze przed dłuższym (jak niekorzystny porządek w zbiorze)
    s._wpisane_hasla = ["tajneHaslo", "tajneHasloDluzsze99!"]
    assert s._bez_hasla("Hasło: tajneHasloDluzsze99!") == f"Hasło: {sc.UKRYTE_HASLO}"

    # etykieta długości 290 znaków zakończona 20-znakowym hasłem: obcięcie przed maską ujawniałoby początek hasła
    haslo = "Ab1!Cd2@Ef3#Gh4$Ij5%"
    s._wpisane_hasla = {haslo}
    okno = sc.Okno(1, "t1", "s1")
    okno.url, okno.tytul, okno.zmierzone = "https://sklep.jarvo.test/", "Sklep", True
    s._odswiez_tytul = lambda _o: None
    s._ramki_okna = lambda _o: [{"ramka": "f1", "sesja": "s1", "korzen": True, "rodzic": None, "oopif": False}]
    s._snapshot = lambda _ses: {"wezly": {}, "dokumenty": []}
    s._przesuniecia = lambda _o, _r, _sn: {("s1", "f1"): (0.0, 0.0)}
    s._przykryte = lambda _o, _su, _sn: set()

    class _B:
        def wyslij(self, metoda, _params, _sesja=None, **_kw):
            if metoda == "Accessibility.getFullAXTree":
                return {"nodes": [
                    {"nodeId": "1", "role": {"value": "RootWebArea"}, "name": {"value": "Sklep"}, "childIds": ["2"]},
                    {"nodeId": "2", "parentId": "1", "backendDOMNodeId": 2, "role": {"value": "button"},
                     "name": {"value": ("a" * 290) + haslo}},
                ]}
            return {}

    s.b = _B()
    elementy, _, _ = s._elementy(okno)
    przycisk = next(e for e in elementy if e["role"] == "push button")
    assert haslo[:8] not in przycisk["label"] and haslo not in przycisk["label"]


def test_haslo_zamaskowane_w_tytule_adresie_dialogu_paragonie_i_run_steps():
    """Pozycja 5: hasło z sejfu maskowane na każdej drodze tekstowej do modelu."""
    import json
    from urllib.parse import quote
    from komputer import sterownik_cdp as sc
    haslo = "Ab1!Cd2@Ef3#Gh4$Ij5%"
    haslo_url = quote(haslo, safe="")
    s = sc.Sterownik.__new__(sc.Sterownik)
    s.b = __import__("types").SimpleNamespace(pid=4242)
    s._wpisane_karty = set()
    s._wpisane_hasla = {haslo}
    s._lock = __import__("threading").Lock()
    s._migawki = __import__("collections").OrderedDict()
    s._pobrania_start = 0
    okno = sc.Okno(1, "t1", "s1")
    okno.tytul = f"Panel {haslo}"
    okno.url = f"https://sklep.jarvo.test/{'p' * 165}?h={haslo}&e={haslo_url}"
    okno.zmierzone = True
    s.okna = lambda: [okno]
    s.okno = lambda nr: okno if nr == 1 else None
    s.aktywne_okno = lambda _wl=None: 1
    s._odswiez_tytul = lambda _o: None

    # 1. Pasek adresu
    pasek = s._element_paska(okno)
    assert haslo not in pasek["value"] and haslo[:8] not in pasek["value"]

    # 2. Dialog JavaScript (alert / prompt)
    okno.dialog = {"typ": "prompt", "wiadomosc": ("d" * 290) + haslo, "domyslny": haslo, "tekst": None}
    mig_dlg = json.dumps(s.wywolaj("get_window_state", {"window_id": 1, "include_screenshot": False}, {}),
                         ensure_ascii=False)
    assert haslo not in mig_dlg and haslo[:8] not in mig_dlg and haslo_url not in mig_dlg
    okno.dialog = None

    # 3. list_windows (tytuł i adres)
    lista = json.dumps(s.wywolaj("list_windows", {}, {}), ensure_ascii=False)
    assert haslo not in lista and haslo_url not in lista

    # 4. Paragon (nowy adres z hasłem)
    okno.stan = {"klucze": __import__("collections").Counter(), "url": "https://sklep.jarvo.test/",
                 "przewiniecie": (0, 0), "fokus": None, "wiersze": {}}
    okno.przed = {"okna": 1, "pobrania": 0}
    s._stan = lambda _o: {"klucze": __import__("collections").Counter(),
                          "url": f"https://sklep.jarvo.test/{'a' * 150}?p={haslo}",
                          "przewiniecie": (0, 0), "fokus": None, "wiersze": {}}
    _, paragon = s._paragon(okno, "klik")
    assert haslo not in paragon and haslo[:8] not in paragon

    # 5. run_steps: krok z błędem + obserwacja z tytułem/adresem
    def wykonaj(nazwa, _args):
        if nazwa == "get_window_state":
            return {"content": [{"type": "text", "text": f"okno 1 {haslo}"}],
                    "structuredContent": {"snapshot_id": "s1", "window_id": 1, "title": f"T {haslo}",
                                          "url": f"https://sklep.jarvo.test/?x={haslo}", "elements": []},
                    "isError": False}
        return sc._blad("blad_kroku", f"nie udało się przy {haslo}")

    wyn_paczki = json.dumps(s.wywolaj("run_steps", {
        "window_id": 1, "steps": [{"click": {"element_index": 1}}],
        "observe": {"include_screenshot": False},
    }, {}, wykonaj=wykonaj), ensure_ascii=False)
    assert haslo not in wyn_paczki and haslo_url not in wyn_paczki


def test_zrzut_ekranu_zamazuje_pole_z_haslem_lub_pomija_obraz_bez_prostokata():
    """Pozycja 1: na zrzucie prostokąt pola z hasłem z sejfu jest zamazany jednolitym kolorem, reszta obrazu bez
    zmian; gdy prostokąta nie da się ustalić, zrzut zwraca brak obrazu i jedno zdanie powodu."""
    import base64
    import struct
    import zlib
    from komputer import sterownik_cdp as sc

    def _png(szer: int, wys: int, kolor_fn, typ_koloru: int = 6) -> bytes:
        bpp = 4 if typ_koloru == 6 else 3
        ihdr = struct.pack(">IIBBBBB", szer, wys, 8, typ_koloru, 0, 0, 0)
        wiersze = []
        for y in range(wys):
            w = bytearray([0])
            for x in range(szer):
                w.extend(kolor_fn(x, y)[:bpp])
            wiersze.append(bytes(w))
        def chunk(t: bytes, d: bytes) -> bytes:
            return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
        return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(b"".join(wiersze))) + chunk(b"IEND", b"")

    def _piksele(png: bytes) -> tuple[int, int, list[list[tuple[int, ...]]]]:
        i, idat, ihdr = 8, [], b""
        while i < len(png):
            dl = struct.unpack(">I", png[i:i + 4])[0]
            typ = png[i + 4:i + 8]
            dane = png[i + 8:i + 8 + dl]
            i += 12 + dl
            if typ == b"IHDR":
                ihdr = dane
            elif typ == b"IDAT":
                idat.append(dane)
        szer, wys, _, tk, _, _, _ = struct.unpack(">IIBBBBB", ihdr)
        bpp = 4 if tk == 6 else 3
        raw = zlib.decompress(b"".join(idat))
        krok = szer * bpp
        out = []
        for y in range(wys):
            assert raw[y * (1 + krok)] == 0
            w = raw[y * (1 + krok) + 1:(y + 1) * (1 + krok)]
            out.append([tuple(w[x * bpp:(x + 1) * bpp]) for x in range(szer)])
        return szer, wys, out

    orig_png = _png(40, 20, lambda x, y: ((x * 6) % 256, (y * 12) % 256, (x + y) % 256, 255))
    orig_b64 = base64.b64encode(orig_png).decode("ascii")

    s = sc.Sterownik.__new__(sc.Sterownik)
    s._wpisane_hasla = {"Ab1!Cd2@Ef3#Gh4$Ij5%"}
    s._wpisane_karty = set()
    s._lock = __import__("threading").Lock()
    s._migawki = __import__("collections").OrderedDict()
    s._aktywne = 1
    okno = sc.Okno(1, "t1", "s1")
    okno.rozmiar = (40.0, 20.0)
    okno.zmierzone = True
    s.okno = lambda nr: okno if nr == 1 else None
    s.aktywne_okno = lambda _wl=None: 1

    class _B:
        pid = 4242

        def wyslij(self, metoda, _params, _sesja=None, **_kw):
            if metoda == "Page.getLayoutMetrics":
                return {"cssVisualViewport": {"clientWidth": 40, "clientHeight": 20, "pageX": 0, "pageY": 0}}
            if metoda == "Page.captureScreenshot":
                return {"data": orig_b64}
            return {}

    s.b = _B()
    # 1. Widoczne pole z hasłem: prostokąt (10, 6, 12, 6) zamazany, reszta bez zmian
    s._pola_z_jawnym_haslem = lambda _o: ([(10.0, 6.0, 12.0, 6.0)], False)
    odp = s.wywolaj("get_desktop_state", {"window_id": 1}, {})
    obr = next(c for c in odp["content"] if c.get("type") == "image")
    _, _, px_przed = _piksele(orig_png)
    _, _, px_po = _piksele(base64.b64decode(obr["data"]))
    kolor_maski = px_po[8][15]
    assert kolor_maski != px_przed[8][15]
    for y in range(6, 12):
        for x in range(10, 22):
            assert px_po[y][x] == kolor_maski
    # piksele poza polem (+2 px marginesu) są bez zmian
    assert px_po[0][0] == px_przed[0][0] and px_po[19][39] == px_przed[19][39] and px_po[1][25] == px_przed[1][25]

    # 2. Brak możliwości ustalenia prostokąta: brak obrazu i jedno zdanie powodu
    s._pola_z_jawnym_haslem = lambda _o: ([], True)
    odp_brak = s.wywolaj("get_desktop_state", {"window_id": 1}, {})
    assert not any(c.get("type") == "image" for c in odp_brak["content"])
    assert odp_brak["structuredContent"].get("screenshot_error")
    assert odp_brak["content"][0]["text"] == odp_brak["structuredContent"]["screenshot_error"]

    # 3. Wszystkie filtry PNG (Sub=1, Up=2, Average=3, Paeth=4) i RGB (typ_koloru=2)
    def _png_filtr(filtr: int, typ_koloru: int) -> tuple[bytes, list[list[tuple[int, ...]]]]:
        szer, wys = 12, 8
        bpp = 4 if typ_koloru == 6 else 3
        krok = szer * bpp
        pix = [[((x * 17 + y * 5) % 256, (y * 29 + 3) % 256, (x * 7 + 11) % 256, 255)[:bpp]
                for x in range(szer)] for y in range(wys)]
        ihdr = struct.pack(">IIBBBBB", szer, wys, 8, typ_koloru, 0, 0, 0)
        poprz = bytes(krok)
        zakod = []
        for y in range(wys):
            w = bytes(c for px in pix[y] for c in px)
            out = bytearray([filtr])
            for i in range(krok):
                a = w[i - bpp] if i >= bpp else 0
                b = poprz[i]
                c = poprz[i - bpp] if i >= bpp else 0
                if filtr == 1:
                    pred = a
                elif filtr == 2:
                    pred = b
                elif filtr == 3:
                    pred = (a + b) >> 1
                else:
                    p = a + b - c
                    pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                    pred = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
                out.append((w[i] - pred) & 0xFF)
            zakod.append(bytes(out))
            poprz = w
        def chunk(t: bytes, d: bytes) -> bytes:
            return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
        return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr)
                + chunk(b"IDAT", zlib.compress(b"".join(zakod))) + chunk(b"IEND", b"")), pix

    for filtr in (1, 2, 3, 4):
        for tk in (2, 6):
            png_f, pix_orig = _png_filtr(filtr, tk)
            zam = sc.zamaz_prostokaty_png(png_f, [(3, 2, 4, 3)])
            assert zam is not None
            _, _, pix_zam = _piksele(zam)
            oczek = sc.KOLOR_MASKI_HASLA if tk == 2 else (*sc.KOLOR_MASKI_HASLA, 255)
            for y in range(8):
                for x in range(12):
                    if 3 <= x < 7 and 2 <= y < 5:
                        assert pix_zam[y][x] == oczek
                    else:
                        assert pix_zam[y][x] == pix_orig[y][x]
