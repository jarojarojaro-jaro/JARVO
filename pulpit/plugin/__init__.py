"""Wtyczka jarvo-pulpit: narzędzie `pulpit` dla agentów z `pulpit: true` we fleet.yaml (docs/PULPIT.md).

Agent obsługuje programy na pulpicie serwera (X11 `:0`, właściciel ogląda go przez VNC) jak człowiek: uruchamia
program, widzi ekran, klika, pisze, przeciąga i sprawdza wynik. Całą pracę z ekranem robi silnik (silnik.py obok)
w osobnym procesie Pythona Hermesa, z bibliotekami Gdk, Wnck i AT-SPI systemu; wtyczka trzyma jeden silnik na proces
Hermesa, pilnuje, żeby pulpitem sterowało naraz jedno zadanie agenta, i oddaje zrzut modelowi jako obraz w wyniku narzędzia
(koperta `_multimodal`, ta sama co `capture` computer_use Hermesa; gdy Hermes kieruje obrazy do auxiliary.vision,
wynik jest tekstem ze ścieżką zrzutu).

  zobacz       zrzut z numerami elementów aktywnego okna + lista elementów (AT-SPI, przycięta), `obszar` powiększa,
  klik         numer z zobacz albo xy z obrazu; prawy, środkowy, podwójny,
  pisz         tekst (polskie znaki) w pole z fokusem albo w numer/xy, `zamien` czyści pole,
  klawisz      Return, ctrl+s, alt+F4 …, `razy`,
  przewin      gora, dol, lewo, prawo, nad numerem albo xy,
  przeciagnij  od numer/xy do do_numer/do_xy,
  okna, aktywuj, zamknij, uruchom (programy z listy; Kdenlive i Inkscape z manifestu vendor/natywne.yaml, pobierane
               przy pierwszym uruchomieniu), czekaj (tekst, okno, zniknięcie albo spokojny ekran, do 60 s),
  kroki        do 20 działań w jednym wywołaniu z paragonem po każdym; `zobacz_po` dokłada zrzut na końcu.

Twarde zasady (płatności, terminale, okno Komputera Jarva, skróty systemowe) sprawdza silnik przed działaniem.
build.py kopiuje wtyczkę do plugins/jarvo-pulpit razem z infra/komputer/zasady.py,
install_fleet.py dowiązuje ją w profilach z `pulpit: true` (build dokłada im toolset `pulpit`).
"""
from __future__ import annotations

import atexit
import base64
import fcntl
import json
import logging
import math
import os
import subprocess
import sys
import tempfile
import threading
import time
import uuid
from pathlib import Path
from typing import Any, Dict, List, Optional

logger = logging.getLogger(__name__)
NAZWA = "jarvo-pulpit"
TU = Path(__file__).resolve().parent
SILNIK = TU / "silnik.py"
PYTHON_SILNIKA = os.environ.get("JARVO_PULPIT_PYTHON") or sys.executable
BIBLIOTEKI = TU / "biblioteki.py"
PONOW_BIBLIOTEKI_S = 60.0    # s, po których brak biblioteki sprawdzamy od nowa (właściciel mógł ją doinstalować)
BEZCZYNNOSC = 900.0          # s bez wywołania: silnik się kończy (numery elementów i tak wymagają nowego zobacz)
ZAJETE_S = 120.0             # s od ostatniego działania innego zadania agenta, przez które pulpit jest zajęty
ZRZUTY = 20                  # ile ostatnich zrzutów zostaje w cache obrazów Hermesa
CZAS = 60.0                  # s na odpowiedź silnika; dłużej tylko akcje z CZASY (silnik kończy je wcześniej sam)
CZASY = {"uruchom": 200.0, "czekaj": 75.0, "pisz": 300.0, "klawisz": 300.0, "kroki": 400.0}
CZAS_STARTU = 30.0           # s na start silnika
ZAPAS_S = CZAS_STARTU + 10.0  # s rezerwacji ponad akcję: start silnika przed nią i zamknięcie zawieszonego po niej
NAJDLUZSZA_S = max(CZASY.values()) + ZAPAS_S
DZIALANIA = frozenset({"klik", "pisz", "klawisz", "przewin", "przeciagnij", "aktywuj", "zamknij", "uruchom", "kroki"})
AKCJE = ["zobacz", "klik", "pisz", "klawisz", "przewin", "przeciagnij", "okna", "aktywuj", "zamknij", "uruchom",
         "czekaj", "kroki"]
