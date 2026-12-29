"""Pierwszy proces piaskownicy (jarvo/piaskownica.py) i wspólne z nim łączenie gniazd.

W środku nie ma sieci, więc połączenia przechodzą przez gniazda plikowe w katalogu widocznym z obu stron: `wyjscie`
(pośrednik HTTPS do dostawców modeli), `port-<n>` (usługi tego komputera z `--port`) i `panel` (panel z piaskownicy na
zewnątrz). Koniec tego procesu kończy całą piaskownicę, więc usług nie trzeba zatrzymywać.

Działa na bibliotece standardowej, bez pakietu jarvo: do piaskownicy trafia kopia samego tego pliku.
"""
import json
import os
import socket
import subprocess
import sys
import threading
import time

PORT_WYJSCIA = 3128              # własna sieć piaskownicy, więc z niczym się nie zderza
START_PANELU_S = 240


def _przelej(z, na):
    try:
        while dane := z.recv(65536):
            na.sendall(dane)
    except OSError:
        pass
    try:
        na.shutdown(socket.SHUT_WR)          # koniec jednego kierunku zamyka zapis drugiego
    except OSError:
        pass


def polacz(a, b):
    """Dwa kierunki naraz, aż skończą się oba."""
    with a, b:
        watek = threading.Thread(target=_przelej, args=(a, b), daemon=True)
        watek.start()
        _przelej(b, a)
        watek.join()


def _przyjmuj(gniazdo, obsluga):
    while True:
        try:
            klient, _ = gniazdo.accept()
        except OSError:
            return
        threading.Thread(target=obsluga, args=(klient,), daemon=True).start()


def _sluchaj(gniazdo, obsluga):
    gniazdo.listen(64)
    threading.Thread(target=_przyjmuj, args=(gniazdo, obsluga), daemon=True).start()


def sluchaj_unix(sciezka, obsluga):
    gniazdo = socket.socket(socket.AF_UNIX)
    gniazdo.bind(str(sciezka))
    _sluchaj(gniazdo, obsluga)


def sluchaj_tcp(port, obsluga):
    gniazdo = socket.socket()
    gniazdo.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    gniazdo.bind(("127.0.0.1", port))
    _sluchaj(gniazdo, obsluga)


def do_unix(sciezka):
    """Obsługa połączenia: dalej do gniazda plikowego."""
    def obsluga(klient):
        cel = socket.socket(socket.AF_UNIX)
        try:
            cel.connect(str(sciezka))
        except OSError:
            cel.close()
            klient.close()
            return
        polacz(klient, cel)
    return obsluga


def do_tcp(port):
    """Obsługa połączenia: dalej do 127.0.0.1:port."""
    def obsluga(klient):
        try:
            cel = socket.create_connection(("127.0.0.1", port))
        except OSError:
            klient.close()
            return
        polacz(klient, cel)
    return obsluga


def _panel_odpowiada(port):
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=5) as s:
            s.sendall(f"GET /jarvo HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n".encode())
            return s.makefile("rb").readline().split()[1:2] == [b"200"]
    except OSError:
        return False


def _zle(tekst):
    print(f"piaskownica: {tekst}", file=sys.stderr)
    return SystemExit(2)


def _uruchom(argv, **kw):
    try:
        return subprocess.Popen(argv, **kw)
    except OSError as e:
        raise _zle(f"{argv[0]}: {e.strerror or e}") from None


def _kod(p):
    kod = p.wait()
    return 128 - kod if kod < 0 else kod


def main(plan, polecenie):
    """`plan`: {"gniazda", "porty", "panel", "serwis", "napisy"}; `polecenie` może być puste (same usługi)."""
    gniazda, port, napisy = plan["gniazda"], plan["panel"], plan["napisy"]
    sluchaj_tcp(PORT_WYJSCIA, do_unix(os.path.join(gniazda, "wyjscie")))
    for p in plan["porty"]:
        sluchaj_tcp(p, do_unix(os.path.join(gniazda, f"port-{p}")))
    if port is None:
        return _kod(_uruchom(polecenie))
    sluchaj_unix(os.path.join(gniazda, "panel"), do_tcp(port))
    serwis = _uruchom(plan["serwis"], env={**os.environ, "JARVO_PANEL_PORT": str(port)},
                      stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL)
    start = time.monotonic()
    while not _panel_odpowiada(port):
        if serwis.poll() is not None:
            raise _zle(napisy["koniec"].format(kod=_kod(serwis)))
        if time.monotonic() - start > START_PANELU_S:
            raise _zle(napisy["cisza"].format(s=START_PANELU_S))
        time.sleep(0.3)
    print(f"piaskownica: panel http://127.0.0.1:{port}/jarvo ({time.monotonic() - start:.0f} s)", file=sys.stderr,
          flush=True)
    return _kod(_uruchom(polecenie) if polecenie else serwis)


if __name__ == "__main__":
    sys.exit(main(json.loads(sys.argv[1]), sys.argv[2:]))
