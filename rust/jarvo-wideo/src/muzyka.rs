//! `jarvo skrypt muzyka`: muzyka pod obraz z `mgaudio` (mg-styles-15), kulminacja i koniec z cues.json, efekty w tych samych
//! chwilach, lektor w miksie, plan i kontrola.
//!
//! Decyzje (przepis, kulminacja, koniec, tempo, zdarzenia, proporcje lektora, ocena, plan JSON) są natywne w Ruście.
//! Synteza i mastering to biblioteka `mgaudio` istniejąca tylko w Pythonie (numpy/scipy/numba/soundfile): jej
//! wywołanie idzie przez wbudowany cienki most do venva dodatku `venv-mgaudio`, jak `earshot` w `projekt.rs`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Number, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::blad::Blad;
use jarvo_fundament::json as fjson;
use jarvo_fundament::przenosne::{Kodowanie, czytaj_tekst};
use jarvo_fundament::system;
use jarvo_narzedzia::profiles_eksperyment::parsuj_json;

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor;
use crate::krytyka::KatalogTymczasowyGuard;
use crate::narzedzia;
use crate::projekt;

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/muzyka.json")).expect("schemat muzyka.json"));

const KLATKA: f64 = 1.0 / 30.0;
const GLOS_NAD_MUZYKA: f64 = 10.0;
const SCISZENIE_POD_GLOSEM: f64 = 8.0;
const EFEKTY_POD_GLOSEM: f64 = 4.0;
const POD_GLOSEM_ZAKRES: (f64, f64) = (-22.0, -14.0);
const MOWA_KROK: f64 = 0.01;

// przepis → (opis, tempo domyślne i zakres, tonacja, do czego); kolejność jak w Pythonie
const PRZEPISY: [(&str, &str, &str, &str, &str); 15] = [
    (
        "synthwave",
        "neon lat 80.: bramkowany werbel, pad, bas w ósemkach, arpeggio (opcja lead)",
        "100 (84–118)",
        "a-moll",
        "synthwave, retro, gaming, nocne wydarzenie",
    ),
    (
        "darksynth",
        "ciemny syntezator, cyber",
        "110 (96–124)",
        "d frygijska",
        "HUD, technologia, cyberbezpieczeństwo",
    ),
    (
        "vaporwave",
        "zwolniony, rozmyty pop z taśmy (opcje slow, tape_stop)",
        "72 (60–90)",
        "F-dur",
        "nostalgia, retro internet",
    ),
    (
        "chiptune",
        "8-bit: fale prostokątne, trójkąt, szum",
        "150 (120–170)",
        "C-dur",
        "pixel art, gry, „level up”",
    ),
    (
        "techno",
        "minimalne techno z kliknięć, akordy dub",
        "124 (118–132)",
        "a-moll",
        "Bauhaus, geometria, architektura, design",
    ),
    (
        "acid",
        "bas TB-303 (opcja pattern)",
        "130 (124–140)",
        "a-moll",
        "klub, grafika kwasowa",
    ),
    (
        "pop",
        "EDM-pop, supersaw na kulminacji",
        "122 (110–130)",
        "C-dur",
        "płaski wektor, produkt 3D, promo",
    ),
    (
        "future_bass",
        "miękkie supersaw, przerwa przed kulminacją (opcja gap)",
        "150 (130–165)",
        "D-dur",
        "płyn, morph, kosmetyki",
    ),
    (
        "trap",
        "808 i hi-hat; uderzenia 808 na zdarzeniach (opcja accent_hits)",
        "140 (130–160)",
        "e-moll",
        "szybkie napisy, social, ogłoszenie",
    ),
    (
        "glitch_hop",
        "zacięcia, bitcrush, stop taśmy",
        "105 (95–115)",
        "e-moll",
        "glitch, technologia, gaming",
    ),
    (
        "lofi",
        "pianino albo rhodes, trzaski płyty (opcje keys, flavor chill/boombap, vinyl)",
        "84 (70–96)",
        "F-dur",
        "kreska, kolaż, ziarno, kawiarnia, rzemiosło",
    ),
    (
        "ambient",
        "spokojne pady (opcja flavor glass/product/piano)",
        "78/100/72",
        "E-dur",
        "zorza i szkło, rysunek linią, produkt premium",
    ),
    (
        "guofeng",
        "pentatonika chińska: cytra, flet dizi (opcje flavor, dizi)",
        "92/84 (76–110)",
        "D gong",
        "tylko gdy temat filmu tego chce",
    ),
    (
        "variety",
        "skoczne: pizzicato, ukulele (opcja flavor bouncy/cute)",
        "128/112",
        "F-dur",
        "napisy show, humor, naklejki",
    ),
    (
        "explainer",
        "marimba i czyste bębny",
        "112 (100–124)",
        "D-dur",
        "explainer, izometria, „jak to działa”",
    ),
];

// styl ze skilla style-motion → (wzór mg-styles-15, przepis, alternatywa)
const STYLE: [(&str, &str, &str, Option<&str>); 15] = [
    ("kreska", "05-cel-boil", "lofi", Some("variety")),
    ("rysunek-linia", "02-line-art", "ambient", Some("explainer")),
    ("plaski-wektor", "01-flat-vector", "pop", Some("future_bass")),
    ("izometria", "03-isometric", "explainer", Some("pop")),
    ("3d", "04-3d-render", "pop", Some("ambient")),
    ("morph", "08-morph", "future_bass", Some("techno")),
    ("naklejki", "19-paperclip", "explainer", Some("pop")),
    ("kolaz", "06-collage", "lofi", Some("vaporwave")),
    ("hud", "22-hud", "darksynth", Some("techno")),
    ("zorza-szklo", "12-aurora-glass", "ambient", Some("future_bass")),
    ("plyn", "07-liquid", "future_bass", Some("lofi")),
    ("bauhaus", "09-bauhaus", "techno", Some("explainer")),
    ("synthwave", "10-synthwave", "synthwave", Some("darksynth")),
    ("pixel", "20-pixel", "chiptune", None),
    ("napisy-show", "18-hanazi", "variety", Some("pop")),
];

// wzór mg-styles-15 → (przepis, domyślne opcje przepisu) z przypiętego commitu mg-styles-15
fn wzor_styles(wzor: &str) -> Option<(&'static str, Map<String, Value>)> {
    let (przepis, opcje): (&str, Value) = match wzor {
        "05-cel-boil" => ("lofi", json!({"keys": "piano"})),
        "02-line-art" => ("ambient", json!({"flavor": "piano"})),
        "01-flat-vector" => ("pop", json!({})),
        "03-isometric" => ("explainer", json!({})),
        "04-3d-render" => ("pop", json!({"bpm": 118})),
        "08-morph" => ("future_bass", json!({"bpm": 140})),
        "19-paperclip" => ("explainer", json!({})),
        "06-collage" => ("lofi", json!({"flavor": "boombap", "keys": "piano"})),
        "22-hud" => ("darksynth", json!({})),
        "12-aurora-glass" => ("ambient", json!({"flavor": "glass"})),
        "07-liquid" => ("future_bass", json!({})),
        "09-bauhaus" => ("techno", json!({})),
        "10-synthwave" => ("synthwave", json!({})),
        "20-pixel" => ("chiptune", json!({})),
        "18-hanazi" => ("variety", json!({})),
        _ => return None,
    };
    Some((przepis, opcje.as_object().cloned().unwrap_or_default()))
}

fn sound_mjs(nazwa: &str) -> Option<(&'static str, Value, f64, f64)> {
    let (funkcja, opcje, dl, sync): (&str, Value, f64, f64) = match nazwa {
        "pop" => ("pop", json!({"kind": "bubble"}), 0.14, 0.0),
        "tick" => ("tick", json!({"kind": "hi"}), 0.03, 0.0),
        "thump" => ("impact", json!({"kind": "thud"}), 0.28, 0.0),
        "crack" => ("impact", json!({"kind": "punch"}), 0.18, 0.0),
        "whoosh" => ("whoosh", json!({"kind": "swoosh"}), 0.5, 0.5),
        "whip" => ("swish", json!({}), 0.3, 0.0),
        "riser" => ("riser", json!({"kind": "hybrid"}), 1.2, 1.0),
        "scratch" => ("record_scratch", json!({"kind": "stop"}), 0.25, 0.0),
        "sparkle" => ("sparkle", json!({}), 0.9, 0.0),
        "drip" => ("drip", json!({}), 0.2, 0.0),
        "boing" => ("boing", json!({}), 0.5, 0.0),
        "splash" => ("splash", json!({}), 0.45, 0.0),
        "click" => ("click", json!({"kind": "soft"}), 0.05, 0.0),
        "step" => ("tick", json!({"kind": "wood"}), 0.04, 0.0),
        "fall" => ("slide_whistle", json!({"up": false}), 0.45, 0.0),
        "chime" => ("chime", json!({}), 1.2, 0.0),
        "chirp" => ("blip", json!({"kind": "fm"}), 0.18, 0.0),
        "burner" => ("whoosh", json!({"kind": "fire"}), 1.0, 0.5),
        "buzz" => ("ui", json!({"kind": "error"}), 0.6, 0.0),
        _ => return None,
    };
    Some((funkcja, opcje, dl, sync))
}

fn rola(nazwa: &str) -> Option<&'static str> {
    Some(match nazwa {
        "whoosh" | "whip" | "fall" | "burner" | "swish" => "ruch",
        "riser" | "reverse_cymbal" | "swell" | "charge" | "lock_on" => "narastanie",
        "thump" | "crack" | "impact" | "boom" | "sub_drop" | "text_hit" | "transition" | "stamp" => "uderzenie",
        "sparkle" | "chime" | "shimmer_hit" | "magic" | "ding" => "blysk",
        "pop" | "drip" | "boing" | "chirp" | "blip" | "bubble" | "sticker_slap" | "coin" => "pojawienie",
        "click" | "tick" | "step" | "buzz" | "shutter" | "hud_beep" | "hud_ping" | "ui" => "klik",
        "scratch" | "splash" | "glitch" => "przejscie",
        _ => return None,
    })
}

