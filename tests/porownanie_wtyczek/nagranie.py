"""Wtyczka pytest uruchamiana na izolowanej kopii wyroczni. Nie zapisuje danych wejściowych do repo."""
import functools
import inspect
import json
import os
from pathlib import Path

import pytest


@pytest.hookimpl(hookwrapper=True)
def pytest_runtest_call(item):
    z = getattr(item.module, 'z', None)
    if not z or not hasattr(z, 'straznik_zgod'):
        yield
        return
    oryginal = z.straznik_zgod
    sygnatura = inspect.signature(oryginal)
    plik = Path(os.environ['JARVO_NAGRANIE'])

    @functools.wraps(oryginal)
    def nagraj(*args, **kwargs):
        wejscie = sygnatura.bind(*args, **kwargs)
        wejscie.apply_defaults()
        zapis = [wejscie.arguments[k] for k in ('tool_name', 'args', 'task_id', 'session_id')]
        wynik = oryginal(*args, **kwargs)
        with plik.open('a', encoding='ascii') as f:
            print(json.dumps([item.nodeid, zapis, wynik], ensure_ascii=True), file=f)
        return wynik

    with pytest.MonkeyPatch.context() as mp:
        mp.setattr(z, 'straznik_zgod', nagraj)
        yield
