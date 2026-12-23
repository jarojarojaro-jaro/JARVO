"""nagraj_jarvo.py KATALOG DAWKA [klucz…]: głos Jarva (własny głos z ElevenLabs „Jarvo Android”, wybór JARO 23.12, dawka 0.6: niższy o 10% + robot.py poklad:DAWKA) do KATALOG/<pl|en>/<klucz>.mp3.
Gra aktorska w [nawiasach]; bez nich tekst ma być słowo w słowo taki jak mowa.<klucz> w hq/web/src/37-poznajmy.js (pilnuje test).
Potrzeba ELEVENLABS_API_KEY w środowisku, ffmpeg oraz numpy, scipy, soundfile, pyworld."""
import sys,subprocess
from pathlib import Path
from graj import mow
B=Path(__file__).parent; ROB=Path("/var/tmp/glos")
K={"imie":("[friendly] Cześć, jestem Jarvo. [curious] A Ty, jak masz na imię?","[friendly] Hi, I'm Jarvo. [curious] And you, what's your name?"),
"zajecie":("[warmly] Miło mi! [curious] To powiedz, czym się zajmujesz?","[warmly] Nice to meet you! [curious] So tell me, what do you do?"),
"firma":("[curious] A masz swoją firmę? [relaxed] Jak nie, to też dobrze.","[curious] Do you have your own business? [relaxed] If not, that's fine too."),
"firma_nazwa":("[friendly] O, świetnie, [curious] a jak się nazywa?","[friendly] Oh, great, [curious] and what's it called?"),
"cel":("[curious] Dobra, i co jest teraz dla Ciebie najważniejsze?","[curious] All right, and what matters most to you right now?"),
"historia":("[warmly] A jak masz chwilę, opowiedz mi o sobie coś więcej, co tylko chcesz. [smiling] Możesz też pominąć, nie obrażę się.","[warmly] If you have a moment, tell me a bit more about you, anything you like. [smiling] Or skip it, no hard feelings."),
"pokaz_strona":("[friendly] Zbudujemy Ci stronę. [relaxed] Mówisz, jaka ma być, i już powstaje.","[friendly] We can build you a website. [relaxed] You tell us what it should be, and we make it."),
"pokaz_film":("[warmly] Z Twoich nagrań albo z samego pomysłu złożymy film.","[warmly] From your footage, or just an idea, we put together a video."),
"pokaz_research":("[curious] Przeczytamy źródła i zbierzemy to, co ważne, w jednej notatce z linkami.","[curious] We read the sources and gather what matters in one note, with links."),
"pokaz_komputer":("[confident] A gdy trzeba coś wyklikać, siadam do komputera i robię to za Ciebie.","[confident] And when something needs clicking, I sit down at the computer and do it for you."),
"mozg":("[relaxed] No dobrze, zostaje jeden drobiazg: mózg. [curious] Skąd go bierzemy?","[relaxed] All right, just one small thing left: a brain. [curious] Where do we get one?"),
"mozg_zapisane":("[relaxed] Zapisane, zostaje jeden drobiazg: mózg. [curious] Skąd go bierzemy?","[relaxed] Saved, just one small thing left: a brain. [curious] Where do we get one?"),
"mam_mozg":("[impressed] O, tak lepiej! [confident] Mam mózg, no to do roboty.","[impressed] Oh, much better! [confident] I've got a brain, let's get to work."),
"gotowe":("[confident] Zespół już siada do pracy.","[confident] The team is getting to work.")}
if __name__=="__main__":
    kat,u,tylko=Path(sys.argv[1]),sys.argv[2],set(sys.argv[3:]); ROB.mkdir(parents=True,exist_ok=True)
    for k,(pl,en) in K.items():
        if tylko and k not in tylko: continue
        for j,t in(("pl",pl),("en",en)):
            s=ROB/f"{k}-{j}.mp3"; mow(t,s,j,stab=.45); c=kat/j/f"{k}.mp3"; c.parent.mkdir(parents=True,exist_ok=True)
            r=s.with_suffix(".r.mp3"); subprocess.run(["ffmpeg","-v","error","-y","-i",s,"-af","rubberband=pitch=0.9:formant=shifted,silenceremove=start_periods=1:start_threshold=-45dB:stop_periods=-1:stop_duration=0.24:stop_threshold=-38dB:stop_silence=0.17","-b:a","160k",r],check=True); r.replace(s)
            subprocess.run([sys.executable,"-W","ignore",str(B/"robot.py"),str(s),str(c),f"poklad:{u}"],check=True)
            t2=c.with_suffix(".t.mp3"); subprocess.run(["ffmpeg","-v","error","-y","-i",c,"-af","silenceremove=start_periods=1:start_threshold=-46dB,apad=pad_dur=0.1","-ac","1","-ar","24000","-b:a","56k",t2],check=True); t2.replace(c); print(k,j,c.stat().st_size,flush=True)
