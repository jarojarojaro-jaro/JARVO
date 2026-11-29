"""Google Chrome z systemu (jarvo/chrome.py): kolejność szukania na każdym systemie, zmienna próby, zdanie braku,
zmienne floty w środowisku procesów Jarva i manifest bez Chrome for Testing."""
from __future__ import annotations

import json

from conftest import REPO

from jarvo import chrome, srodowisko


def _jest(*sciezki):
    zbior = set(map(str, sciezki))
    return lambda p: str(p) in zbior


def test_kolejnosc_linux():
    which = {"google-chrome-stable": "/usr/bin/google-chrome-stable", "google-chrome": "/usr/bin/google-chrome"}.get
    k = chrome.kandydaci({"PATH": "/usr/bin"}, system="linux", which=lambda n, path=None: which(n))
    assert k == ["/usr/bin/google-chrome-stable", "/usr/bin/google-chrome", "/opt/google/chrome/chrome"]
    znajdz = lambda *jest: chrome.znajdz({}, system="linux", which=lambda n, path=None: which(n),  # noqa: E731
                                         istnieje=_jest(*jest))
    assert znajdz("/usr/bin/google-chrome", "/opt/google/chrome/chrome") == "/usr/bin/google-chrome"
    assert znajdz("/opt/google/chrome/chrome") == "/opt/google/chrome/chrome"
    assert znajdz() is None


def test_kolejnosc_macos_i_windows():
    mac = chrome.kandydaci({}, system="darwin", dom="/Users/jaro")
    assert mac == ["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
                   "/Users/jaro/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"]
    assert chrome.znajdz({}, system="darwin", dom="/Users/jaro", istnieje=_jest(mac[1])) == mac[1]
    env = {"ProgramFiles": "D:\\PF", "ProgramFiles(x86)": "D:\\PF86", "LOCALAPPDATA": "C:\\Users\\j\\AppData\\Local"}
    win = chrome.kandydaci(env, system="win32")
    assert win == ["D:\\PF\\Google\\Chrome\\Application\\chrome.exe", "D:\\PF86\\Google\\Chrome\\Application\\chrome.exe",
                   "C:\\Users\\j\\AppData\\Local\\Google\\Chrome\\Application\\chrome.exe"]
    assert chrome.znajdz(env, system="win32", istnieje=_jest(win[2], win[1])) == win[1]
    assert chrome.kandydaci({}, system="win32")[0] == "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe"


def test_zmienna_proby_wygrywa_takze_brakiem(tmp_path):
    prog = tmp_path / "chrome"
    prog.write_bytes(b"")
    assert chrome.znajdz({chrome.ZMIENNA_PROBY: str(prog)}, system="linux", istnieje=lambda p: True) == str(prog)
    systemowy = lambda p: p == "/opt/google/chrome/chrome"           # noqa: E731 - Chrome w systemie jest, próba nie
    assert chrome.znajdz({chrome.ZMIENNA_PROBY: str(tmp_path / "nie-ma")}, system="linux", istnieje=systemowy) is None
    assert chrome.znajdz({}, system="linux", which=lambda n, path=None: None,
                         istnieje=systemowy) == "/opt/google/chrome/chrome"


def test_zdanie_braku_jedno_z_poleceniem():
    for maszyna, arch in (("x86_64", "amd64"), ("aarch64", "arm64")):
        z = chrome.brak("linux", maszyna)
        assert z.count("/tmp/chrome.deb") == 2 and f"google-chrome-stable_current_{arch}.deb" in z
        assert "wget -O /tmp/chrome.deb https://dl.google.com/linux/direct/" in z
        assert "&& sudo apt install -y /tmp/chrome.deb" in z and "—" not in z and "–" not in z
    for system in ("darwin", "win32"):
        assert "https://www.google.com/chrome" in chrome.brak(system) and "apt" not in chrome.brak(system)
    assert chrome.env_floty("/c") == {"CHROME_PATH": "/c", "PUPPETEER_EXECUTABLE_PATH": "/c",
                                      "HYPERFRAMES_BROWSER_PATH": "/c"}
    assert set(chrome.env_floty(None)) == {chrome.ZMIENNA_BRAKU}


def test_wersja_i_marka(tmp_path):
    assert chrome.wersja(tmp_path / "chrome-komputer" / "158.0.8127.36" / "chrome-linux64" / "chrome") == "158.0.8127.36"
    app = tmp_path / "Google" / "Chrome" / "Application"
    (app / "157.0.1.2").mkdir(parents=True)
    (app / "158.0.8127.88").mkdir()
    (app / "chrome.exe").write_bytes(b"")
    assert chrome.wersja(app / "chrome.exe") == "158.0.8127.88" and chrome.markowy(app / "chrome.exe")
    opt = tmp_path / "opt" / "chrome"
    opt.mkdir(parents=True)
    (opt / "chrome").write_bytes(b"")
    assert not chrome.markowy(opt / "chrome")
    (opt / "CHROME_VERSION_EXTRA").write_text("stable\n")
    assert chrome.markowy(opt / "chrome")
    assert not chrome.markowy(tmp_path / "chrome-mac-arm64" / "Google Chrome for Testing.app" / "Contents")


def test_srodowisko_floty_wskazuje_chrome_albo_zdanie(tmp_path):
    from jarvo import sciezki
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "root")})
    prog = tmp_path / "chrome"
    prog.write_bytes(b"")
    stare = {"chrome-headless-shell": {"env": {"CHROME_PATH": "/stary/chrome-headless-shell"}}}
    env = srodowisko.srodowisko(u, {"PATH": "", chrome.ZMIENNA_PROBY: str(prog), "CHROME_PATH": "/wlasciciela"},
                                biez={}, narz=stare, build={})
    assert all(env[z] == str(prog) for z in chrome.ZMIENNE_FLOTY) and chrome.ZMIENNA_BRAKU not in env
    env = srodowisko.srodowisko(u, {"PATH": "", chrome.ZMIENNA_PROBY: str(tmp_path / "nie-ma")}, biez={}, narz=stare,
                                build={})
    assert not any(z in env for z in chrome.ZMIENNE_FLOTY) and env[chrome.ZMIENNA_BRAKU] == chrome.brak()


def test_manifest_bez_chrome_for_testing():
    lock = json.loads((REPO / "vendor" / "natywne.lock.json").read_text(encoding="utf-8"))
    assert not {"chrome-headless-shell", "chrome-komputer"} & set(lock["narzedzia"])
    assert "chrome" not in json.dumps(lock["lekka"]).replace("Google Chrome", "")
    tekst = json.dumps(lock)
    assert "chrome-for-testing-public" not in tekst and "CHROME_PATH" not in tekst