Z_MANIFESTU = ("kdenlive", "inkscape")

SCHEMAT: Dict[str, Any] = {
    "name": "pulpit",
    "description": (
        "Pulpit serwera (ekran :0, właściciel widzi go na żywo przez VNC): programy z oknami jak człowiek. "
        "Pętla: uruchom albo aktywuj → zobacz (zrzut z numerami elementów aktywnego okna i ich lista) → klik, pisz, "
        "klawisz, przewin, przeciagnij (cel: numer z ostatniego zobacz albo xy z obrazu) → paragon po działaniu mówi, "
        "co się zmieniło; kroki: kilka działań w jednym wywołaniu. Współrzędne zawsze jak na obrazie z zobacz "
        "(cały ekran 1280×720), obszar powiększa fragment w tych samych współrzędnych. Strony w Komputerze Jarva "
        "robisz narzędziem komputer, polecenia narzędziem terminal; pulpit jest do programów z oknami (GIMP, "
        "LibreOffice, Kdenlive, Inkscape, edytor HQ w przeglądarce) i do sprawdzenia wyniku na ekranie."),
    "parameters": {
        "type": "object",
        "properties": {
            "akcja": {"type": "string", "enum": AKCJE},
            "numer": {"type": "integer", "description": "Element z ostatniego zobacz (klik, pisz, przewin, przeciagnij)."},
            "xy": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2,
                   "description": "Punkt [x, y] z obrazu zobacz, gdy element nie ma numeru (płótno, oś czasu)."},
            "przycisk": {"type": "string", "enum": ["lewy", "prawy", "srodkowy"], "description": "Dla klik (domyślnie lewy)."},
            "podwojny": {"type": "boolean", "description": "Dla klik: podwójne kliknięcie."},
            "tekst": {"type": "string", "description": (
                "Dla pisz: tekst (polskie znaki, \\n to Enter). Dla czekaj: napis, na który czekasz w aktywnym oknie.")},
            "zamien": {"type": "boolean", "description": "Dla pisz: najpierw zaznacz całą zawartość pola (ctrl+a)."},
            "klawisz": {"type": "string", "description": "Dla klawisz: np. Return, Escape, Tab, ctrl+s, ctrl+shift+z, alt+F4, Down."},
            "razy": {"type": "integer", "description": "Dla klawisz: ile razy (1–50)."},
            "kierunek": {"type": "string", "enum": ["gora", "dol", "lewo", "prawo"], "description": "Dla przewin."},
            "ile": {"type": "integer", "description": "Dla przewin: ile ząbków kółka (1–30, domyślnie 3)."},
            "do_numer": {"type": "integer", "description": "Dla przeciagnij: element docelowy."},
            "do_xy": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2,
                      "description": "Dla przeciagnij: punkt docelowy [x, y] z obrazu."},
            "okno": {"type": "string", "description": (
                "Dla aktywuj i zamknij: fragment tytułu albo id z akcji okna. Dla czekaj: czekasz, aż okno o takim "
                "tytule się pojawi (albo zniknie).")},
            "program": {"type": "string", "description": (
                "Dla uruchom: gimp, calc, writer, impress, draw, libreoffice, mousepad, thunar, ristretto, parole, "
                "firefox (przeglądarka, np. edytor HQ), kdenlive, inkscape (pierwsze uruchomienie pobiera program).")},
            "argumenty": {"type": "array", "items": {"type": "string"}, "description": (
                "Dla uruchom: pełne ścieżki plików do otwarcia albo adres (bez opcji programu).")},
            "obszar": {"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4, "description": (
                "Dla zobacz: [x, y, szerokość, wysokość] z obrazu: ten fragment w pełnej rozdzielczości.")},
            "maks": {"type": "integer", "description": "Dla zobacz: ile elementów na liście (domyślnie 60, najwyżej 200)."},
            "elementy": {"type": "boolean", "description": "Dla zobacz: false = sam obraz, bez listy elementów."},
            "zniknie": {"type": "boolean", "description": "Dla czekaj: czekaj, aż tekst albo okno zniknie."},
            "sekundy": {"type": "number", "description": "Dla czekaj (do 60, domyślnie 10) i uruchom (do 180, domyślnie 60)."},
            "kroki": {"type": "array", "maxItems": 20, "items": {"type": "object"}, "description": (
                "Dla kroki, po kolei, te same pola co pojedyncze akcje: [{\"akcja\": \"klik\", \"numer\": 12}, "
                "{\"akcja\": \"pisz\", \"tekst\": \"Tytuł\"}, {\"akcja\": \"klawisz\", \"klawisz\": \"Return\"}, "
                "{\"akcja\": \"czekaj\", \"okno\": \"Eksport\"}]. Paczka staje na pierwszym błędzie albo odmowie.")},
            "zobacz_po": {"type": "boolean", "description": "Dla kroki: po ostatnim kroku zrzut i lista elementów."},
        },
        "required": ["akcja"],
    },
}


