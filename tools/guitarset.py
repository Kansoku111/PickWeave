"""Get only selected evaluation excerpts and annotations, not the 680 MB archive.
GuitarSet, Xi et al. (2018), CC BY 4.0, doi:10.5281/zenodo.3371780.
These test recordings are not used by train.py or packaged in the plug-in.
"""
import binascii
from pathlib import Path
import io
import json
import urllib.request
import zipfile
import zlib

out = Path('work/guitarset')
out.mkdir(parents=True, exist_ok=True)
clips = [
    '00_BN3-154-E_solo', '01_SS2-107-Ab_comp', '02_Jazz1-130-D_solo',
    '03_Rock2-85-F_comp', '04_Funk1-114-Ab_comp', '05_Rock3-148-C_solo',
]

def part(name, start, end=''):
    url = 'https://zenodo.org/api/records/3371780/files/'+name+'.zip/content'
    req = urllib.request.Request(url, headers={'Range':f'bytes={start}-{end}'})
    with urllib.request.urlopen(req,timeout=25) as r:
        if r.status != 206: raise ValueError('Range required')
        return r.read(12_000_000), int(r.headers['Content-Range'].split('/')[1])

def fetch(job):
    name,z,total,footer,clip=job
    target = out/(clip+('.wav' if name.startswith('audio') else '.json'))
    if target.exists(): return
    entry = z.getinfo(clip+('_mix.wav' if name.startswith('audio') else '.jams'))
    start = entry.header_offset + total-len(footer)
    data,_ = part(name,start,start+entry.compress_size+200)
    h = 30+int.from_bytes(data[26:28],'little')+int.from_bytes(data[28:30],'little')
    raw = zlib.decompress(data[h:h+entry.compress_size], -15)
    if binascii.crc32(raw) != entry.CRC: raise ValueError('CRC mismatch')
    if name=='annotation':
        notes=[(n['time'], n['duration'], n['value']) for ann in json.loads(raw)['annotations'] if ann['namespace']=='note_midi' for n in ann['data']]
        target.write_text(json.dumps(sorted(notes)))
        print(target,len(notes))
    else:
        target.write_bytes(raw)
        print(target,len(raw))

if __name__=='__main__':
    import sys
    from concurrent.futures import ThreadPoolExecutor
    requested=list(dict.fromkeys(sys.argv[1:]))
    if requested:
        import re
        if not all(re.fullmatch(r'[A-Za-z0-9_#-]+',s) for s in requested):
            raise ValueError('Use GuitarSet IDs only')
        clips=requested
    jobs=[]
    for name in ['audio_mono-pickup_mix','annotation']:
        ext = '.wav' if name.startswith('audio') else '.json'
        if all((out/(clip+ext)).exists() for clip in clips): continue
        footer,total = part(name, '', 64000)
        z = zipfile.ZipFile(io.BytesIO(footer))
        for clip in clips:
            jobs.append((name,z,total,footer,clip))
    with ThreadPoolExecutor(max_workers=3) as pool:
        list(pool.map(fetch,jobs))
