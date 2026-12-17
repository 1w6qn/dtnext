import hashlib, json, os, pathlib, select, subprocess, sys, tempfile
if not __debug__:
    raise SystemExit("Fault and recovery checks require Python assertions.")
base = pathlib.Path(sys.argv[1]).resolve()
binary = base/'target'/'debug'/'dtnext-recovery-qa'
assert sys.platform.startswith('linux') and binary.is_file()
fixture = pathlib.Path(tempfile.mkdtemp(prefix='SaveCase-MiXeD-合成档-', dir=base/'tmp'))
shared = fixture/'run'/'native-gpui'/'service'/'shared'
normal, maxed = shared/'normal', shared/'maxed'
normal.mkdir(parents=True)
maxed.mkdir()
PACK = 'a'*64
DB = 'state/logs/shard-0/state.redb'
LIVE_ID = '0123456789abcdef0123456789abcdef'
counts = []
def passed(name, **details):
    counts.append(name)
    print(json.dumps({'case':name, 'passed':True,**details}, ensure_ascii=False), flush=True)
def blob(path): return hashlib.sha256(path.read_bytes()).hexdigest()
def proc(cwd,args):
    return subprocess.run([binary,*args],cwd=cwd,check=False,capture_output=True,encoding='utf-8',timeout=10)
def run(cwd,*args):
    r=proc(cwd,args)
    assert r.returncode==0,{'cmd':args,'stdout':r.stdout,'stderr':r.stderr}
    return json.loads(r.stdout)
def args(action, cwd, **kwargs):
    request={'action':action, 'slot':cwd.name, **kwargs}
    return ['--desktop-snapshot',json.dumps(request,ensure_ascii=False,separators=(',',':'))]
def request(action,cwd,**kwargs): return run(cwd,*args(action,cwd,**kwargs))
def denied(action,cwd,error,**kwargs):
    r=proc(cwd,args(action,cwd,**kwargs))
    assert r.returncode!=0 and error in r.stderr and not r.stdout,dict(returncode=r.returncode,error=r.stderr,stdout=r.stdout,expected=error)
    if 'copy' in kwargs:
        assert not (shared/kwargs['copy']).exists() or kwargs.get('copy')=='slot-1000000000000001'
    return r.stderr.strip()
def staged(src,row,new_id):
    report=request('stage',src,backup=row['id'],checksum=row['checksum'],package=row['packageHash'],copy=new_id)
    dst=shared/new_id
    receipt=json.loads((dst/'recovered.json').read_text())
    assert receipt==report['trial'] and receipt['source']==src.name and receipt['copy']==new_id and receipt['checksum']==row['checksum']
    return dst