# ---------------------------------------------------------------------------------------------- silnik

class _Silnik:
    """Proces silnik.py z rozmową JSON w wierszach; jedno polecenie naraz."""

    def __init__(self) -> None:
        ekran = os.environ.get("JARVO_PULPIT_DISPLAY") or os.environ.get("DISPLAY") or ":0"
        self.p = subprocess.Popen([PYTHON_SILNIKA, "-I", str(SILNIK), ekran], stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                  env={**os.environ, "JARVO_PULPIT_LOGI": str(katalog_stanu())},
                                  text=True, encoding="utf-8", bufsize=1)
        self.ostatnio = time.monotonic()
        self.n = 0
        gotowy = self._linia(CZAS_STARTU)
        if not gotowy.get("gotowy"):
            self.zamknij()
            raise RuntimeError(gotowy.get("blad") or "silnik pulpitu nie wstał")

    def _linia(self, czas: float) -> dict:
        wynik: List[str] = []
        w = threading.Thread(target=lambda: wynik.append(self.p.stdout.readline()), daemon=True)
        w.start()
        w.join(czas)
        if not wynik:
            self.zamknij()
            raise TimeoutError(f"silnik pulpitu nie odpowiedział w {czas:g} s")
        if not wynik[0]:
            raise ConnectionError("silnik pulpitu zakończył pracę")
        try:
            return json.loads(wynik[0])
        except ValueError:
            return {"ok": False, "blad": "silnik pulpitu odpowiedział nie po JSON-owemu"}

    def zyje(self) -> bool:
        return self.p.poll() is None

    def wywolaj(self, argumenty: dict, czas: float) -> dict:
        self.n += 1
        self.ostatnio = time.monotonic()
        self.p.stdin.write(json.dumps({"id": self.n, "argumenty": argumenty}, ensure_ascii=False) + "\n")
        self.p.stdin.flush()
        odp = self._linia(czas)
        self.ostatnio = time.monotonic()
        return odp

    def zamknij(self) -> None:
        try:
            self.p.stdin.close()
        except OSError:
            pass
        try:
            self.p.wait(timeout=3)
        except subprocess.TimeoutExpired:
            self.p.kill()


_LOCK = threading.Lock()
_STAN: Dict[str, Any] = {"silnik": None, "sprzatacz": None, "biblioteki": (False, float("-inf"))}


def _sprzataj() -> None:
    while True:
        time.sleep(60)
        with _LOCK:
            s = _STAN["silnik"]
            if s is not None and time.monotonic() - s.ostatnio > BEZCZYNNOSC:
                s.zamknij()
                _STAN["silnik"] = None


def _silnik() -> _Silnik:
    s = _STAN["silnik"]
    if s is None or not s.zyje():
        s = _STAN["silnik"] = _Silnik()
        if _STAN["sprzatacz"] is None:
            _STAN["sprzatacz"] = threading.Thread(target=_sprzataj, daemon=True, name="jarvo-pulpit-sprzatanie")
            _STAN["sprzatacz"].start()
    return s


@atexit.register
def _koniec() -> None:
    s = _STAN.get("silnik")
    if s is not None:
        s.zamknij()


# ---------------------------------------------------------------------------------------------- zamek pulpitu

def katalog_stanu() -> Path:
    root = os.environ.get("JARVO_ROOT", "").strip()
    k = Path(root) / "stan" / "pulpit" if root else Path(tempfile.gettempdir()) / f"jarvo-pulpit-{os.getuid()}"
    k.mkdir(parents=True, exist_ok=True)
    return k


