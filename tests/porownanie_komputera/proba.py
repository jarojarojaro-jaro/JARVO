"""Porównanie kompletnych odpowiedzi MCP na dwóch czystych profilach Chromium (Linux)."""
from __future__ import annotations

import concurrent.futures
import contextlib
import json
import os
import random
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import time
from collections import defaultdict
from pathlib import Path


URL = 'https://sklep.jarvo.test/'


def losuj(katalog):
    rng = random.Random(82119)
    for i in range(5):
        nazwa = f'los-{i}.html'
        etykieta = ''.join(rng.choices('Zażółć gęślą jaźń a\u0328', k=32)).strip()
        html = (f'<!doctype html><meta charset=utf-8><title>Łódź {i}</title>'
                f'<header style="position:sticky;top:0;background:white">{etykieta}</header>'
                '<div id=s></div><script>s.attachShadow({mode:"open"}).innerHTML='
                '"<button onclick=\'this.textContent=123\'>Cień</button>";</script>'
                '<iframe src="https://jarvo-platnosci.test/posrednik.html"></iframe>'
                f'<aside style="position:fixed;left:{rng.randrange(40,120)}px;top:0">Warstwa</aside>'
                + ''.join(f'<p>Łąka {n} {rng.randrange(1000)}</p>' for n in range([7, 37, 127, 1200, 5500][i])))
        (katalog / nazwa).write_text(html, encoding='utf-8')
    (katalog / 'posrednik.html').write_text('<iframe src="https://jarvo-bank.test/bank.html"></iframe>')
    (katalog / 'bank.html').write_text('<meta charset=utf-8><button>Wybór banku</button>', encoding='utf-8')


def roznice(a, b, sciezka='$'):
    if type(a) is not type(b):
        yield sciezka + ':typ'
    elif isinstance(a, dict):
        for k in a.keys() ^ b.keys():
            yield f'{sciezka}.{k}:brak'
        for k in a.keys() & b.keys():
            yield from roznice(a[k], b[k], f'{sciezka}.{k}')
    elif isinstance(a, list):
        if len(a) != len(b):
            yield sciezka + ':liczba'
        for i, (x, y) in enumerate(zip(a, b)):
            yield from roznice(x, y, f'{sciezka}[{i}]')
    elif a != b:
        yield sciezka


def normalizuj(dane, identyfikatory):
    if isinstance(dane, dict):
        sid = dane.get('snapshot_id')
        if isinstance(sid, str) and sid:
            identyfikatory.setdefault(sid, f's{len(identyfikatory)}')
        return {k: 0 if k in ('pid', 'elapsed_ms', 'waited_ms', 'duration_ms') and isinstance(v, int)
                else normalizuj(v, identyfikatory) for k, v in dane.items()}
    if isinstance(dane, list):
        return [normalizuj(v, identyfikatory) for v in dane]
    if isinstance(dane, str):
        if 'migawka ' in dane:
            for sid, numer in identyfikatory.items():
                dane = dane.replace('migawka ' + sid, 'migawka ' + numer)
        sid, sep, koniec = dane.partition(':')
        if sid in identyfikatory and (not sep or koniec.isdigit()):
            return identyfikatory[sid] + sep + koniec
    return dane


def rss(pid):
    for line in Path(f'/proc/{pid}/status').read_text().splitlines():
        if line.startswith('VmRSS:'):
            return int(line.split()[1])
    raise RuntimeError('brak VmRSS')


