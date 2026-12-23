"""Jedna kwestia z ElevenLabs głosem Jarva; klucz tylko z ELEVENLABS_API_KEY."""
import json,os,sys,urllib.error,urllib.request
from pathlib import Path
def mow(tekst,cel,j="pl",stab=.35,seed=None,v="XxOuIVysTn2daWLSvd3p"):
    b={"text":tekst,"model_id":"eleven_v4","language_code":j,"voice_settings":{"stability":stab,"similarity_boost":.8}}
    if seed is not None: b["seed"]=seed
    r=urllib.request.Request(f"https://api.elevenlabs.io/v1/text-to-speech/{v}?output_format=mp3_44100_128",method="POST",headers={"xi-api-key":os.environ["ELEVENLABS_API_KEY"],"Content-Type":"application/json"},data=json.dumps(b).encode())
    try: Path(cel).write_bytes(urllib.request.urlopen(r,timeout=120).read())
    except urllib.error.HTTPError as e: sys.exit(f"HTTP {e.code} {e.read()[:300]}")