def kto() -> str:
    """Profil Hermesa i zadanie agenta tego procesu (do komunikatu `zajęte`)."""
    dom = Path(os.environ.get("HERMES_HOME", "") or ".")
    profil = dom.name if dom.parent.name == "profiles" else "jarvo"
    karta = os.environ.get("HERMES_KANBAN_TASK", "").strip()
    return profil + (f" (zadanie {karta})" if karta else "")


def _zapisz_zamek(plik: Path, stan: dict) -> None:
    tmp = plik.with_suffix(".tmp")
    tmp.write_text(json.dumps(stan, ensure_ascii=False), encoding="utf-8")
    os.replace(tmp, plik)


def _proces_zyje(klucz: str) -> bool:
    """Czy działa proces z klucza rezerwacji `<pid>:<sesja>` (bez numeru: przyjmujemy, że tak)."""
    pid = klucz.partition(":")[0]
    try:
        if pid.isdigit():
            os.kill(int(pid), 0)
    except (ProcessLookupError, OverflowError):
        return False
    except PermissionError:
        pass
    return True


def _czytaj_zamek(plik: Path, teraz: float) -> dict:
    """Rezerwacja z pliku ({} = nikt); `do` = kiedy najpóźniej mija. Z uszkodzonego pliku nie wiadomo, kto działa na
    pulpicie, więc jest zajęty tyle, ile od jego zapisu może jeszcze trwać najdłuższa akcja. Po cofnięciu zegara
    rezerwacja liczy się od teraz, a po procesie, który już nie działa, nie zostaje."""
    najdluzej = NAJDLUZSZA_S
    try:
        stan = json.loads(plik.read_text(encoding="utf-8"))
        klucz, czas, do, trwa = stan["klucz"], stan["czas"], stan.get("do", 0), stan.get("trwa", 0)
        if not (isinstance(klucz, str) and klucz and
                all(type(x) in (int, float) and math.isfinite(x) for x in (czas, do, trwa))):
            raise ValueError
        stan = {"klucz": klucz, "kto": str(stan.get("kto") or "inny agent"), "czas": czas,
                "do": min(max(czas + ZAJETE_S, do, trwa), czas + najdluzej), "trwa": min(trwa, czas + najdluzej)}
    except FileNotFoundError:
        return {}
    except (ValueError, KeyError, TypeError, AttributeError, OverflowError):
        czas = plik.stat().st_mtime
        stan = {"klucz": "", "kto": "nieznane zadanie, bo zapis rezerwacji jest uszkodzony", "czas": czas,
                "do": czas + najdluzej}
    if not _proces_zyje(stan["klucz"]):
        return {}
    if stan["czas"] > teraz:
        if stan.get("trwa"):
            stan["trwa"] = teraz + (stan["trwa"] - stan["czas"])
        stan.update(czas=teraz, do=teraz + (stan["do"] - stan["czas"]))
        _zapisz_zamek(plik, stan)
    return stan


def zajmij(klucz: str, teraz: Optional[float] = None, na: float = 0.0) -> Optional[str]:
    """Pulpit dla zadania `klucz` (proces i sesja) na `na` s akcji (z ZAPAS_S; `trwa` = do kiedy, dla podglądu na
    żywo), a potem jeszcze ZAJETE_S s od jej końca; powód odmowy, gdy trzyma go inne zadanie albo gdy rezerwacji nie da
    się zapisać."""
    teraz = time.time() if teraz is None else teraz
    try:
        plik = katalog_stanu() / "zamek.json"
        with open(plik.with_suffix(".lock"), "a+") as z:
            fcntl.flock(z, fcntl.LOCK_EX)
            stan = _czytaj_zamek(plik, teraz)
            if stan and stan["klucz"] != klucz and teraz < stan["do"]:
                return (f"pulpit zajęty: pracuje na nim {stan['kto']} (ostatnie działanie {int(teraz - stan['czas'])} s "
                        f"temu); zwolni się najpóźniej za {int(stan['do'] - teraz)} s: zrób w tym czasie inną część "
                        "zadania albo czekaj i spróbuj ponownie")
            trwa = teraz + na + ZAPAS_S if na else 0
            _zapisz_zamek(plik, {"klucz": klucz, "kto": kto(), "czas": teraz, "do": max(trwa, teraz + ZAJETE_S),
                                 "trwa": trwa})
    except OSError as e:
        return (f"nie udało się zarezerwować pulpitu ({type(e).__name__}: {e.strerror}), a bez rezerwacji inne zadanie "
                "mogłoby klikać na nim w tej samej chwili: ponów za chwilę, a gdy to się powtarza, powiedz właścicielowi")
    return None


