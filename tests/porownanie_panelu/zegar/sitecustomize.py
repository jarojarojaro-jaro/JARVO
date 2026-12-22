"""Otoczenie tylko procesów próby, bez zmiany zegara monotonicznego i liczników wydajności."""
import os

if dll := os.environ.get('SQLITE_PROBY'):
    import ctypes
    sqlite = ctypes.WinDLL(dll)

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

    def przenies(src, dst, **kw):
        if Path(dst).parent.parent.name == 'inbox':
            os.utime(src, (teraz, teraz))
        return replace(src, dst, **kw)

    os.replace = przenies