source_label='当前已提交·Synthetic-当前案例'
run(normal,'seed','12',source_label,'--live')
normal0=run(normal,'examine')
dbhash=normal0['db_sha256']
assert normal0['seq']==12 and normal0['content']['status']['nickName']==source_label and normal0['has_live_index']
assert str(fixture) in normal0['work'] and 'MiXeD-合成档' in normal0['work']
marker=json.loads((normal/'desktop-commit.json').read_text())
assert marker['checksum']==normal0['playersha'] and marker['packageHash']==PACK and marker['sequence']==12
passed('01 原目录保留大小写、Unicode；真实 Redb 序号 12；工具写入已提交标记',fixture=str(fixture), partition_count=len(normal0['content']), seq=12)
run(maxed,'seed','3','满配隔离档，仅合成','--maxed')
maxed0=run(maxed,'examine','--maxed')
assert maxed0['seq']==3 and not maxed0['has_live_index']
assert not (maxed/DB).exists()
passed('02 普通与满配使用不同真实 Redb；同样 UID 也不混档')
report=request('create', normal, maxed=False)
cold=report['created']
assert cold['kind']=='cold' and cold['snapshotSeq']==12 and cold['packageHash']==PACK and cold['release']=='synthetic-only-2026-12-17'
archive=normal/'recovery'/cold['id']/'player.bin'
assert blob(archive)==cold['checksum']==normal0['playersha'] and len(archive.read_bytes())==cold['size']
assert blob(normal/DB)==dbhash and request('list',normal)['entries'] == report['entries']
passed('03 当前已提交普通档冷备份/重开列出；校验和与 DB 原字节不变',digest=cold['checksum'], size=cold['size'])
live=next(r for r in report['entries'] if r['kind']=='live')
assert live['id']=='live-'+LIVE_ID and live['packageHash']==PACK
passed('04 真 Redb aux 索引读取在线备份标记',archive_id=live['id'], digest=live['checksum'])
err=denied('stage',normal,'缺少匹配内容包',backup=cold['id'],copy='slot-1000000000000008',checksum=cold['checksum'],package='b'*64)
passed('05 错包在写入任何副本前被拒绝',reason=err)
err=denied('stage',normal,'备份自清单读取后已变化',backup=cold['id'],copy='slot-1000000000000009',checksum='c'*64,package=PACK)
passed('06 不一致的请求摘要未写副本',reason=err)
saved=archive.read_bytes()
changed=bytes([saved[0]^1])+saved[1:]
archive.write_bytes(changed)
err=denied('stage',normal,'备份摘要不符，未写入副本',backup=cold['id'],copy='slot-100000000000000a',checksum=cold['checksum'],package=PACK)
archive.write_bytes(saved)
passed('07 真文件同长度损坏拒绝回档，保留原档',reason=err)
cold_dst=staged(normal,cold,'slot-1000000000000001')
cold0=run(cold_dst,'examine')
assert cold0['seq']==0 and cold0['content']==normal0['content'] and not cold0['has_live_index']
assert blob(normal/DB)==dbhash
assert (cold_dst/DB).stat().st_ino!=(normal/DB).stat().st_ino
passed('08 冷备份恢复到新槽、独立重开逐分区逐字段相同，原档物理文件未变',partitions=len(cold0['content']))
err=denied('stage',normal,'同名测试档已存在',backup=cold['id'],copy=cold_dst.name,checksum=cold['checksum'],package=PACK)
assert run(cold_dst,'examine')==cold0
passed('09 同名测试档不覆盖',reason=err)
live_dst=staged(normal,live,'slot-1000000000000002')
live0=run(live_dst,'examine')
assert live0['seq']==0 and live0['content']['status']['level']==7 and live0['content']['inventory']['4001']==707
assert live0['content']['status']['nickName']=='早一版在线备份·Synthetic-old' and not live0['has_live_index']
assert live0['content']!=normal0['content'] and blob(normal/DB)==dbhash
passed('10 在线备份旧内容回新槽，既不是原档当前分区，也不带 aux 存档索引')
for lock in ['launcher.lock','host.lock']:
    with subprocess.Popen([binary,'hold',lock],cwd=normal,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True) as held:
        try:
            assert select.select([held.stdout],[],[],5)[0] and held.stdout.readline().strip()=='fixture_lock_held:'+lock
            err=denied('list',normal,'此档仍在使用')
        finally:
            if held.poll() is None: held.terminate()
            held.wait(timeout=5)
    assert request('list',normal)['entries']
    passed('11 '+lock+' 正在使用时拒绝备份读取，释放后恢复',reason=err)
run(cold_dst,'seed','99','只改新槽·并非游戏数据')
assert run(cold_dst,'examine')['content']['status']['level']==99
assert run(normal,'examine')==normal0 and run(live_dst,'examine')==live0 and run(maxed,'examine','--maxed')==maxed0
passed('12 修改副本后重新打开，源、在线副本、满配档摘要均保持各自旧值')
run(normal,'seed','13','不应沿用旧提交资源标记','--unstamped')
unmarked=request('create',normal)['created']
assert unmarked['snapshotSeq']==13 and 'packageHash' not in unmarked and 'release' not in unmarked
err=denied('stage',normal,'原包缺少可信记录',backup=unmarked['id'],copy='slot-100000000000000b',checksum=unmarked['checksum'],package=PACK)
assert run(cold_dst,'examine')['seq']==99 and run(live_dst,'examine')==live0
passed('13 缺匹配提交证明仍能备份，但不会用当前资源选择冒充旧档身份',reason=err)
assert not {'slot-1000000000000008','slot-1000000000000009','slot-100000000000000a','slot-100000000000000b'} & {p.name for p in shared.iterdir()}
print(json.dumps({'case_count':len(counts),'result':'pass','fixture':str(fixture),'scope':'Linux dtnext-store Redb + PlayerState + desktop_recovery; offline synthetic data only'},ensure_ascii=False),flush=True)