# ---------------------------------------------------------------------------------------------- programy z manifestu

def program_z_manifestu(nazwa: str) -> List[str]:
    """Pełna ścieżka programu `nazwa` (Kdenlive, Inkscape) z manifestu instalacji: gotowy zostaje, brakujący
    pobiera jarvo/przy_uzyciu.py z sumą sha256 (raz, potem z dysku)."""
    root = os.environ.get("JARVO_ROOT", "").strip() or os.path.expanduser("~/.local/share/jarvo")
    try:
        app = json.loads((Path(root) / "program" / "current.json").read_text(encoding="utf-8"))["app"]
    except (OSError, ValueError, KeyError):
        raise RuntimeError(f"{nazwa}: brak instalacji natywnej Jarva w {root}")
    kod = ("import json, sys\nsys.path.insert(0, sys.argv[1])\nfrom jarvo import przy_uzyciu as p\n"
           "u = p.uklad()\nw = p.narzedzie(u, sys.argv[2], log=lambda t: None, pasek=False)\n"
           "print(json.dumps({'program': str(p.program_narzedzia(w, sys.argv[2]) or '')}))\n")
    r = subprocess.run([sys.executable, "-I", "-c", kod, app, nazwa], capture_output=True, text=True,
                       encoding="utf-8", timeout=1500, env={**os.environ, "JARVO_ROOT": root})
    try:
        program = json.loads(r.stdout.strip().splitlines()[-1])["program"]
    except (ValueError, IndexError, KeyError):
        program = ""
    if r.returncode != 0 or not program:
        blad = (r.stderr.strip().splitlines() or ["nieznany błąd"])[-1][:300]
        raise RuntimeError(f"{nazwa} nie jest gotowy: {blad}")
    return [program]


# ---------------------------------------------------------------------------------------------- wynik dla modelu

def _obraz_natywnie() -> bool:
    """Czy model główny dostaje obraz w wyniku narzędzia (ta sama decyzja co `capture` computer_use Hermesa)."""
    try:
        from tools.computer_use.tool import _should_route_through_aux_vision
    except Exception:  # noqa: BLE001 - poza Hermesem (testy, wiersz poleceń): obraz natywnie
        return True
    return not _should_route_through_aux_vision()


def _zapisz_zrzut(b64: str) -> Optional[str]:
    """Kopia zrzutu w cache obrazów Hermesa (do wysłania właścicielowi albo vision_analyze), najwyżej ZRZUTY plików."""
    try:
        try:
            from hermes_constants import get_hermes_dir
            k = Path(get_hermes_dir("cache/images", "image_cache"))
        except Exception:  # noqa: BLE001
            k = Path(os.environ.get("HERMES_HOME") or tempfile.gettempdir()) / "cache" / "images"
        k.mkdir(parents=True, exist_ok=True)
        stare = sorted(k.glob("pulpit_*.jpg"), key=lambda p: p.stat().st_mtime)
        for p in stare[: max(0, len(stare) - (ZRZUTY - 1))]:
            p.unlink(missing_ok=True)
        p = k / f"pulpit_{uuid.uuid4().hex}.jpg"
        p.write_bytes(base64.b64decode(b64))
        return str(p)
    except Exception:  # noqa: BLE001 - zrzut bez kopii dalej trafia do modelu
        return None


def wynik(odp: dict) -> Any:
    if not odp.get("ok"):
        return ("ODMOWA: " if odp.get("odmowa") else "BŁĄD pulpit: ") + str(odp.get("blad") or "nieznany błąd")
    tekst = str(odp.get("tekst") or "ok")
    b64 = odp.get("obraz")
    if not b64:
        return tekst
    sciezka = _zapisz_zrzut(b64)
    if sciezka:
        tekst += f"\nzrzut: {sciezka}"
    if not _obraz_natywnie():
        return tekst + "\n(obraz nie idzie do Ciebie wprost: obejrzysz go vision_analyze tej ścieżki)"
    return {"_multimodal": True,
            "content": [{"type": "text", "text": tekst},
                        {"type": "image_url", "image_url": {"url": f"data:image/jpeg;base64,{b64}"}}],
            "text_summary": tekst,
            "meta": {"szer": odp.get("szer"), "wys": odp.get("wys"), **({"zrzut": sciezka} if sciezka else {})}}