const MG_RODZINY: [(&str, &str); 13] = [
    (
        "ruch",
        "whoosh(dur, kind=swoosh|air|swish|heavy|sci|cloth|fire|soft, direction) · swish · transition(dur, kind=whoosh_hit|riser_hit|reverse_hit|swish_pop)",
    ),
    (
        "napięcie i uderzenia",
        "riser(dur, kind=hybrid|noise|tonal|shepard|sweep) · downlifter · impact(kind=cinematic|punch|soft|metal|glitch|thud|trailer, size) · boom · sub_drop · reverse_cymbal · charge",
    ),
    (
        "interfejs",
        "pop(kind=mouth|bubble|soft|cork, pitch) · blip · click(kind=soft|hard|mouse|switch|wood) · tick(kind=clock|hi|wood|tock) · toggle · ding · ui(kind=confirm|error|notify|hover|swipe|open|close)",
    ),
    (
        "ciecz",
        "bubble · bubbles · drip · gloop · splash · squelch · morph · stretch",
    ),
    (
        "papier i biurko",
        "paper(kind=rustle|flip|crumple|slide) · tape_rip · sticker_slap · sticker_peel · stamp(kind=seal|rubber|wood) · pen · shutter(kind=dslr|film|phone) · typewriter · typing · scissors",
    ),
    (
        "glitch",
        "glitch(dur, kind=digital|data|error|crunch|stutter) · bitcrush_burst · digital_noise · data_chirp",
    ),
    (
        "retro media",
        "vhs_noise · head_switch · vinyl · static · crt_on · crt_off · crt_whine · power_down",
    ),
    (
        "sci-fi i HUD",
        "laser(kind=pew|zap|beam) · hud_beep · hud_scan · lock_on · hud_data · hud_open · hud_alert · hud_ping",
    ),
    ("magia", "sparkle · shimmer_hit · magic · chime"),
    ("8-bit", "coin · jump · powerup · oneup · explosion_8bit"),
    (
        "kreskówka",
        "boing · sproing · duang · slide_whistle · squeak · zip_ · cork_pop · rimshot_joke · heartbeat",
    ),
    ("napisy", "text_hit(kind=slam|flash|pop|glitch)"),
    (
        "perkusja",
        "drums.gong · drums.taiko · drums.woodblock · drums.crash · drums.tom (prefiks drums.)",
    ),
];

const UWAGI_PL: [(&str, &str); 11] = [
    ("duration ([\\d.]+)s != ([\\d.]+)s", "długość {0} s zamiast {1} s"),
    ("NaN/Inf samples", "w dźwięku są wartości NaN/Inf"),
    (
        "true peak (\\S+) dBTP > -1",
        "szczyt prawdziwy {0} dBTP, powyżej −1 (przester na telefonie)",
    ),
    ("DC offset (.+)", "przesunięcie DC {0}"),
    ("(\\d+) clipped samples", "{0} próbek przesterowanych"),
    (
        "too much sub \\(<60 Hz = (\\S+)% of energy\\)",
        "za dużo subbasu: {0}% energii poniżej 60 Hz",
    ),
    ("harsh 2-5 kHz \\((\\S+)% of energy\\)", "ostro w 2–5 kHz: {0}% energii"),
    (
        "dull \\(almost nothing above 5 kHz\\)",
        "głucho: prawie nic powyżej 5 kHz",
    ),
    ("thin low end \\(<250 Hz\\)", "chudy dół: mało energii poniżej 250 Hz"),
    (
        "phase problem \\(L/R correlation (\\S+)\\)",
        "faza: korelacja L/P {0}, w mono część dźwięku zniknie",
    ),
    (
        "silence gap (\\S+)s",
        "cisza {0} s w środku (zamierzona przerwa? jeśli nie: przepis bez gap/tape_stop)",
    ),
];

const MOST: &str = r#"
import json, math, os, sys
from pathlib import Path

GLOS_NAD_MUZYKA = 10.0
SCISZENIE_POD_GLOSEM = 8.0
EFEKTY_POD_GLOSEM = 4.0
MOWA_SCAL = 0.5
MOWA_PRZED, MOWA_PO = 0.12, 0.4
Z_DLUGOSCIA = {"whoosh": "dur", "swish": "dur", "riser": "dur", "sparkle": "dur", "slide_whistle": "dur"}
Z_WYSOKOSCIA = {"pop", "drip", "boing"}


def obwiednia(x, sr=48000):
    import numpy as np
    n = sr // 100
    x = np.asarray(x, dtype=np.float64)
    k = len(x) // n
    e = (x[:k * n].reshape(k, n) ** 2).mean(axis=1)
    return [float(v) for v in np.where(e > 1e-10, 10 * np.log10(np.maximum(e, 1e-30)), -100.0)]


def segmenty_mowy(env_db, krok=0.01, scal=MOWA_SCAL, min_dl=0.08):
    if not env_db:
        return []
    srt = sorted(env_db)
    prog = max(-55.0, srt[int(0.95 * (len(srt) - 1))] - 35.0)
    seg = []
    for i, v in enumerate(env_db):
        if v <= prog:
            continue
        t0, t1 = i * krok, (i + 1) * krok
        if seg and t0 - seg[-1][1] < scal - 1e-9:
            seg[-1][1] = t1
        else:
            seg.append([t0, t1])
    return [(round(a, 3), round(b, 3)) for a, b in seg if b - a >= min_dl - 1e-9]


def krzywa_sciszenia(segmenty, dlugosc, glebokosc, przed=MOWA_PRZED, po=MOWA_PO, krok=0.01):
    n = int(round(dlugosc / krok)) + 1
    g = [0.0] * n
    for a, b in segmenty:
        for i in range(max(0, int((a - przed) / krok) - 1), min(n, int((b + po) / krok) + 2)):
            t = i * krok
            if t < a:
                d = -glebokosc * max(0.0, t - (a - przed)) / przed
            elif t <= b:
                d = -glebokosc
            else:
                d = -glebokosc * max(0.0, 1 - (t - b) / po)
            g[i] = min(g[i], round(d, 4) + 0.0)
    return g


def dzwiek_efektu(z, sfx, drums, form):
    nazwa = z["funkcja"]
    modul, fn = (drums, nazwa[6:]) if nazwa.startswith("drums.") else (sfx, nazwa)
    f = getattr(modul, fn, None)
    if fn.startswith("_") or not callable(f):
        raise SystemExit(f"nieznany efekt mgaudio {nazwa!r} (lista: jarvo skrypt muzyka efekty)")
    opcje = dict(z["opcje"])
    if z["zrodlo"] == "sound.mjs":
        if fn in Z_DLUGOSCIA:
            opcje[Z_DLUGOSCIA[fn]] = z["dlugosc"]
        akord = form.chord_at(z["chwila"])
        if fn == "chime":
            opcje["notes"] = tuple(n + 24 for n in akord[:4])
        elif fn == "sparkle":
            opcje.update(key=form.key, mode="minor_pentatonic" if "minor" in form.mode else "major_pentatonic")
        elif fn == "blip":
            opcje["note"] = akord[-1] + 24
        if fn in Z_WYSOKOSCIA and z["pitch"]:
            opcje["pitch"] = float(z["pitch"])
    try:
        s = f(**opcje)
    except TypeError as e:
        raise SystemExit(f"efekt {nazwa}: złe opcje {opcje}: {e}")
    if z["pitch"] and float(z["pitch"]) > 0 and abs(float(z["pitch"]) - 1) > 1e-3 \
            and not (z["zrodlo"] == "sound.mjs" and fn in Z_WYSOKOSCIA):
        s = s.pitch(12 * math.log2(float(z["pitch"])))
    return s


def wczytaj_lektora(sciezka):
    import numpy as np
    import subprocess
    r = subprocess.run(["ffmpeg", "-v", "error", "-nostdin", "-i", str(sciezka), "-f", "f32le", "-ac", "2", "-ar", "48000",
                        "-"], capture_output=True)
    if r.returncode or not r.stdout:
        raise SystemExit(f"nie umiem odczytać lektora {sciezka}: {r.stderr.decode(errors='replace')[:200]}")
    return np.frombuffer(r.stdout, dtype=np.float32).reshape(-1, 2).T.astype(np.float64)


def dodaj_lektora(m, dane, od, dlugosc):
    import numpy as np
    from mgaudio.core import as_sound
    sr = 48000
    if od + dane.shape[1] / sr > dlugosc + 0.05:
        raise SystemExit(f"lektor ({dane.shape[1] / sr:.2f} s od {od:g} s) dłuższy niż film ({dlugosc:.2f} s)")
    poziom_muzyki = m.group("music").level if m.group("music").level is not None else -20.0
    m.track("lektor", group="glos", level=poziom_muzyki + GLOS_NAD_MUZYKA).add(as_sound(dane.astype(np.float32)), at=od)
    env = [-100.0] * int(round(od * 100)) + obwiednia(dane.mean(axis=0), sr)
    segmenty = segmenty_mowy(env)
    t = np.arange(m.N) / sr
    siatka = np.arange(int(round(dlugosc / 0.01)) + 1) * 0.01
    for grupa, gleb in (("music", SCISZENIE_POD_GLOSEM), ("sfx", EFEKTY_POD_GLOSEM)):
        g = 10 ** (np.interp(t, siatka, krzywa_sciszenia(segmenty, dlugosc, gleb)) / 20)
        m.group(grupa).post_fx.append(lambda x, g=g: x * g[None, :])
    m.master_kw.update(warmth=0.0, air=0.0, tilt=0.0)
    return {"segmenty": segmenty, "mowa_s": round(sum(b - a for a, b in segmenty), 2),
            "poziom_lufs_przed_masterem": poziom_muzyki + GLOS_NAD_MUZYKA}


def zapisz_sciezki(m, wav):
    import numpy as np
    import soundfile as sf
    grupy = {k: np.asarray(v, dtype=np.float64) for k, v in m.stems.items() if k.startswith("group.")}
    if not grupy:
        return {}
    rms = lambda x: float(np.sqrt(np.mean(np.square(x))) + 1e-12)
    gotowy, sr = sf.read(str(wav), always_2d=True)
    master = rms(gotowy.T.mean(axis=0)) / rms(sum(v.mean(axis=0) for v in grupy.values()))
    warstwy = {}
    for k, v in grupy.items():
        nazwa = {"group.sfx": "efekty", "group.glos": "glos"}.get(k, "muzyka")
        warstwy[nazwa] = warstwy[nazwa] + v if nazwa in warstwy else v
    kat = wav.with_name(f"{wav.stem}.sciezki")
    kat.mkdir(parents=True, exist_ok=True)
    wynik = {}
    for nazwa, v in warstwy.items():
        if not np.any(np.abs(v) > 1e-6):
            continue
        plik = kat / f"{nazwa}.wav"
        sf.write(str(plik), (v * master).T.astype(np.float32), sr, subtype="FLOAT")
        wynik[nazwa] = str(plik)
    return wynik