class Klient:
    def __init__(self, nazwa, program, root, strony, stos):
        self.nazwa = nazwa
        self.id = 0
        self.identyfikatory = {}
        self.pomiary = defaultdict(list)
        root.mkdir()
        env = dict(PATH=os.environ['PATH'], HOME=str(root), JARVO_ROOT=str(root), LANG='C.UTF-8', TMPDIR=str(root))
        py = [sys.executable, '-I', '-X', 'utf8']
        if nazwa == 'Python':
            usluga = [*py, program / 'komputer/usluga.py']
            bramka = [*py, program / 'komputer/jarvo_cua.py']
        else:
            usluga, bramka = [program, 'usluga'], [program]
        start = time.monotonic()
        self.serwer = subprocess.Popen([*usluga, '--korzen', root, '--w-tle', '--przegladarka',
                                       os.environ['JARVO_KOMPUTER_CHROME_PROBA'], '--strona-testowa', strony],
                                      env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                      stderr=subprocess.DEVNULL)
        stos.callback(self.stop)
        stan = root / 'stan/komputer/usluga.json'
        while not stan.is_file():
            if self.serwer.poll() is not None or time.monotonic() - start > 60:
                raise RuntimeError(f'{nazwa}: start, kod {self.serwer.returncode}')
            time.sleep(.005)
        self.pomiary['start'].append((time.monotonic()-start)*1000)
        self.proces = subprocess.Popen([*bramka, 'mcp'], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                       stderr=subprocess.DEVNULL)

    def stop(self):
        if hasattr(self, 'proces'):
            self.proces.stdin.close()
            try:
                self.proces.wait(5)
            except subprocess.TimeoutExpired:
                self.proces.terminate()
                self.proces.wait()
            self.proces.stdout.close()
        self.serwer.terminate()
        self.serwer.wait(45)

    def rpc(self, metoda, params, pomiar=None):
        self.id += 1
        req = dict(jsonrpc='2.0', id=self.id, method=metoda, params=params)
        start = time.monotonic()
        self.proces.stdin.write(json.dumps(req, ensure_ascii=False).encode() + b'\n')
        self.proces.stdin.flush()
        while True:
            line = self.proces.stdout.readline()
            if not line:
                raise RuntimeError(f'{self.nazwa}: rozłączenie przy {metoda}')
            odp = json.loads(line)
            if odp.get('id') == self.id:
                break
        if pomiar:
            self.pomiary[pomiar].append((time.monotonic()-start)*1000)
        return odp

    def narzedzie(self, nazwa, args, pomiar=None):
        return self.rpc('tools/call', dict(name=nazwa, arguments=args), pomiar)


