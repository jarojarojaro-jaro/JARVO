"""Porównaj rozpoznawanie stałych argumentów przez parser i przez AST uruchomionego Hermesa. Niczego nie wykonuj."""
import ast
import importlib.util
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path
from unittest.mock import patch

from zgody import srodowisko


def wywolania(kod):
    try:
        drzewo = ast.parse(kod)
    except (SyntaxError, ValueError, RecursionError, MemoryError):
        return None
    wynik = []
    for w in ast.walk(drzewo):
        if not isinstance(w, ast.Call) or not w.args:
            continue
        f = w.func
        nazwa = f.id if isinstance(f, ast.Name) else f.attr if isinstance(f, ast.Attribute) else ''
        arg = w.args[0]
        if nazwa in ('open', 'remove', 'unlink', 'rmtree') and isinstance(arg, ast.Constant) and isinstance(arg.value, str):
            wynik.append([nazwa, arg.value])
    return wynik


def przypadki():
    for nazwa in ('open', 'ｏｐｅｎ', '𝑜𝑝𝑒𝑛', 'os.remove', 'p.unlink', 'shutil.rmtree', 'shutil.ｒｍｔｒｅｅ'):
        for napis in ("'dane'", "'a' 'b'", "'żółć'", "r'c:\\b'", "'\\N{LATIN SMALL LETTER A}'"):
            kod = f'{nazwa}({napis})'
            yield from (kod, f'if True:\n    {kod}', f'wynik = ({kod}, open("b"))', 'f"{' + kod + '}"',
                        f'def f[T]():\n    {kod}', kod + '\x00', "f'{" + kod + "}'")
    yield from ('', 'def f(', 'x=1', 'open(123)', 'open(f"{a}")', 'open("tekst") # bez końca')


def decyzje(kody, wyniki):
    # Wyłącznie samodzielne, pojedyncze open(stała). Dla takich programów lista
    # wywołań opisuje cały istotny fragment drzewa, bez emulacji ewaluatora.
    sciezka = Path('oryginal/zgody/plugin/__init__.py').resolve()
    spec = importlib.util.spec_from_file_location('wyrocznia', sciezka)
    z = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = z
    with tempfile.TemporaryDirectory() as t, patch.dict(os.environ, srodowisko(Path(t), 'auto'), clear=True):
        spec.loader.exec_module(z)
        z._zamroz()
        mniej = 0
        for kod, wynik in zip(kody, wyniki, strict=True):
            if wynik is None:
                continue
            args = {'code': kod}
            przed = z.straznik_zgod('execute_code', args)
            drzewo = ast.parse('\\n'.join(f'{nazwa}({tekst!r})' for nazwa, tekst in wynik))
            with patch.object(z.ast, 'parse', return_value=drzewo):
                po = z.straznik_zgod('execute_code', args)
            a, b = ((w or {}).get('action', 'dalej') for w in (przed, po))
            print('Decyzja dla', repr(kod), a, b)
            mniej += a == 'block' and b != 'block'
        return mniej


def main(program):
    proste = [nazwa + "('test.key')" for nazwa in ('open', 'ｏｐｅｎ', '𝑜𝑝𝑒𝑛')]
    kody = proste + list(przypadki())
    with Path(__file__).with_name('parser').joinpath('przypadki.jsonl').open(encoding='utf-8') as f:
        kody.extend(map(json.loads, f))
    proces = subprocess.run([program], input=''.join(json.dumps(kod) + '\n' for kod in kody),
                            capture_output=True, check=True, text=True, encoding='utf-8')
    odchylenia = lagodniejsze = 0
    wyniki = list(map(json.loads, proces.stdout.splitlines()))
    for i, (kod, po) in enumerate(zip(kody, wyniki, strict=True)):
        przed = wywolania(kod)
        if przed != po:
            odchylenia += 1
            if przed and any(w not in (po or []) for w in przed):
                lagodniejsze += 1
                if lagodniejsze == 1:
                    print('Pierwsze pominięte wywołanie:', i, repr(kod), przed, po)
    print(f'AST: przypadki={len(kody)}, różnice={odchylenia}, z pominiętym wywołaniem={lagodniejsze}')
    mniej = decyzje(proste, wyniki[:len(proste)])
    print('Łagodniejsze decyzje w próbie pojedynczych wywołań:', mniej)
    if mniej:
        print('Parser odrzucony. Obowiązuje ast CPythona.')
    return int(bool(odchylenia) and not mniej)


if __name__ == '__main__':
    sys.exit(main(sys.argv[1]))