def slyszalnosc_raw(m, polozone, wav, dlugosc):
    import numpy as np
    import soundfile as sf
    st = m.stems
    mono = lambda x: np.asarray(x, dtype=np.float64).mean(axis=0) if np.ndim(x) == 2 else np.asarray(x, dtype=np.float64)
    rms = lambda x: float(np.sqrt(np.mean(np.square(x))) + 1e-12)
    przed = sum(mono(v) for k, v in st.items() if k.startswith("group."))
    gotowy, sr = sf.read(str(wav), always_2d=True)
    master = rms(mono(gotowy.T)) / rms(przed)
    surowe, bufory = np.zeros(m.N), []
    for z, s in polozone:
        d = mono(s.data) * 10 ** (z["db"] / 20)
        i0 = max(0, round((z["chwila"] - s.sync) * sr))
        d = d[:max(0, m.N - i0)]
        surowe[i0:i0 + len(d)] += d
        bufory.append((z, i0, d))
    grupa = rms(mono(st["group.sfx"])) / rms(surowe) if "group.sfx" in st else 1.0
    tlo_grupy = [mono(st[k]) for k in ("group.music", "group.glos") if k in st]
    tlo = obwiednia(sum(tlo_grupy) * master, sr) if tlo_grupy else [-100.0] * int(dlugosc * 100)
    zdarzenia = [{"nazwa": z["nazwa"], "start": i0 / sr, "env": obwiednia(d * grupa * master, sr), "rola": [z["rola"]],
                  "glosnosc": 0.5 * 10 ** (z["db"] / 20)} for z, i0, d in bufory]
    return {"tlo": tlo, "zdarzenia": zdarzenia}


def lektor_w_miksie_raw(m, wav):
    import numpy as np
    import soundfile as sf
    st = m.stems
    mono = lambda x: np.asarray(x, dtype=np.float64).mean(axis=0)
    rms = lambda x: float(np.sqrt(np.mean(np.square(x))) + 1e-12)
    gotowy, sr = sf.read(str(wav), always_2d=True)
    master = rms(gotowy.T.mean(axis=0)) / rms(sum(mono(v) for k, v in st.items() if k.startswith("group.")))
    return {"glos": obwiednia(mono(st["group.glos"]) * master, sr),
            "muzyka": obwiednia(mono(st["group.music"]) * master, sr)}


def glowna(zad):
    import numpy as np
    import soundfile as sf
    sys.path.insert(0, str(Path(zad["mgstyles"]) / "lib" / "audio"))
    from mgaudio import drums, qc, recipes, sfx, sync
    if zad["tryb"] == "sprawdz":
        res = qc.analyze(str(Path(zad["wav"])), expected=None, onsets=False)
        return {"res": res}
    try:
        m = recipes.recipe(zad["przepis"], **zad["kw"])
    except TypeError as e:
        raise SystemExit(f"przepis {zad['przepis']}: {e} (opcje: jarvo skrypt muzyka przepisy)")
    f = m.form
    umieszczone, polozone = [], []
    for z in zad["zd"]:
        s = dzwiek_efektu(z, sfx, drums, f)
        chwila = z["chwila"]
        if chwila - s.sync < 0:
            s = s.trim(s.sync - chwila)
        m.sfx(s, at=chwila, gain=z["db"], pan=z["pan"])
        polozone.append((z, s))
        umieszczone.append({"nazwa": z["nazwa"], "zrodlo": z["zrodlo"], "chwila": round(chwila, 3),
                            "start": round(chwila - s.sync, 3), "glosnosc_db": z["db"], "rola": z["rola"]})
    lektor_info = None
    if zad.get("lektor"):
        lektor_info = dodaj_lektora(m, wczytaj_lektora(Path(zad["lektor"]["plik"])), zad["lektor"]["od"], zad["dlugosc"])
    wav = Path(zad["wav"])
    m.export(str(wav), lufs=zad["lufs"], tp=-1.5 if zad["obraz"] else -1.0, analyze=False)
    sciezki = zapisz_sciezki(m, wav)
    res = qc.analyze(str(wav), expected=zad["dlugosc"], onsets=False)
    return {
        "fs": f.summary(),
        "bars": [round(t, 3) for t in f.bars(0, zad["dlugosc"]) if t >= -1e-6],
        "siatka_surowa": [list(x) for x in sync.grid_report(zad["trafienia"], m.grid, 8)],
        "umieszczone": umieszczone,
        "res": res,
        "sciezki": sciezki,
        "slyszalnosc": slyszalnosc_raw(m, polozone, wav, zad["dlugosc"]) if polozone else None,
        "lektor_info": lektor_info,
        "lektor_env": lektor_w_miksie_raw(m, wav) if lektor_info else None,
    }


def main():
    zad_path, wynik_path = sys.argv[1], sys.argv[2]
    zad = json.loads(Path(zad_path).read_text(encoding="utf-8"))
    try:
        wynik = glowna(zad)
    except SystemExit as e:
        Path(wynik_path).write_text(json.dumps({"systemexit": str(e)}, ensure_ascii=False), encoding="utf-8")
        sys.exit(1)
    Path(wynik_path).write_text(json.dumps(wynik, ensure_ascii=False), encoding="utf-8")


if __name__ == "__main__":
    main()
"#;

fn f64_value(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn p_str<'a>(pola: &'a Map<String, Value>, klucz: &str) -> Option<&'a str> {
    pola.get(klucz).and_then(Value::as_str)
}

fn p_f64(pola: &Map<String, Value>, klucz: &str) -> Option<f64> {
    pola.get(klucz).and_then(Value::as_f64)
}

fn p_bool(pola: &Map<String, Value>, klucz: &str) -> bool {
    pola.get(klucz).is_some_and(fjson::prawdziwa)
}

fn float_py(v: &Value) -> Result<f64, BladSkryptu> {
    match v {
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| traceback("OverflowError", "int too large to convert to float")),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::String(s) => s.trim().parse::<f64>().map_err(|_| {
            traceback(
                "ValueError",
                format!("could not convert string to float: {}", system::repr_napisu(s)),
            )
        }),
        Value::Null => Err(traceback(
            "TypeError",
            "float() argument must be a string or a real number, not 'NoneType'",
        )),
        inne => Err(traceback(
            "TypeError",
            format!(
                "float() argument must be a string or a real number, not '{}'",
                fjson::typ_pythona(inne)
            ),
        )),
    }
}

fn opcje_jako_mape(v: &Value) -> Result<Map<String, Value>, BladSkryptu> {
    match v {
        Value::Object(o) => Ok(o.clone()),
        Value::String(s) => {
            if s.is_empty() {
                Ok(Map::new())
            } else {
                Err(traceback(
                    "ValueError",
                    "dictionary update sequence element #0 has length 1; 2 is required".to_owned(),
                ))
            }
        }
        Value::Array(a) => {
            let mut m = Map::new();
            for (i, x) in a.iter().enumerate() {
                let Some(para) = x.as_array() else {
                    return Err(traceback(
                        "TypeError",
                        format!("cannot convert dictionary update sequence element #{i} to a sequence"),
                    ));
                };
                if para.len() != 2 {
                    return Err(traceback(
                        "ValueError",
                        format!(
                            "dictionary update sequence element #{i} has length {}; 2 is required",
                            para.len()
                        ),
                    ));
                }
                let klucz = match &para[0] {
                    Value::String(s) => s.clone(),
                    inne => fjson::tekst_pythona(inne),
                };
                m.insert(klucz, para[1].clone());
            }
            Ok(m)
        }
        inne => Err(traceback(
            "TypeError",
            format!("'{}' object is not iterable", fjson::typ_pythona(inne)),
        )),
    }
}

fn glosnosc_db(vol: Option<&Value>) -> Result<f64, BladSkryptu> {
    let v = match vol {
        None | Some(Value::Null) => 0.5,
        Some(x) => float_py(x)?,
    };
    if v <= 0.0 {
        return Ok(-12.0);
    }
    let x = 20.0 * (v / 0.5).log10();
    let x = if x.is_nan() { 4.0 } else { x.clamp(-12.0, 4.0) };
    Ok(edytor::zaokraglij(x, 2))
}

#[derive(Debug, Clone)]
struct ZdarzenieM {
    nazwa: String,
    funkcja: String,
    opcje: Value,
    dlugosc: Option<f64>,
    chwila: f64,
    rola: String,
    db: f64,
    pan: Value,
    pitch: Value,
    zrodlo: String,
}

impl ZdarzenieM {
    fn jako_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("nazwa".to_owned(), Value::String(self.nazwa.clone()));
        m.insert("funkcja".to_owned(), Value::String(self.funkcja.clone()));
        m.insert("opcje".to_owned(), self.opcje.clone());
        m.insert("dlugosc".to_owned(), self.dlugosc.map_or(Value::Null, f64_value));
        m.insert("chwila".to_owned(), f64_value(self.chwila));
        m.insert("rola".to_owned(), Value::String(self.rola.clone()));
        m.insert("db".to_owned(), f64_value(self.db));
        m.insert("pan".to_owned(), self.pan.clone());
        m.insert("pitch".to_owned(), self.pitch.clone());
        m.insert("zrodlo".to_owned(), Value::String(self.zrodlo.clone()));
        Value::Object(m)
    }
}

fn zdarzenie(c: &Map<String, Value>) -> Result<ZdarzenieM, BladSkryptu> {
    let t_val = c.get("t").ok_or_else(|| traceback("KeyError", "'t'"))?;
    let t = float_py(t_val)?;
    let pan = c.get("pan").cloned().unwrap_or(Value::Null);
    let pitch = c.get("pitch").cloned().unwrap_or(Value::Null);
    let vol = c.get("vol");
    if c.get("mg").is_some_and(fjson::prawdziwa) {
        let mg = c.get("mg").cloned().unwrap_or(Value::Null);
        let nazwa = fjson::tekst_pythona(&mg);
        let funkcja = nazwa.rsplit('.').next().unwrap_or("").to_owned();
        let opcje_val = c
            .get("opcje")
            .filter(|v| fjson::prawdziwa(v))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let opcje = Value::Object(opcje_do_slownika(&opcje_val)?);
        let rola = rola(&funkcja).unwrap_or("inne").to_owned();
        return Ok(ZdarzenieM {
            nazwa,
            funkcja,
            opcje,
            dlugosc: None,
            chwila: t,
            rola,
            db: glosnosc_db(vol)?,
            pan,
            pitch,
            zrodlo: "mg".to_owned(),
        });
    }
    let sfx_raw = c.get("sfx").filter(|v| fjson::prawdziwa(v)).cloned();
    let nazwa = match sfx_raw {
        Some(v) => fjson::tekst_pythona(&v),
        None => "pop".to_owned(),
    };
    let (funkcja, opcje, dl_dom, sync) = sound_mjs(&nazwa).unwrap_or_else(|| sound_mjs("pop").expect("pop"));
    let dur_raw = c.get("dur").filter(|v| fjson::prawdziwa(v));
    let dl = match dur_raw {
        Some(v) => float_py(v)?,
        None => dl_dom,
    };
    let nazwa_out = if sound_mjs(&nazwa).is_some() {
        nazwa.clone()
    } else {
        "pop".to_owned()
    };
    let rola_out = rola(&nazwa).unwrap_or("pojawienie").to_owned();
    Ok(ZdarzenieM {
        nazwa: nazwa_out,
        funkcja: funkcja.to_owned(),
        opcje,
        dlugosc: Some(dl),
        chwila: edytor::zaokraglij(t + sync * dl, 4),
        rola: rola_out,
        db: glosnosc_db(vol)?,
        pan,
        pitch,
        zrodlo: "sound.mjs".to_owned(),
    })
}