def porownaj(klienci, strony, tryb):
    n = bledy = 0

    def para(opis, fn):
        nonlocal n, bledy
        a, b = [fn(k) for k in klienci]
        for k, odp in zip(klienci, (a, b)):
            sc = odp.get('result', {}).get('structuredContent', {})
            for stan in (sc, sc.get('observation', {})):
                sid = stan.get('snapshot_id')
                if isinstance(sid, str):
                    k.identyfikatory.setdefault(sid, f's{len(k.identyfikatory)}')
        n += 1
        pola = list(roznice(normalizuj(a, klienci[0].identyfikatory), normalizuj(b, klienci[1].identyfikatory)))
        if pola:
            bledy += 1
            print(opis, 'różne pola:', len(pola), *pola[:5], flush=True)
        return a, b

    def narzedzie(nazwa, pomiar=None, **args):
        return para(nazwa, lambda k: k.narzedzie(nazwa, args, pomiar))

    def stan(obraz=False):
        wyniki = narzedzie('get_window_state', 'zrzut' if obraz else 'migawka', include_screenshot=obraz)
        for odp in wyniki:
            sc = odp['result']['structuredContent']
            assert sc.get('elements') and (not obraz or sc.get('screenshot_width')), 'brak migawki'
        return wyniki

    def klik(etykieta, wyniki, odmowa=False):
        def wywolaj(k):
            sc = wyniki[klienci.index(k)]['result']['structuredContent']
            token = next(el['element_token'] for el in sc['elements']
                         if el.get('label') == etykieta and el['role'] == 'push button')
            return k.narzedzie('click', {'element_token': token, 'window_id': sc['window_id']},
                               None if odmowa else 'klik z paragonem')
        for odp in para('klik', wywolaj):
            sc = odp['result']['structuredContent']
            if odmowa:
                assert sc['decision'] == 'czlowiek', 'brak odmowy'
            else:
                assert sc['effect'] == 'confirmed', 'brak potwierdzenia'

    for metoda in ['initialize', 'ping', 'tools/list']:
        para(metoda, lambda k: k.rpc(metoda, {}))
    narzedzie('set_config', max_image_dimension=1456)
    narzedzie('navigate', url=URL + 'formularz.html')
    wyniki = stan()
    for odp in wyniki:
        el = {e['label']: e for e in odp['result']['structuredContent']['elements']}
        assert el['Numer karty']['frame']['x'] > el['Płatność kartą']['frame']['x'], 'brak położenia OOPIF'
    if tryb == 'obciazenie':
        return n, bledy
    stan(True)
    klik('Zapłać 129 zł', wyniki, True)
    klik('Sprawdź dane', stan())
    for odp in stan():
        assert 'Dane sprawdzone' in str(odp['result']['structuredContent']['elements'])
    narzedzie('run_steps', steps=[{'click': {'name':'Imię i nazwisko'}}, {'type_text': {'text':'Łucja Żółć'}},
                                  {'click': {'name':'Zapłać 129 zł'}}], observe=True)
    stan()
    narzedzie('wait_for', text='Nieobecny napis', timeout_ms=100)
    narzedzie('scroll', direction='down', amount=3)
    stan()
    for k in klienci:
        k.pomiary['RSS KiB'].append(rss(k.serwer.pid) + rss(k.proces.pid))
    for i, plik in enumerate(sorted(strony.glob('*.html'))):
        print(plik.name, flush=True)
        # Każda strona to osobny cel. Powtarzanie tej samej domeny uruchamia ochronę przed pętlą.
        url = f'https://proba{i}.jarvo.test/{plik.name}'
        for odp in narzedzie('navigate', url=url):
            assert not odp['result']['isError'], 'odmowa nawigacji'
        if plik.name in ('platnosc_3ds.html', '3ds_platnosc.html', 'checkout.html'):
            # W tych dokumentach bank pojawia się po 300 ms, przyciski portfeli po 600 ms.
            time.sleep(.7)
        wynik = stan()
        for odp in wynik:
            assert odp['result']['structuredContent']['url'].startswith(url), 'inna strona po przejściu'
        if plik.name == 'spa.html':
            klik('Menu konta', wynik)
            stan()
        if plik.name in ('dluga.html', 'los-0.html', 'platnosc_3ds.html'):
            stan(True)
    return n, bledy


def proba(oryginal, binarka, tryb):
    with tempfile.TemporaryDirectory(prefix='k') as tmp, contextlib.ExitStack() as stos:
        root = Path(tmp)
        strony = root / 'strony'
        shutil.copytree(oryginal / 'komputer/strona_testowa', strony)
        losuj(strony)
        klienci = [Klient(n, p, root/n, strony, stos) for n, p in [('Python', oryginal), ('Rust', binarka)]]
        n, bledy = porownaj(klienci, strony, tryb)
        if tryb != 'obciazenie':
            for k in klienci:
                for metryka, liczby in k.pomiary.items():
                    print(k.nazwa, metryka, len(liczby), round(statistics.median(liczby), 3))
        print('odpowiedzi', n, 'różnice', bledy, flush=True)
        return bledy == 0


def main():
    oryginal, binarka = map(Path, sys.argv[1:3])
    tryb = sys.argv[3]
    if tryb != 'obciazenie':
        return int(not proba(oryginal, binarka, tryb))
    with contextlib.ExitStack() as stos:
        for _ in range(8):
            p = stos.enter_context(subprocess.Popen(['yes'], stdout=subprocess.DEVNULL))
            stos.callback(p.send_signal, signal.SIGTERM)
        with concurrent.futures.ThreadPoolExecutor(3) as pula:
            wyniki = [pula.submit(proba, oryginal, binarka, tryb) for _ in range(30)]
            ok = sum(f.result() for f in wyniki)
        print(f'OOPIF: {ok}/30')
        return int(ok != 30)


if __name__ == '__main__':
    sys.exit(main())
