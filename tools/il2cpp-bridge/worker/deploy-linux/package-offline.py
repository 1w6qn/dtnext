"""Create core/resource transport archives; extracted runtime bytes stay intact."""
from pathlib import Path, PurePosixPath
import hashlib,io,json,subprocess,tarfile,zipfile

ROOT=Path('D:/develop/DoctorateNext')
OUT=ROOT/'tmp/native-worker-deploy-20261115'
STAGE=ROOT/'tmp/unity-worker-global-user-20261115-15-native-grading-options'
STAGE_ARC=PurePosixPath('drive-d/develop/DoctorateNext/tmp')/STAGE.name
BRIDGE=ROOT/'tools/il2cpp-bridge'
PY=Path('C:/Python314')

def digest(path):
    with path.open('rb') as stream:return hashlib.file_digest(stream,'sha256').hexdigest()

stdlib=OUT/'python314.zip'
with zipfile.ZipFile(stdlib,'x',zipfile.ZIP_DEFLATED,compresslevel=9) as archive:
    for path in sorted((PY/'Lib').rglob('*')):
        rel=path.relative_to(PY/'Lib')
        if not path.is_file() or any(part in ('site-packages','__pycache__','test','tests','idlelib','ensurepip','tkinter','turtledemo') for part in rel.parts):continue
        if path.suffix not in ('.py','.json','.txt','.pem','.cfg','.ini'):continue
        archive.write(path,rel.as_posix())

groups={'core':[],'resources':[]}
for path in sorted(STAGE.rglob('*')):
    if not path.is_file():continue
    rel=path.relative_to(STAGE)
    group='resources' if rel.as_posix().startswith('worker_Data/StreamingAssets/AB/') else 'core'
    groups[group].append((path,str(STAGE_ARC/PurePosixPath(rel.as_posix()))))
for rel in ('worker/prepare-replay.mjs','worker/simulate-replay.py','worker/run-probe.py','worker/replay_input.py',
            'worker/local_resources.py','worker/prewarm_replay.py','worker/replay_batch.py','lua/worker/replay.lua','lua/worker/prewarm.lua',
            'lua/worker/replay_batch.lua','lua/runtime/battle/rng.lua','lua/worker/db.lua','lua/worker/presentation.lua'):
    groups['core'].append((BRIDGE/rel,'drive-d/develop/DoctorateNext/tools/il2cpp-bridge/'+rel))
for name in ('python.exe','python3.dll','python314.dll','vcruntime140.dll','vcruntime140_1.dll','LICENSE.txt'):
    groups['core'].append((PY/name,'drive-d/runtime/python/'+name))
for path in sorted((PY/'DLLs').iterdir()):
    if path.is_file() and path.suffix.lower() in ('.dll','.pyd') and not path.name.startswith('_test') and path.name not in ('_ctypes_test.pyd','_tkinter.pyd','tcl86t.dll','tk86t.dll'):
        groups['core'].append((path,'drive-d/runtime/python/DLLs/'+path.name))
groups['core'].append((stdlib,'drive-d/runtime/python/python314.zip'))
for source,arc in ((ROOT/'tmp/worker-request-main-01-07-current.json','request.json'),(ROOT/'tmp/checkin-native-battle-main-01-07-verified-20261115.json','expected.json'),(Path('D:/develop/checkin/.cache/replay-pull/1w6qn/main_01-07.b64'),'replay.b64')):
    groups['core'].append((source,'drive-d/offline/'+arc))

manifest={'schemaVersion':1,'stageWindowsPath':str(STAGE),'sourceBoundaryOnly':True,
          'sourceBoundaryNote':'Empty original-source boundary directory only; no installed game/account files on remote host.',
          'sourceBoundaryWindowsPath':r'D:\Game\Hypergryph Launcher\games\Arknights',
          'pythonNote':'Standard library compressed; excludes pip/site-packages/tests/docs/Tk/developer tools. No third-party Python dependencies.',
          'files':[],'archives':{}}
zstd=Path('D:/Program Files/msys64/ucrt64/bin/zstd.exe')
for group,files in groups.items():
    destination=OUT/(group+'.tar.zst')
    with subprocess.Popen([str(zstd),'-10','-T2','--no-progress','-o',str(destination)],stdin=subprocess.PIPE,stderr=subprocess.PIPE) as child:
        with tarfile.open(fileobj=child.stdin,mode='w|',format=tarfile.PAX_FORMAT) as tar:
            for path,arc in files:
                if path.is_symlink() or path.is_junction():raise ValueError('No reparse points: '+str(path))
                info=tar.gettarinfo(str(path),arcname=arc)
                info.uid=info.gid=0;info.uname=info.gname='root';info.mode=0o644
                with path.open('rb') as stream:tar.addfile(info,stream)
                manifest['files'].append({'archive':group,'path':arc,'bytes':path.stat().st_size,'sha256':digest(path)})
            if group=='core':
                data=('python314.zip'+chr(10)+'.'+chr(10)+'DLLs'+chr(10)
                      +'D:/develop/DoctorateNext/tools/il2cpp-bridge/worker'+chr(10)).encode('ascii')
                info=tarfile.TarInfo('drive-d/runtime/python/python314._pth');info.size=len(data);info.mode=0o644
                tar.addfile(info,io.BytesIO(data))
                info=tarfile.TarInfo('drive-d/Game/Hypergryph Launcher/games/Arknights');info.type=tarfile.DIRTYPE;info.mode=0o755
                tar.addfile(info)
        child.stdin.close();stderr=child.stderr.read();code=child.wait()
        if code:raise RuntimeError(stderr.decode(errors='replace'))
    manifest['archives'][group]={'path':str(destination),'bytes':destination.stat().st_size,'sha256':digest(destination),
                                 'uncompressedBytes':sum(path.stat().st_size for path,_ in files),'files':len(files)}
    print(json.dumps({group:manifest['archives'][group]}),flush=True)
(OUT/'deployment-manifest.json').write_text(json.dumps(manifest,ensure_ascii=False,indent=2)+'\n',encoding='utf8')