fn opcje_do_slownika(v: &Value) -> Result<Map<String, Value>, BladSkryptu> {
    // `dict(c.get("opcje") or {})`
    opcje_jako_mape(v)
}

fn kulminacja_z_cues(zd: &[ZdarzenieM], dlugosc: f64) -> Option<usize> {
    let mut best: Option<usize> = None;
    for (i, z) in zd.iter().enumerate() {
        if !matches!(z.rola.as_str(), "uderzenie" | "narastanie") {
            continue;
        }
        if !(0.2 * dlugosc <= z.chwila && z.chwila <= 0.8 * dlugosc) {
            continue;
        }
        let klucz = |x: &ZdarzenieM| (x.db, -((x.chwila - 0.62 * dlugosc).abs()));
        match best {
            None => best = Some(i),
            Some(b) => {
                let kb = klucz(&zd[b]);
                let kx = klucz(z);
                if kx > kb {
                    best = Some(i);
                }
            }
        }
    }
    best
}

fn koniec_z_cues(zd: &[ZdarzenieM], dlugosc: f64, kulminacja: Option<f64>) -> Option<usize> {
    let mut best: Option<usize> = None;
    for (i, z) in zd.iter().enumerate() {
        if z.rola != "blysk" {
            continue;
        }
        if z.chwila < 0.6 * dlugosc || z.chwila.is_nan() {
            continue;
        }
        if let Some(k) = kulminacja
            && (z.chwila <= k + 0.5 || z.chwila.is_nan())
        {
            continue;
        }
        if z.chwila >= dlugosc - 0.3 || z.chwila.is_nan() {
            continue;
        }
        match best {
            None => best = Some(i),
            Some(b) => {
                if z.chwila > zd[b].chwila {
                    best = Some(i);
                }
            }
        }
    }
    best
}

fn chwile_do_tempa(zd: &[ZdarzenieM]) -> Vec<f64> {
    let mut czasy: Vec<f64> = zd.iter().map(|z| z.chwila).collect();
    czasy.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut out: Vec<f64> = Vec::new();
    for t in czasy {
        if out.last().is_none_or(|&ostatni| t - ostatni > KLATKA) {
            out.push(edytor::zaokraglij(t, 4));
        }
    }
    out
}

fn tlok(zd: &[ZdarzenieM]) -> Vec<String> {
    let mut ch: Vec<f64> = zd.iter().map(|z| z.chwila).collect();
    ch.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut uw = Vec::new();
    let mut i = 0usize;
    for j in 0..ch.len() {
        while ch[j] - ch[i] > KLATKA {
            i += 1;
        }
        if j - i + 1 == 4 {
            uw.push(format!("{:.2} s: 4 efekty w jednej klatce (najwyżej 3)", ch[i]));
        }
    }
    uw
}

fn uwaga_pl(w: &str) -> String {
    for (wzor, tekst) in UWAGI_PL {
        let re = match Regex::new(&format!(r"\A(?:{wzor})\z")) {
            Ok(r) => r,
            Err(_) => continue,
        };
        if let Some(cap) = re.captures(w) {
            let mut wynik = tekst.to_owned();
            for i in 0..cap.len() {
                if let Some(g) = cap.get(i) {
                    wynik = wynik.replace(&format!("{{{i}}}"), g.as_str());
                }
            }
            return wynik;
        }
    }
    w.to_owned()
}

struct PlanMuzyki {
    przepis: String,
    opcje: Map<String, Value>,
    wzor: Option<String>,
    styl: Option<String>,
    dlugosc: f64,
    kulminacja: Option<f64>,
    koniec: Option<f64>,
    tempo: Option<f64>,
    trafienia: Vec<f64>,
    zrodla: Map<String, Value>,
}

type WyborPrzepisu = (String, Map<String, Value>, Option<String>);

fn wybierz_przepis(pola: &Map<String, Value>) -> Result<WyborPrzepisu, BladSkryptu> {
    let opcje_val = match p_str(pola, "opcje").filter(|s| !s.is_empty()) {
        Some(s) => parsuj_json(s).map_err(BladSkryptu::from)?,
        None => Value::Object(Map::new()),
    };
    let opcje = opcje_jako_mape(&opcje_val)?;
    if let Some(styl) = p_str(pola, "styl").filter(|s| !s.is_empty()) {
        let Some(&(wzor, przepis, _alt, _)) = STYLE.iter().find(|(n, _, _, _)| *n == styl) else {
            let nazwy: Vec<&str> = STYLE.iter().map(|(n, _, _, _)| *n).collect();
            return Err(BladSkryptu::SystemExit(format!(
                "nieznany styl {}: {}",
                system::repr_napisu(styl),
                nazwy.join(", ")
            )));
        };
        return Ok((przepis.to_owned(), opcje, Some(wzor.to_owned())));
    }
    let przepis = p_str(pola, "przepis").filter(|s| !s.is_empty()).unwrap_or("explainer");
    if !PRZEPISY.iter().any(|(n, _, _, _, _)| *n == przepis) {
        let nazwy: Vec<&str> = PRZEPISY.iter().map(|(n, _, _, _, _)| *n).collect();
        return Err(BladSkryptu::SystemExit(format!(
            "nieznany przepis {}: {}",
            system::repr_napisu(przepis),
            nazwy.join(", ")
        )));
    }
    Ok((przepis.to_owned(), opcje, None))
}

fn plan_muzyki(pola: &Map<String, Value>, dlugosc: f64, zd: &[ZdarzenieM]) -> Result<PlanMuzyki, BladSkryptu> {
    let (przepis, opcje, wzor) = wybierz_przepis(pola)?;
    let styl = p_str(pola, "styl").filter(|s| !s.is_empty()).map(str::to_owned);
    let mut kul = p_f64(pola, "kulminacja");
    let mut zrodla = Map::new();
    if kul.is_none() {
        if let Some(idx) = kulminacja_z_cues(zd, dlugosc) {
            let z = &zd[idx];
            kul = Some(z.chwila);
            zrodla.insert(
                "kulminacja".to_owned(),
                Value::String(format!("{} w {:.2} s (cues.json)", z.nazwa, z.chwila)),
            );
        }
    } else {
        zrodla.insert("kulminacja".to_owned(), Value::String("--kulminacja".to_owned()));
    }
    let mut kon = p_f64(pola, "koniec");
    if kon.is_none() {
        if let Some(idx) = koniec_z_cues(zd, dlugosc, kul) {
            let z = &zd[idx];
            kon = Some(z.chwila);
            zrodla.insert(
                "koniec".to_owned(),
                Value::String(format!("{} w {:.2} s (cues.json)", z.nazwa, z.chwila)),
            );
        }
    } else {
        zrodla.insert("koniec".to_owned(), Value::String("--koniec".to_owned()));
    }
    if let Some(k) = kul
        && !(0.0 < k && k < dlugosc)
    {
        return Err(BladSkryptu::SystemExit(format!(
            "kulminacja {} s poza filmem (0–{:.2} s)",
            edytor::py_float_str(k),
            dlugosc
        )));
    }
    if let Some(k) = kon
        && (k >= dlugosc || kul.is_some_and(|ku| k <= ku))
    {
        return Err(BladSkryptu::SystemExit(format!(
            "koniec {} s musi być po kulminacji i przed końcem filmu ({:.2} s)",
            edytor::py_float_str(k),
            dlugosc
        )));
    }
    let trafienia = if p_f64(pola, "tempo").is_none() {
        chwile_do_tempa(zd)
    } else {
        Vec::new()
    };
    zrodla
        .entry("kulminacja".to_owned())
        .or_insert_with(|| Value::String("przepis (ok. 42% filmu, na początku taktu)".to_owned()));
    zrodla
        .entry("koniec".to_owned())
        .or_insert_with(|| Value::String("przepis (końcowy akord ok. 1–2 s przed końcem)".to_owned()));
    Ok(PlanMuzyki {
        przepis,
        opcje,
        wzor,
        styl,
        dlugosc: edytor::zaokraglij(dlugosc, 4),
        kulminacja: kul,
        koniec: kon,
        tempo: p_f64(pola, "tempo"),
        trafienia,
        zrodla,
    })
}

fn dlugosc_filmu(path: &Path) -> Result<f64, BladSkryptu> {
    let sciezka = edytor::tekst_sciezki(path);
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
            sciezka.as_str(),
        ])
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new("ffprobe"))))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let tekst = system::py_strip(&stdout);
    match tekst.parse::<f64>() {
        Ok(v) => Ok(v),
        Err(_) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let opis: String = system::py_strip(&stderr).chars().take(200).collect();
            Err(BladSkryptu::SystemExit(format!(
                "nie umiem odczytać długości {}: {}",
                edytor::tekst_sciezki(path),
                opis
            )))
        }
    }
}

fn ma_dzwiek(path: &Path) -> Result<bool, BladSkryptu> {
    let sciezka = edytor::tekst_sciezki(path);
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "a",
            "-show_entries",
            "stream=index",
            "-of",
            "csv=p=0",
            sciezka.as_str(),
        ])
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new("ffprobe"))))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    Ok(!system::py_strip(&stdout).is_empty())
}

