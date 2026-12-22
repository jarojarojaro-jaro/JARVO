"""Otoczenie tylko procesów próby, bez zmiany zegara monotonicznego i liczników wydajności."""
import os
import sys

_skrypt = os.path.basename(sys.argv[0] if sys.argv else '')

# Na Windows bibliotekę SQLite ładują tylko procesy porównania (klient, wyrocznia, dostęp), a zamrażanie
# czasów tylko wyrocznia i dostęp. Procesy-potomki (projekt.py, film.py) dziedziczą po wyroczni PYTHONPATH
# i stdin; bez ładowania sitecustomize w potomkach nie blokują się przed startem.
if os.name != 'nt' or _skrypt in ('fastapi_hq.py', 'porownaj.py', 'dostep.py', '-c'):
    if dll := os.environ.get('SQLITE_PROBY'):
        import ctypes
        sqlite = ctypes.WinDLL(dll)

if os.name != 'nt' or _skrypt in ('fastapi_hq.py', 'dostep.py'):
    if os.environ.get('ZEGAR_PROBY'):
        import time
        from pathlib import Path

        teraz = 1795856400
        localtime = time.localtime
        strftime = time.strftime
        replace = os.replace
        time.time = lambda: float(teraz)
        time.time_ns = lambda: teraz * 10**9
        time.localtime = lambda t=None: localtime(teraz if t is None else t)
        time.strftime = lambda fmt, *args: strftime(fmt, *(args or (localtime(teraz),)))

        home = os.environ.get('HERMES_HOME', '')

        def zamroz(sciezka):
            tekst = str(sciezka)
            norm = tekst.replace(os.sep, '/')
            if home and tekst.startswith(home + os.sep) and (
                    '/jarvo/knowledge/' in norm
                    or '/jarvo/inbox/' in norm
                    or '/profiles/' in norm
                    or '/jarvo/workspaces/' in norm
                    or '/jarvo/state/glos/' in norm):
                try:
                    os.utime(sciezka, (teraz, teraz))
                except OSError:
                    pass

        def przenies(src, dst, **kw):
            wynik = replace(src, dst, **kw)
            zamroz(dst)
            return wynik

        from pathlib import Path as _Path
        _oryg_open = _Path.open

        class _PlikZegar:
            def __init__(self, plik, sciezka):
                self._plik, self._sciezka = plik, sciezka
            def __enter__(self):
                self._plik.__enter__()
                return self
            def __exit__(self, *a):
                wynik = self._plik.__exit__(*a)
                zamroz(self._sciezka)
                return wynik
            def close(self):
                self._plik.close()
                zamroz(self._sciezka)
            def __getattr__(self, nazwa):
                return getattr(self._plik, nazwa)
            def __iter__(self):
                return iter(self._plik)

        def _open_proby(self, mode='r', *a, **kw):
            plik = _oryg_open(self, mode, *a, **kw)
            if any(c in mode for c in 'awx+'):
                return _PlikZegar(plik, self)
            return plik

        _oryg_os_open = os.open
        _oryg_fdopen = os.fdopen
        _fd_sciezki = {}

        def _os_open_proby(sciezka, flagi, tryb=0o777, *, dir_fd=None):
            if dir_fd is None:
                fd = _oryg_os_open(sciezka, flagi, tryb)
            else:
                fd = _oryg_os_open(sciezka, flagi, tryb, dir_fd=dir_fd)
            if flagi & (os.O_WRONLY | os.O_RDWR | os.O_CREAT):
                try:
                    _fd_sciezki[fd] = Path(os.fsdecode(sciezka))
                except TypeError:
                    pass
            return fd

        def _fdopen_proby(fd, *a, **kw):
            plik = _oryg_fdopen(fd, *a, **kw)
            sciezka = _fd_sciezki.pop(fd, None)
            tryb = str(a[0] if a else kw.get('mode', 'r'))
            if sciezka is not None and any(c in tryb for c in 'awx+'):
                return _PlikZegar(plik, sciezka)
            return plik

        os.replace = przenies
        _Path.open = _open_proby
        os.open = _os_open_proby
        os.fdopen = _fdopen_proby