def obsluz(args: Dict[str, Any], **kontekst: Any) -> Any:
    args = dict(args or {})
    akcja = str(args.get("akcja") or "zobacz")
    if akcja not in AKCJE:
        return "BŁĄD pulpit: akcja " + ", ".join(AKCJE)
    klucz = f"{os.getpid()}:{kontekst.get('session_id') or kontekst.get('task_id') or ''}" if akcja in DZIALANIA else ""
    czas = CZASY.get(akcja, CZAS)
    if klucz and (zajete := zajmij(klucz, na=czas)):
        return "ODMOWA: " + zajete
    try:
        for k in ([args] if akcja == "uruchom" else []) + [k for k in (args.get("kroki") or [])
                                                            if isinstance(k, dict) and k.get("akcja") == "uruchom"]:
            if str(k.get("program") or "").strip().lower() in Z_MANIFESTU:
                k["polecenie"] = program_z_manifestu(str(k["program"]).strip().lower())
    except (RuntimeError, OSError, subprocess.SubprocessError) as e:
        zajmij(klucz)                                          # nic nie ruszyło: bez rezerwacji na całą akcję
        return f"BŁĄD pulpit: {e}"
    with _LOCK:
        # drugi raz, bo pobieranie programu i czekanie na silnik mogły trwać dłużej niż rezerwacja
        if klucz and (zajete := zajmij(klucz, na=czas)):
            return "ODMOWA: " + zajete
        wyslane = False
        try:
            s = _silnik()
            wyslane = True
            return wynik(s.wywolaj(args, czas))
        except (RuntimeError, ConnectionError, TimeoutError, OSError) as e:
            stary = _STAN.get("silnik")
            if stary is not None:
                stary.zamknij()
            _STAN["silnik"] = None
            return f"BŁĄD pulpit: {e}" + (". Nie wiadomo, ile z tego działania się wykonało: zrób zobacz, zanim "
                                          "cokolwiek powtórzysz" if klucz and wyslane else "")
        finally:
            if klucz:
                zajmij(klucz)


def _sa_biblioteki() -> bool:
    """Czy Python silnika wczytuje wszystko, czego silnik używa (biblioteki.py jako program). Osobny proces, bo do
    Hermesa GTK nie ma wchodzić; „tak” pamiętamy na stałe, a „nie” PONOW_BIBLIOTEKI_S s."""
    sa, kiedy = _STAN["biblioteki"]
    if sa or time.monotonic() - kiedy < PONOW_BIBLIOTEKI_S:
        return sa
    try:
        p = subprocess.run([PYTHON_SILNIKA, "-I", str(BIBLIOTEKI)], stdin=subprocess.DEVNULL, capture_output=True,
                           text=True, encoding="utf-8", errors="replace", timeout=20)
        sa, powod = p.returncode == 0, (p.stderr.strip().splitlines() or [""])[-1]
    except (OSError, subprocess.TimeoutExpired) as e:
        sa, powod = False, type(e).__name__
    if not sa:
        logger.warning("jarvo-pulpit: narzędzie pulpitu ukryte: %s", powod[:200])
    _STAN["biblioteki"] = sa, time.monotonic()
    return sa


def dostepny() -> bool:
    """Linux z ekranem X11 i bibliotekami, których używa silnik; pakiet Pythona `gi` nie jest potrzebny."""
    ekran = os.environ.get("JARVO_PULPIT_DISPLAY") or os.environ.get("DISPLAY") or os.path.exists("/tmp/.X11-unix/X0")
    return bool(sys.platform.startswith("linux") and ekran and os.path.exists(PYTHON_SILNIKA) and SILNIK.is_file()
                and _sa_biblioteki())


def register(ctx) -> None:
    ctx.register_tool(name="pulpit", toolset="pulpit", schema=SCHEMAT, handler=obsluz, check_fn=dostepny, emoji="🖱️",
                      description="Pulpit serwera: programy z oknami (zobacz, klik, pisz, klawisz, okna, uruchom, kroki)")


if __name__ == "__main__":       # próba z wiersza poleceń: python3 pulpit/plugin/__init__.py '{"akcja": "zobacz"}'
    w = obsluz(json.loads(sys.argv[1]) if len(sys.argv) > 1 else {"akcja": "zobacz"})
    print(w if isinstance(w, str) else w["text_summary"])