fn glosnosc_pliku(path: &Path) -> Result<Map<String, Value>, BladSkryptu> {
    let sciezka = edytor::tekst_sciezki(path);
    let out = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-nostats",
            "-i",
            sciezka.as_str(),
            "-map",
            "0:a:0",
            "-af",
            "ebur128=peak=true",
            "-f",
            "null",
            "-",
        ])
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new("ffmpeg"))))?;
    let log = String::from_utf8_lossy(&out.stderr);
    let s = log.rsplit_once("Summary:").map(|(_, x)| x).unwrap_or(&log);
    let re_i = Regex::new(r"I:\s+(-?[\d.]+) LUFS").expect("wzorzec LUFS");
    let re_p = Regex::new(r"Peak:\s+(-?[\d.]+|-inf) dBFS").expect("wzorzec Peak");
    let lufs = re_i
        .captures(s)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse::<f64>().ok())
        .map_or(Value::Null, f64_value);
    let szczyt = re_p
        .captures(s)
        .and_then(|c| c.get(1))
        .and_then(|m| {
            let t = m.as_str();
            if t == "-inf" { None } else { t.parse::<f64>().ok() }
        })
        .map_or(Value::Null, f64_value);
    let mut m = Map::new();
    m.insert("lufs".to_owned(), lufs);
    m.insert("szczyt_dbtp".to_owned(), szczyt);
    Ok(m)
}

fn srednia_energii_db(env: &[f64], idx: &[usize]) -> Option<f64> {
    let mut suma = 0.0f64;
    let mut n = 0usize;
    for &i in idx {
        if i < env.len() {
            suma += 10f64.powf(env[i] / 10.0);
            n += 1;
        }
    }
    if n == 0 || suma <= 0.0 {
        return None;
    }
    Some(edytor::zaokraglij(10.0 * (suma / n as f64).log10(), 1))
}

fn proporcje_lektora(glos: &[f64], muzyka: &[f64], segmenty: &[(f64, f64)]) -> Value {
    let mut mowa = std::collections::BTreeSet::new();
    for &(a, b) in segmenty {
        let od = edytor::zaokraglij_do_int(a / MOWA_KROK);
        let do_ = edytor::zaokraglij_do_int(b / MOWA_KROK);
        for i in od..do_ {
            if i >= 0 {
                mowa.insert(i as usize);
            }
        }
    }
    let w_mowie: Vec<usize> = mowa.iter().copied().collect();
    let pauzy: Vec<usize> = (0..muzyka.len()).filter(|i| !mowa.contains(i)).collect();
    let g = srednia_energii_db(glos, &w_mowie);
    let mm = srednia_energii_db(muzyka, &w_mowie);
    let mp = srednia_energii_db(muzyka, &pauzy);
    let pod = match (g, mm) {
        (Some(g), Some(mm)) => Some(edytor::zaokraglij(mm - g, 1)),
        _ => None,
    };
    let w_pauzach = match (g, mp) {
        (Some(g), Some(mp)) => Some(edytor::zaokraglij(mp - g, 1)),
        _ => None,
    };
    let mut uwagi: Vec<Value> = Vec::new();
    if let Some(p) = pod {
        if p > POD_GLOSEM_ZAKRES.1 {
            uwagi.push(Value::String(format!(
                "muzyka pod głosem {:+.1} dB względem lektora (głośniej niż {}): głos ginie",
                p,
                edytor::py_g(POD_GLOSEM_ZAKRES.1)
            )));
        }
        if p < POD_GLOSEM_ZAKRES.0 {
            uwagi.push(Value::String(format!(
                "muzyka pod głosem {:+.1} dB względem lektora (ciszej niż {}): prawie jej nie słychać",
                p,
                edytor::py_g(POD_GLOSEM_ZAKRES.0)
            )));
        }
    }
    let mut m = Map::new();
    m.insert(
        "mowa_s".to_owned(),
        f64_value(edytor::zaokraglij(w_mowie.len() as f64 * MOWA_KROK, 2)),
    );
    m.insert("odcinki".to_owned(), Value::from(segmenty.len() as i64));
    m.insert("muzyka_pod_glosem_db".to_owned(), pod.map_or(Value::Null, f64_value));
    m.insert(
        "muzyka_w_pauzach_db".to_owned(),
        w_pauzach.map_or(Value::Null, f64_value),
    );
    m.insert("uwagi".to_owned(), Value::Array(uwagi));
    Value::Object(m)
}

fn ocena(res: &Map<String, Value>, lufs: f64, sluch: Option<&Value>) -> (Map<String, Value>, bool) {
    let mut uwagi: Vec<String> = Vec::new();
    if let Some(Value::Array(w)) = res.get("warnings") {
        for x in w {
            if let Value::String(s) = x
                && !s.starts_with("LUFS ")
            {
                uwagi.push(uwaga_pl(s));
            }
        }
    }
    let res_lufs = res.get("lufs").cloned().unwrap_or(Value::Null);
    if let Some(rl) = res_lufs.as_f64()
        && (rl - lufs).abs() > 0.6
    {
        uwagi.push(format!(
            "głośność {} LUFS zamiast {}",
            fjson::tekst_pythona(&res_lufs),
            edytor::py_g(lufs)
        ));
    }
    let ma_bledy = uwagi.iter().any(|u| {
        u.starts_with("długość")
            || u.starts_with("w dźwięku")
            || u.starts_with("szczyt")
            || u.starts_with("głośność")
            || u.contains("próbek przesterowanych")
    });
    let sluch_ok = match sluch {
        Some(s) => s.get("ok").and_then(Value::as_bool).unwrap_or(false),
        None => true,
    };
    if let Some(s) = sluch
        && let Some(Value::Array(b)) = s.get("bledy")
    {
        for x in b {
            if let Value::String(t) = x {
                uwagi.push(format!("efekty: {t}"));
            }
        }
    }
    let ok = !ma_bledy && sluch_ok;
    let mut m = Map::new();
    m.insert("lufs".to_owned(), res_lufs);
    m.insert(
        "szczyt_dbtp".to_owned(),
        res.get("true_peak").cloned().unwrap_or(Value::Null),
    );
    m.insert(
        "pasma_proc".to_owned(),
        res.get("bands").cloned().unwrap_or(Value::Null),
    );
    m.insert(
        "korelacja_lp".to_owned(),
        res.get("stereo_corr").cloned().unwrap_or(Value::Null),
    );
    m.insert(
        "najdluzsza_cisza_s".to_owned(),
        res.get("longest_gap").cloned().unwrap_or(Value::Null),
    );
    m.insert("slyszalnosc".to_owned(), sluch.cloned().unwrap_or(Value::Null));
    m.insert(
        "uwagi".to_owned(),
        Value::Array(uwagi.into_iter().map(Value::String).collect()),
    );
    m.insert("ok".to_owned(), Value::Bool(ok));
    (m, ok)
}

fn ze_sufiksem(p: &Path, sufiks: &str) -> PathBuf {
    let rdzen = edytor::rdzen_sciezki(p);
    edytor::z_nazwa(p, &format!("{rdzen}{sufiks}"))
}

fn przygotuj_mgaudio() -> Result<PathBuf, BladSkryptu> {
    let venv_py = narzedzia::venv_python(narzedzia::MGAUDIO_VENV.as_path());
    let mgdir = narzedzia::MGSTYLES.join("lib/audio/mgaudio");
    if !venv_py.exists() || !mgdir.is_dir() {
        return Err(BladSkryptu::SystemExit(
            "brak mgaudio: jarvo skrypt narzedzia instaluj mgaudio \
             (raz, pakiety ok. 390 MB i sample 56 MB)"
                .to_owned(),
        ));
    }
    if std::env::var_os("JARVO_MUZYKA_VENV").is_some_and(|v| !v.is_empty()) {
        return Err(BladSkryptu::SystemExit(format!(
            "Python {} nie widzi pakietów mgaudio: jarvo skrypt narzedzia instaluj mgaudio",
            edytor::tekst_sciezki(&venv_py)
        )));
    }
    if !narzedzia::indeks_sampli_zgodny(None)? {
        narzedzia::napraw_indeks_sampli(None)?;
    }
    Ok(venv_py)
}

fn uruchom_most(venv_py: &Path, zad: &Value, tmp: &KatalogTymczasowyGuard) -> Result<Option<Value>, BladSkryptu> {
    let zad_path = tmp.sciezka.join("zad.json");
    let wynik_path = tmp.sciezka.join("wynik.json");
    fs::write(&zad_path, fjson::dumps(zad, false, false, None).as_bytes())
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, &zad_path)))?;
    let mut cmd = Command::new(venv_py);
    cmd.arg("-c")
        .arg(MOST)
        .arg(edytor::tekst_sciezki(&zad_path))
        .arg(edytor::tekst_sciezki(&wynik_path))
        .env("JARVO_MUZYKA_VENV", "1");
    let mgpath = edytor::tekst_sciezki(&narzedzia::MGSTYLES.join("lib/audio"));
    let nowy_pythonpath = match std::env::var_os("PYTHONPATH") {
        Some(stary) if !stary.is_empty() => {
            let sep = if cfg!(windows) { ";" } else { ":" };
            format!("{mgpath}{sep}{}", stary.to_string_lossy())
        }
        _ => mgpath,
    };
    cmd.env("PYTHONPATH", nowy_pythonpath);
    let out = cmd.output().map_err(|e| BladSkryptu::from(Blad::systemu(e, venv_py)))?;
    if wynik_path.is_file() {
        let tekst = czytaj_tekst(&wynik_path, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)?;
        let v = parsuj_json(&tekst).map_err(BladSkryptu::from)?;
        if let Some(msg) = v.get("systemexit").and_then(Value::as_str) {
            return Err(BladSkryptu::SystemExit(msg.to_owned()));
        }
        return Ok(Some(v));
    }
    if out.status.success() {
        return Ok(None);
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    if let Some(linia) = stderr
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty() && !l.starts_with(|c: char| c.is_whitespace()))
        && let Some((typ, tekst)) = linia.split_once(':')
    {
        return Err(traceback(typ.trim(), tekst.trim_start().to_owned()));
    }
    Err(traceback(
        "RuntimeError",
        String::from_utf8_lossy(&out.stderr)
            .trim()
            .chars()
            .take(300)
            .collect::<String>(),
    ))
}

fn cmd_przepisy() -> Result<i32, BladSkryptu> {
    println!("Przepisy (mgaudio, MIT): tempo domyślne (zakres) · tonacja · brzmienie → do czego");
    for (n, opis, tempo, ton, do_) in PRZEPISY {
        println!("  {n:<12} {tempo:<14} {ton:<12} {opis}");
        println!("  {:<12} → {do_}", "");
    }
    println!(
        "\nStyle ze skilla style-motion (--styl): przepis i opcje jak we wzorze mg-styles-15; alternatywa przez --przepis"
    );
    for (st, wzor, prz, alt) in STYLE {
        let alt = alt.unwrap_or("–");
        println!("  {st:<14} {prz:<12} alternatywa {alt:<12} wzór {wzor}");
    }
    println!(
        "\nOpcje przepisu: --opcje '{{\"flavor\": \"glass\"}}'; wspólne: --tempo, --tonacja (A, F#, Bb), \
         --tryb (major, minor, dorian, phrygian…), --kulminacja, --koniec."
    );
    Ok(0)
}

