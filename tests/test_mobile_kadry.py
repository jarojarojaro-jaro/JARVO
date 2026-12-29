"""Pakiet do sklepów: przerwany Android i spójność zestawu po błędzie zapisu."""

import json
import os
import signal
import subprocess
import sys
from pathlib import Path
from types import SimpleNamespace

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'profiles/jarvo-mobile/scripts'))
import pakiet  # noqa: E402
import urzadzenie as ur  # noqa: E402


@pytest.fixture
def sklep(tmp_path):
    (tmp_path / 'jarvo.app.json').write_text(json.dumps({'pakiet_android': 'pl.test', 'scheme': 'test'}))
    sklep = tmp_path / 'out/sklep'
    sklep.mkdir(parents=True)
    (sklep / 'zrzuty.yaml').write_text('kadry:\n  - {trasa: /}\n  - {trasa: /oferta}\n')
    return sklep


@pytest.mark.parametrize('dziennik', [True, False])
def test_drugie_ctrl_c_przy_wychodzeniu_z_demo(tmp_path, sklep, monkeypatch, capsys, dziennik):
    plik = tmp_path / 'przywrocenia.json' if dziennik else None
    if plik:
        plik.write_text(json.dumps({'inny': [{'ustawienie': 'obce', 'wartosc': '123'}]}))

    def sh(cmd, **kwargs):
        if cmd.startswith('pm list'):
            return 'package:pl.test'
        if cmd.startswith('am start'):
            raise KeyboardInterrupt
        if cmd.endswith('command exit'):
            signal.raise_signal(signal.SIGINT)  # wewnątrz bez_przerwan() w Zmiany.przywroc
            raise RuntimeError('device offline')
        return ''

    adb = SimpleNamespace(serial='test', plik_przywrocen=plik, zalegle=[], polacz=lambda: None, sh=sh)
    monkeypatch.setattr(ur, 'Adb', lambda: adb)
    monkeypatch.setattr(ur, 'urzadzenie_testowe', lambda _: {'jednorazowe': False})
    monkeypatch.setattr(ur, 'odczytaj', lambda *_: ('0', True))
    assert pakiet.main(['zrzuty', str(tmp_path), '--zrodlo', 'android']) == 130
    err = capsys.readouterr().err
    assert 'tryb demo paska stanu' in err and 'urzadzenie.py przywroc' in err and 'obce' not in err
    assert not (sklep / 'zrzuty.json').exists()


def _node(argv, cwd, env, timeout):
    if Path(argv[1]).name == 'zrzuty.cjs':
        surowe = Path(argv[3])
        for model in ('iphone', 'pixel'):
            for nazwa in ('start', 'oferta'):
                pakiet.ml.zapisz(surowe / f'{model}-jasny/{nazwa}.png', 'ekran')
        pakiet.ml.zapisz(surowe / 'zrzuty.json', '{"wyniki":[]}')
        return subprocess.CompletedProcess(argv, 0, '', '')
    zadania = json.loads(Path(argv[2]).read_text(encoding='utf-8'))
    for z in zadania:
        pakiet.ml.zapisz(z['out'], 'nowy')
    return subprocess.CompletedProcess(argv, 0, json.dumps([{'ok': True, 'out': z['out']} for z in zadania]), '')


@pytest.mark.parametrize('cel', ['phoneScreenshots', 'zrzuty.json', 'featureGraphic.png'])
def test_blad_podmiany_cofa_caly_komplet(tmp_path, sklep, monkeypatch, capsys, cel):
    monkeypatch.setattr(pakiet.ml, 'uruchom', _node)
    monkeypatch.setattr(subprocess, 'run', lambda argv, **kw: _node(argv, None, None, kw['timeout']))
    pakiet.ml.zapisz(tmp_path / 'dist-web/index.html', 'aplikacja')
    pakiet.ml.zapisz(tmp_path / 'assets/icon.png', 'ikona')
    obrazy = sklep / 'google/pl-PL/images'
    for p in (sklep / 'apple/pl-PL/ios-6.9/03.png', obrazy / 'phoneScreenshots/03.png', obrazy / 'icon.png',
              obrazy / 'featureGraphic.png', sklep / 'zrzuty.json', sklep / '.robocze/nowe/cudzy'):
        pakiet.ml.zapisz(p, 'stary-' + p.name)

    def stan():
        return {p: p.read_bytes() for p in sklep.rglob('*') if p.is_file()}

    przed = stan()
    replace = os.replace
    awaria = False

    def podmien(src, dst):
        nonlocal awaria
        if not awaria and Path(dst).name == cel and '.robocze' not in Path(dst).parts:
            awaria = True
            raise OSError('zajęty cel')
        replace(src, dst)

    monkeypatch.setattr(os, 'replace', podmien)
    cmd = 'grafiki' if cel == 'featureGraphic.png' else 'zrzuty'
    assert pakiet.main([cmd, str(tmp_path)]) == 1
    assert awaria and 'zajęty cel' in capsys.readouterr().err
    assert stan() == przed


def test_stare_ekrany_nie_zastepuja_brakujacego_raportu(tmp_path, sklep, monkeypatch, capsys):
    pakiet.ml.zapisz(tmp_path / 'dist-web/index.html', 'aplikacja')
    stary = pakiet.ml.zapisz(sklep / '.robocze/surowe/zrzuty.json', '{"wyniki":[]}')
    def awaria(*args, **kw):
        return subprocess.CompletedProcess([], 1, '', 'brak raportu')

    monkeypatch.setattr(pakiet.ml, 'uruchom', awaria)
    monkeypatch.setattr(subprocess, 'run', awaria)
    assert pakiet.main(['zrzuty', str(tmp_path)]) == 1
    assert 'zrzuty.cjs: brak raportu' in capsys.readouterr().err
    assert stary.is_file() and not (sklep / 'zrzuty.json').exists()