fn cmd_efekty() -> Result<i32, BladSkryptu> {
    println!("Wpisy jak dla sound.mjs ({{\"sfx\": …, \"t\": początek}}) → odpowiednik mgaudio:");
    let nazwy = [
        "pop", "tick", "thump", "crack", "whoosh", "whip", "riser", "scratch", "sparkle", "drip", "boing", "splash",
        "click", "step", "fall", "chime", "chirp", "burner", "buzz",
    ];
    for n in nazwy {
        let (fn_, op, dl, sync) = sound_mjs(n).expect("efekty");
        let opcje = op
            .as_object()
            .map(|m| {
                m.iter()
                    .map(|(k, v)| format!("{k}={}", fjson::repr_wartosci(v)))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        let kiedy = if sync == 0.5 {
            "przelot w połowie"
        } else if sync == 1.0 {
            "koniec = uderzenie"
        } else {
            "atak od razu"
        };
        let r = rola(n).unwrap_or("pojawienie");
        println!("  {n:<8} → {fn_}({opcje})  [{} s, {kiedy}, rola {r}]", edytor::py_g(dl));
    }
    println!(
        "\nWłasne mgaudio ({{\"mg\": nazwa, \"t\": chwila synchronizacji, \"opcje\": {{…}}, \"vol\", \"pan\", \"pitch\"}}):"
    );
    for (rodzina, lista) in MG_RODZINY {
        println!("  {rodzina}: {lista}");
    }
    println!("\nTonalne (chime, sparkle, blip) grają w tonacji akordu z tej chwili. Najwyżej 3 efekty na klatkę.");
    Ok(0)
}

fn cmd_zrob(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let obraz = p_str(pola, "obraz")
        .filter(|s| !s.is_empty())
        .map(|s| edytor::resolve_sciezki(Path::new(s)));
    let o = p_str(pola, "o").ok_or_else(|| traceback("KeyError", "'o'"))?;
    let wynik = edytor::resolve_sciezki(Path::new(o));
    if obraz.is_some() && edytor::sufiks_sciezki(&wynik).to_lowercase() != ".mp4" {
        return Err(BladSkryptu::SystemExit(
            "z obrazem wynik to .mp4 (dźwięk zastępuje ścieżkę filmu)".to_owned(),
        ));
    }
    if obraz.is_none() && edytor::sufiks_sciezki(&wynik).to_lowercase() != ".wav" {
        return Err(BladSkryptu::SystemExit(
            "bez obrazu wynik to .wav (albo podaj obraz.mp4)".to_owned(),
        ));
    }
    let lektor = p_str(pola, "lektor")
        .filter(|s| !s.is_empty())
        .map(|s| edytor::resolve_sciezki(Path::new(s)));
    if let Some(l) = &lektor
        && !l.is_file()
    {
        return Err(BladSkryptu::SystemExit(format!(
            "brak pliku lektora: {}",
            edytor::tekst_sciezki(l)
        )));
    }
    let lektor_od = p_f64(pola, "lektor_od").unwrap_or(0.0);
    let mut dlugosc = p_f64(pola, "dlugosc").filter(|v| *v != 0.0);
    if dlugosc.is_none()
        && let Some(o) = &obraz
    {
        let d = dlugosc_filmu(o)?;
        if d != 0.0 {
            dlugosc = Some(d);
        }
    }
    if dlugosc.is_none()
        && let Some(l) = &lektor
    {
        let d = edytor::zaokraglij(lektor_od + dlugosc_filmu(l)?, 3);
        if d != 0.0 {
            dlugosc = Some(d);
        }
    }
    let dlugosc = match dlugosc {
        Some(d) if d != 0.0 => d,
        _ => {
            return Err(BladSkryptu::SystemExit(
                "podaj --dlugosc S, obraz.mp4 albo --lektor".to_owned(),
            ));
        }
    };
    let zd: Vec<ZdarzenieM> = if p_bool(pola, "bez_efektow") {
        Vec::new()
    } else {
        let cues_path = p_str(pola, "cues").filter(|s| !s.is_empty()).map(PathBuf::from);
        let mut out = Vec::new();
        if let Some(p) = cues_path {
            let tekst = czytaj_tekst(&p, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)?;
            let dane = parsuj_json(&tekst).map_err(BladSkryptu::from)?;
            let lista = match dane {
                Value::Object(m) => m
                    .get("cues")
                    .filter(|v| fjson::prawdziwa(v))
                    .or_else(|| m.get("dzwiek").filter(|v| fjson::prawdziwa(v)))
                    .cloned()
                    .unwrap_or_else(|| json!([])),
                inne => inne,
            };
            let Value::Array(arr) = lista else {
                return Err(BladSkryptu::SystemExit(format!(
                    "{}: oczekuję listy wpisów [{{\"sfx\": \"pop\", \"t\": 0.94}}, …]",
                    edytor::tekst_sciezki(&p)
                )));
            };
            for (i, c) in arr.iter().enumerate() {
                let Some(obj) = c.as_object() else {
                    return Err(BladSkryptu::SystemExit(format!(
                        "{}: wpis {i} bez liczby `t`",
                        edytor::tekst_sciezki(&p)
                    )));
                };
                let t_ok = obj
                    .get("t")
                    .is_some_and(|v| matches!(v, Value::Number(_) | Value::Bool(_)));
                if !t_ok {
                    return Err(BladSkryptu::SystemExit(format!(
                        "{}: wpis {i} bez liczby `t`",
                        edytor::tekst_sciezki(&p)
                    )));
                }
                out.push(zdarzenie(obj)?);
            }
        }
        out
    };
    let mut plan = plan_muzyki(pola, dlugosc, &zd)?;
    let venv_py = przygotuj_mgaudio()?;
    let mut kw = plan.opcje.clone();
    if let Some(wzor) = plan.wzor.clone() {
        let Some((przepis_wzoru, opcje_wzoru)) = wzor_styles(&wzor) else {
            return Err(traceback("KeyError", system::repr_napisu(&wzor)));
        };
        if przepis_wzoru != plan.przepis.as_str() {
            println!(
                "! wzór {wzor} ma teraz przepis {przepis_wzoru} (u nas {}): biorę {przepis_wzoru}",
                plan.przepis
            );
            plan.przepis = przepis_wzoru.to_owned();
        }
        let mut nowe = opcje_wzoru;
        for (k, v) in kw {
            nowe.insert(k, v);
        }
        kw = nowe;
    }
    kw.insert("duration".to_owned(), f64_value(plan.dlugosc));
    if let Some(v) = plan.kulminacja {
        kw.insert("drop".to_owned(), f64_value(v));
    }
    if let Some(v) = plan.koniec {
        kw.insert("outro".to_owned(), f64_value(v));
    }
    if let Some(v) = plan.tempo {
        kw.insert("bpm".to_owned(), f64_value(v));
    }
    if let Some(t) = p_str(pola, "tonacja").filter(|s| !s.is_empty()) {
        kw.insert("key".to_owned(), Value::String(t.to_owned()));
    }
    if let Some(t) = p_str(pola, "tryb").filter(|s| !s.is_empty()) {
        kw.insert("mode".to_owned(), Value::String(t.to_owned()));
    }
    if plan.trafienia.len() >= 2 {
        kw.insert(
            "hits".to_owned(),
            Value::Array(plan.trafienia.iter().map(|t| f64_value(*t)).collect()),
        );
    }
    let lufs = p_f64(pola, "lufs").unwrap_or(-14.0);
    let wav = if obraz.is_some() {
        ze_sufiksem(&wynik, ".muzyka.wav")
    } else {
        wynik.clone()
    };
    if let Some(parent) = wav.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| BladSkryptu::from(Blad::systemu(e, parent)))?;
    }
    let tmp = KatalogTymczasowyGuard::nowy("jarvo-muzyka-")?;
    let mut zad = Map::new();
    zad.insert("tryb".to_owned(), Value::String("zrob".to_owned()));
    zad.insert(
        "mgstyles".to_owned(),
        Value::String(edytor::tekst_sciezki(&narzedzia::MGSTYLES)),
    );
    zad.insert("przepis".to_owned(), Value::String(plan.przepis.clone()));
    zad.insert("kw".to_owned(), Value::Object(kw.clone()));
    zad.insert(
        "zd".to_owned(),
        Value::Array(zd.iter().map(ZdarzenieM::jako_json).collect()),
    );
    zad.insert(
        "lektor".to_owned(),
        match &lektor {
            Some(l) => json!({"plik": edytor::tekst_sciezki(l), "od": f64_value(lektor_od)}),
            None => Value::Null,
        },
    );
    zad.insert("obraz".to_owned(), Value::Bool(obraz.is_some()));
    zad.insert("wynik".to_owned(), Value::String(edytor::tekst_sciezki(&wynik)));
    zad.insert("wav".to_owned(), Value::String(edytor::tekst_sciezki(&wav)));
    zad.insert("lufs".to_owned(), f64_value(lufs));
    zad.insert("dlugosc".to_owned(), f64_value(plan.dlugosc));
    zad.insert(
        "trafienia".to_owned(),
        Value::Array(plan.trafienia.iter().map(|t| f64_value(*t)).collect()),
    );
    let odp = uruchom_most(&venv_py, &Value::Object(zad), &tmp)?
        .ok_or_else(|| traceback("RuntimeError", "most mgaudio nie zwrócił wyniku"))?;
    let fs = odp.get("fs").and_then(Value::as_object).cloned().unwrap_or_default();
    let res = odp.get("res").and_then(Value::as_object).cloned().unwrap_or_default();
    let umieszczone = odp.get("umieszczone").cloned().unwrap_or_else(|| json!([]));
    let sciezki = odp.get("sciezki").cloned().unwrap_or_else(|| json!({}));
    let sluch_raw = odp.get("slyszalnosc").filter(|v| fjson::prawdziwa(v));
    let sluch_json = match &sluch_raw {
        Some(s) => {
            let tlo: Vec<f64> = s
                .get("tlo")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_f64).collect())
                .unwrap_or_default();
            let mut zdarzenia = Vec::new();
            if let Some(Value::Array(arr)) = s.get("zdarzenia") {
                for z in arr {
                    let nazwa = z.get("nazwa").and_then(Value::as_str).map(str::to_owned);
                    let start = z.get("start").and_then(Value::as_f64).unwrap_or(0.0);
                    let env: Vec<f64> = z
                        .get("env")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(Value::as_f64).collect())
                        .unwrap_or_default();
                    let glosnosc = z.get("glosnosc").and_then(Value::as_f64);
                    let rola: Vec<String> = z
                        .get("rola")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                        .unwrap_or_default();
                    zdarzenia.push(projekt::Zdarzenie {
                        id: None,
                        nazwa,
                        start,
                        env,
                        glosnosc,
                        rola,
                        src: None,
                    });
                }
            }
            Some(projekt::ocena_slyszalnosci_json(&zdarzenia, &tlo, plan.dlugosc))
        }
        None => None,
    };
    let (mut kontrola, ok) = ocena(&res, lufs, sluch_json.as_ref());
    if let Some(Value::Array(u)) = kontrola.get_mut("uwagi") {
        for w in tlok(&zd) {
            u.push(Value::String(w));
        }
    }
    let lektor_info = odp.get("lektor_info").filter(|v| fjson::prawdziwa(v));
    if let Some(info) = lektor_info {
        let segmenty: Vec<(f64, f64)> = info
            .get("segmenty")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|p| {
                        let arr = p.as_array()?;
                        Some((arr.first()?.as_f64()?, arr.get(1)?.as_f64()?))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let env = odp.get("lektor_env");
        let glos: Vec<f64> = env
            .and_then(|e| e.get("glos"))
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_f64).collect())
            .unwrap_or_default();
        let muzyka: Vec<f64> = env
            .and_then(|e| e.get("muzyka"))
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_f64).collect())
            .unwrap_or_default();
        let lektor_kontrola = proporcje_lektora(&glos, &muzyka, &segmenty);
        if let Some(Value::Array(u)) = kontrola.get_mut("uwagi")
            && let Some(Value::Array(lu)) = lektor_kontrola.get("uwagi")
        {
            u.extend(lu.iter().cloned());
        }
        kontrola.insert("lektor".to_owned(), lektor_kontrola);
    }
    if let Some(o) = &obraz {
        if lektor.is_none()
            && ma_dzwiek(o)?
            && let Some(Value::Array(u)) = kontrola.get_mut("uwagi")
        {
            u.push(Value::String(
                "obraz miał własny dźwięk i został zastąpiony; lektora daj przez --lektor".to_owned(),
            ));
        }
        let s_obraz = edytor::tekst_sciezki(o);
        let s_wav = edytor::tekst_sciezki(&wav);
        let s_wynik = edytor::tekst_sciezki(&wynik);
        let mut cmd = Command::new("ffmpeg");
        cmd.args([
            "-v",
            "error",
            "-y",
            "-i",
            s_obraz.as_str(),
            "-i",
            s_wav.as_str(),
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-c:v",
            "copy",
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            "-shortest",
            "-movflags",
            "+faststart",
            s_wynik.as_str(),
        ]);
        let status = cmd
            .status()
            .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new("ffmpeg"))))?;
        if !status.success() {
            return Err(traceback(
                "subprocess.CalledProcessError",
                format!(
                    "Command '['ffmpeg', ...]' returned non-zero exit status {}.",
                    status.code().unwrap_or(1)
                ),
            ));
        }
        let mp4 = glosnosc_pliku(&wynik)?;
        if let Some(v) = mp4.get("szczyt_dbtp").and_then(Value::as_f64)
            && v > -1.0
            && let Some(Value::Array(u)) = kontrola.get_mut("uwagi")
        {
            u.push(Value::String(format!(
                "MP4: szczyt {} dBTP po AAC (jarvo skrypt montaz glosnosc --lufs {})",
                fjson::tekst_pythona(mp4.get("szczyt_dbtp").unwrap_or(&Value::Null)),
                edytor::py_g(lufs)
            )));
        }
        if let Some(v) = mp4.get("lufs").and_then(Value::as_f64)
            && (v - lufs).abs() > 1.0
            && let Some(Value::Array(u)) = kontrola.get_mut("uwagi")
        {
            u.push(Value::String(format!(
                "MP4: {} LUFS zamiast {}",
                fjson::tekst_pythona(mp4.get("lufs").unwrap_or(&Value::Null)),
                edytor::py_g(lufs)
            )));
        }
        kontrola.insert("mp4".to_owned(), Value::Object(mp4));
    }
    let siatka_surowa = odp
        .get("siatka_surowa")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut siatka_lista = Vec::with_capacity(siatka_surowa.len());
    let mut na_siatce = 0usize;
    for row in &siatka_surowa {
        let arr = row.as_array();
        let t = arr.and_then(|a| a.first()).cloned().unwrap_or(Value::Null);
        let g = arr.and_then(|a| a.get(1)).cloned().unwrap_or(Value::Null);
        let e = arr.and_then(|a| a.get(2)).cloned().unwrap_or(Value::Null);
        if e.as_f64().is_some_and(|x| x.abs() <= KLATKA + 1e-6) {
            na_siatce += 1;
        }
        let mut m = Map::new();
        m.insert("t".to_owned(), t);
        m.insert("na_siatce".to_owned(), g);
        m.insert("blad".to_owned(), e);
        siatka_lista.push(Value::Object(m));
    }
    let takty = odp.get("bars").cloned().unwrap_or_else(|| json!([]));
    let opcje_wynik: Map<String, Value> = kw
        .iter()
        .filter(|(k, _)| !matches!(k.as_str(), "duration" | "hits" | "drop" | "outro" | "bpm"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let mut sekcje = Map::new();
    sekcje.insert("wstep".to_owned(), f64_value(0.0));
    sekcje.insert("narastanie".to_owned(), fs.get("build").cloned().unwrap_or(Value::Null));
    sekcje.insert("kulminacja".to_owned(), fs.get("drop").cloned().unwrap_or(Value::Null));
    sekcje.insert("koniec".to_owned(), fs.get("outro").cloned().unwrap_or(Value::Null));
    let mut siatka_obj = Map::new();
    siatka_obj.insert("zdarzenia".to_owned(), Value::from(siatka_lista.len() as i64));
    siatka_obj.insert("w_klatce".to_owned(), Value::from(na_siatce as i64));
    siatka_obj.insert(
        "najwiekszy_blad_s".to_owned(),
        fs.get("hit_fit_err").cloned().unwrap_or(Value::Null),
    );
    siatka_obj.insert("lista".to_owned(), Value::Array(siatka_lista));
    let mut wynik_json = Map::new();
    wynik_json.insert("przepis".to_owned(), Value::String(plan.przepis.clone()));
    wynik_json.insert("opcje".to_owned(), Value::Object(opcje_wynik));
    wynik_json.insert("styl".to_owned(), plan.styl.clone().map_or(Value::Null, Value::String));
    wynik_json.insert("wzor".to_owned(), plan.wzor.clone().map_or(Value::Null, Value::String));
    wynik_json.insert("dlugosc".to_owned(), f64_value(plan.dlugosc));
    wynik_json.insert("tempo".to_owned(), fs.get("bpm").cloned().unwrap_or(Value::Null));
    wynik_json.insert("takt_s".to_owned(), fs.get("bar").cloned().unwrap_or(Value::Null));
    wynik_json.insert("bit_s".to_owned(), fs.get("beat").cloned().unwrap_or(Value::Null));
    wynik_json.insert("tonacja".to_owned(), fs.get("key").cloned().unwrap_or(Value::Null));
    wynik_json.insert("sekcje".to_owned(), Value::Object(sekcje));
    wynik_json.insert("skad".to_owned(), Value::Object(plan.zrodla.clone()));
    wynik_json.insert(
        "akordy".to_owned(),
        fs.get("chords").cloned().unwrap_or_else(|| json!([])),
    );
    wynik_json.insert(
        "akord_koncowy".to_owned(),
        fs.get("final").cloned().unwrap_or(Value::Null),
    );
    wynik_json.insert("takty".to_owned(), takty);
    wynik_json.insert("siatka".to_owned(), Value::Object(siatka_obj));
    wynik_json.insert("efekty".to_owned(), umieszczone);
    wynik_json.insert("kontrola".to_owned(), Value::Object(kontrola));
    if let Some(info) = lektor_info {
        let mut lm = Map::new();
        lm.insert(
            "plik".to_owned(),
            Value::String(edytor::as_posix(lektor.as_deref().unwrap_or(Path::new("")))),
        );
        lm.insert("od".to_owned(), f64_value(lektor_od));
        lm.insert("mowa_s".to_owned(), info.get("mowa_s").cloned().unwrap_or(Value::Null));
        lm.insert(
            "odcinki".to_owned(),
            info.get("segmenty").cloned().unwrap_or_else(|| json!([])),
        );
        lm.insert("glos_nad_muzyka_db".to_owned(), f64_value(GLOS_NAD_MUZYKA));
        lm.insert("sciszenie_db".to_owned(), f64_value(SCISZENIE_POD_GLOSEM));
        lm.insert("efekty_pod_glosem_db".to_owned(), f64_value(EFEKTY_POD_GLOSEM));
        wynik_json.insert("lektor".to_owned(), Value::Object(lm));
    }
    let mut pliki = Map::new();
    pliki.insert("wav".to_owned(), Value::String(edytor::as_posix(&wav)));
    if obraz.is_some() {
        pliki.insert("mp4".to_owned(), Value::String(edytor::as_posix(&wynik)));
    }
    wynik_json.insert("pliki".to_owned(), Value::Object(pliki));
    wynik_json.insert("sciezki".to_owned(), sciezki);
    let plan_json = match p_str(pola, "json").filter(|s| !s.is_empty()) {
        Some(j) => edytor::resolve_sciezki(Path::new(j)),
        None => ze_sufiksem(&wynik, ".muzyka.json"),
    };
    let tresc = fjson::dumps(&Value::Object(wynik_json.clone()), false, false, Some(1));
    fs::write(&plan_json, tresc.as_bytes()).map_err(|e| BladSkryptu::from(Blad::systemu(e, &plan_json)))?;
    wypisz_muzyke(&wynik_json, &plan_json);
    Ok(if ok { 0 } else { 1 })
}

fn wypisz_muzyke(p: &Map<String, Value>, plan_json: &Path) {
    let s = p.get("sekcje").and_then(Value::as_object);
    let przepis = p.get("przepis").and_then(Value::as_str).unwrap_or("");
    let styl = p.get("styl").and_then(Value::as_str);
    let wzor = p.get("wzor").and_then(Value::as_str);
    let dod = if styl.is_some() {
        format!(" (styl {}, wzór {})", styl.unwrap_or(""), wzor.unwrap_or("None"))
    } else {
        String::new()
    };
    println!(
        "Muzyka: {przepis}{dod} · {} BPM · {} · {} s",
        edytor::py_g(p.get("tempo").and_then(Value::as_f64).unwrap_or(0.0)),
        fjson::tekst_pythona(p.get("tonacja").unwrap_or(&Value::Null)),
        edytor::py_g(p.get("dlugosc").and_then(Value::as_f64).unwrap_or(0.0))
    );
    let fnum = |k: &str| -> String {
        s.and_then(|m| m.get(k))
            .and_then(Value::as_f64)
            .map(|x| format!("{x:.2}"))
            .unwrap_or_else(|| "None".to_owned())
    };
    let mut linia = format!(
        "  forma: wstęp 0 → narastanie {} → kulminacja {} → koniec {} s",
        fnum("narastanie"),
        fnum("kulminacja"),
        fnum("koniec")
    );
    if let Some(Value::Object(skad)) = p.get("skad") {
        for (k, v) in skad {
            linia.push_str(&format!("\n  {k}: {}", fjson::tekst_pythona(v)));
        }
    }
    println!("{linia}");
    let akordy = p
        .get("akordy")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(fjson::tekst_pythona).collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    let takty = p
        .get("takty")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .take(6)
                .filter_map(Value::as_f64)
                .map(|t| format!("{t:.2}"))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    let takt_s = format!("{:.3}", p.get("takt_s").and_then(Value::as_f64).unwrap_or(0.0));
    println!(
        "  akordy: {akordy} → {}; takty co {takt_s} s, pierwsze: {takty}",
        fjson::tekst_pythona(p.get("akord_koncowy").unwrap_or(&Value::Null))
    );
    if let Some(sg) = p.get("siatka").and_then(Value::as_object) {
        let zdarzenia = sg.get("zdarzenia").and_then(Value::as_i64).unwrap_or(0);
        if zdarzenia != 0 {
            let blad = sg.get("najwiekszy_blad_s").and_then(Value::as_f64);
            let dod = match blad {
                Some(b) => format!(" (największy błąd {:.0} ms)", b * 1000.0),
                None => String::new(),
            };
            println!(
                "  zdarzenia z cues.json w klatce siatki ósemek: {} z {zdarzenia}{dod}",
                sg.get("w_klatce").and_then(Value::as_i64).unwrap_or(0)
            );
        }
    }
    let k = p.get("kontrola").and_then(Value::as_object);
    if let Some(k) = k {
        if let Some(sl) = k.get("slyszalnosc").filter(|v| fjson::prawdziwa(v)) {
            let ile = sl.get("ile").and_then(Value::as_object);
            let ile_val = |n: &str| ile.and_then(|m| m.get(n)).and_then(Value::as_i64).unwrap_or(0);
            println!(
                "  efekty: {} · czysto {}, słychać {}, zagłuszone {}, bez dźwięku {}",
                p.get("efekty").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0),
                ile_val("czysto"),
                ile_val("slychac"),
                ile_val("zagluszony"),
                ile_val("brak")
            );
            if let Some(Value::Array(ef)) = sl.get("efekty") {
                let mut wiersze: Vec<&Value> = ef.iter().collect();
                wiersze.sort_by(|a, b| {
                    a.get("t")
                        .and_then(Value::as_f64)
                        .partial_cmp(&b.get("t").and_then(Value::as_f64))
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
                for w in wiersze {
                    let ocena = w.get("ocena").and_then(Value::as_str).unwrap_or("");
                    let znak = match ocena {
                        "czysto" => "✓",
                        "slychac" => "·",
                        "zagluszony" | "brak" => "✗",
                        _ => "",
                    };
                    let opis = match ocena {
                        "czysto" => "czysto",
                        "slychac" => "słychać",
                        "zagluszony" => "zagłuszony",
                        "brak" => "prawie bez dźwięku",
                        _ => "",
                    };
                    let t = w.get("t").and_then(Value::as_f64).unwrap_or(0.0);
                    let nazwa = w.get("nazwa").and_then(Value::as_str).unwrap_or("None");
                    let zapas = w.get("zapas_db").and_then(Value::as_f64).unwrap_or(0.0);
                    let porada = w
                        .get("porada")
                        .and_then(Value::as_str)
                        .map(|p| format!("  → {}", p.replace("głośniej: ", "głośniej: vol ")))
                        .unwrap_or_default();
                    println!("    {znak} {t:6.2} s  {nazwa:<14} {zapas:+5.1} dB nad tłem  {opis}{porada}");
                }
            }
        }
        if let Some(lk) = k.get("lektor").and_then(Value::as_object) {
            let mowa_s = lk.get("mowa_s").and_then(Value::as_f64).unwrap_or(0.0);
            println!(
                "  lektor: mowa {} s w {} odcinkach; muzyka pod głosem {} dB, w pauzach {} dB względem lektora",
                edytor::py_g(mowa_s),
                lk.get("odcinki").and_then(Value::as_i64).unwrap_or(0),
                fjson::tekst_pythona(lk.get("muzyka_pod_glosem_db").unwrap_or(&Value::Null)),
                fjson::tekst_pythona(lk.get("muzyka_w_pauzach_db").unwrap_or(&Value::Null))
            );
        }
        let mp4 = match k.get("mp4").and_then(Value::as_object) {
            Some(m) => format!(
                "; MP4 {} LUFS, {} dBTP",
                fjson::tekst_pythona(m.get("lufs").unwrap_or(&Value::Null)),
                fjson::tekst_pythona(m.get("szczyt_dbtp").unwrap_or(&Value::Null))
            ),
            None => String::new(),
        };
        println!(
            "  kontrola: {} LUFS, szczyt {} dBTP, korelacja L/P {}{mp4}",
            fjson::tekst_pythona(k.get("lufs").unwrap_or(&Value::Null)),
            fjson::tekst_pythona(k.get("szczyt_dbtp").unwrap_or(&Value::Null)),
            fjson::tekst_pythona(k.get("korelacja_lp").unwrap_or(&Value::Null))
        );
        if let Some(Value::Array(u)) = k.get("uwagi") {
            for x in u {
                println!("  ! {}", fjson::tekst_pythona(x));
            }
        }
    }
    if let Some(Value::Object(sc)) = p.get("sciezki").filter(|v| fjson::prawdziwa(v)) {
        let nazwy = sc.keys().cloned().collect::<Vec<_>>().join(", ");
        let pierwsza = sc.values().next().and_then(Value::as_str).unwrap_or("");
        let katalog = edytor::rodzic_sciezki(Path::new(pierwsza));
        println!(
            "  ścieżki do edytora: {nazwy} w {}/ (jarvo skrypt projekt z-kodu <film> --obraz <obraz> --z-muzyki {})",
            edytor::tekst_sciezki(&katalog),
            edytor::tekst_sciezki(plan_json)
        );
    }
    let ok = k.and_then(|m| m.get("ok")).and_then(Value::as_bool).unwrap_or(false);
    println!(
        "Wynik: {} · plan {}",
        if ok { "OK" } else { "DO POPRAWY" },
        edytor::tekst_sciezki(plan_json)
    );
    if let Some(Value::Object(pliki)) = p.get("pliki")
        && let Some(mp4) = pliki.get("mp4").and_then(Value::as_str)
    {
        println!("MEDIA:{mp4}");
    }
}

fn cmd_sprawdz(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let venv_py = przygotuj_mgaudio()?;
    let plik = p_str(pola, "plik").ok_or_else(|| traceback("KeyError", "'plik'"))?;
    let wav = edytor::resolve_sciezki(Path::new(plik));
    let lufs = p_f64(pola, "lufs").unwrap_or(-14.0);
    let tmp = KatalogTymczasowyGuard::nowy("jarvo-muzyka-")?;
    let mut zad = Map::new();
    zad.insert("tryb".to_owned(), Value::String("sprawdz".to_owned()));
    zad.insert(
        "mgstyles".to_owned(),
        Value::String(edytor::tekst_sciezki(&narzedzia::MGSTYLES)),
    );
    zad.insert("wav".to_owned(), Value::String(edytor::tekst_sciezki(&wav)));
    zad.insert("lufs".to_owned(), f64_value(lufs));
    let odp = uruchom_most(&venv_py, &Value::Object(zad), &tmp)?
        .ok_or_else(|| traceback("RuntimeError", "most mgaudio nie zwrócił wyniku"))?;
    let res = odp.get("res").and_then(Value::as_object).cloned().unwrap_or_default();
    let (k, ok) = ocena(&res, lufs, None);
    let czas = format!("{:.2}", res.get("duration").and_then(Value::as_f64).unwrap_or(0.0));
    println!(
        "{}: {czas} s, {} LUFS, szczyt {} dBTP, korelacja L/P {}, najdłuższa cisza {} s",
        edytor::nazwa_sciezki(&wav),
        fjson::tekst_pythona(k.get("lufs").unwrap_or(&Value::Null)),
        fjson::tekst_pythona(k.get("szczyt_dbtp").unwrap_or(&Value::Null)),
        fjson::tekst_pythona(k.get("korelacja_lp").unwrap_or(&Value::Null)),
        fjson::tekst_pythona(k.get("najdluzsza_cisza_s").unwrap_or(&Value::Null))
    );
    let pasma = k
        .get("pasma_proc")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .map(|(n, v)| format!("{n} {}", fjson::tekst_pythona(v)))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    println!("  pasma (% energii): {pasma}");
    if let Some(Value::Array(u)) = k.get("uwagi") {
        for x in u {
            println!("  ! {}", fjson::tekst_pythona(x));
        }
    }
    println!("Wynik: {}", if ok { "OK" } else { "DO POPRAWY" });
    Ok(if ok { 0 } else { 1 })
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(b) => return Err(b.into()),
    };
    let cmd = pola
        .get("cmd")
        .and_then(Value::as_str)
        .ok_or_else(|| traceback("KeyError", "'cmd'"))?
        .to_owned();
    match cmd.as_str() {
        "przepisy" => cmd_przepisy(),
        "efekty" => cmd_efekty(),
        "zrob" => cmd_zrob(&pola),
        "sprawdz" => cmd_sprawdz(&pola),
        _ => Err(traceback("KeyError", system::repr_napisu(&cmd))),
    }
}

pub(crate) fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
