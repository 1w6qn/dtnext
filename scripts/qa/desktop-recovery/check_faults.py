"""Manual Linux-only crash test of the real Redb/WAL, with a synthetic event."""
if not __debug__:
    raise SystemExit("Fault and recovery checks require Python assertions.")
import errno, hashlib, json, os, pathlib, resource, select, signal, subprocess, sys, time
binary, mount, evidence = map(pathlib.Path, sys.argv[1:])
assert sys.platform.startswith('linux') and binary.is_file() and mount.name.startswith('PrivateFaultMount.')
size = os.statvfs(mount)
assert 0 < size.f_blocks * size.f_frsize <= 24*1024*1024, 'unbounded fixture filesystem'
assert os.stat(mount).st_dev != os.stat(mount.parent).st_dev, 'not a separate mount'
counts = []
def note(case, **data):
    counts.append(case)
    row=json.dumps({'case':case,'passed':True,**data},ensure_ascii=False)
    print(row,flush=True)
    with evidence.open('a',encoding='utf-8') as sink: sink.write(row+'\n')
def launch(d,*args):
    return subprocess.run([binary,*args],cwd=d,text=True,encoding='utf-8',capture_output=True,timeout=12)
def invoke(d,*args):
    r=launch(d,*args)
    assert r.returncode==0,(args,r.returncode,r.stderr,r.stdout)
    rows=list(map(json.loads,r.stdout.splitlines()))
    return rows[0] if len(rows)==1 else rows
def fixture(name):
    d=mount/name
    d.mkdir()
    (d/'.dtnext-fault-synthetic').write_text('DTNEXT SYNTHETIC FAULT FIXTURE\n')
    state=invoke(d,'fault-seed')['state']
    assert state['snapshot_seq']==12 and [p['amount'] for p in state['players']]==[100,200]
    return d,state
def wal(d,seq):
    return d/'wal'/f'wal-{seq}.log'
def wal_identity(d):
    out={}
    for p in sorted((d/'wal').glob('wal-*.log')):
        body=p.read_bytes()
        out[p.name]=(len(body),hashlib.sha256(body).hexdigest())
    return out
def frozen(d,state,expected):
    before=wal_identity(d)
    found=invoke(d,'fault-inspect')
    assert found['state']==state and sorted(found['pending'])==expected and not found['repaired'],found
    assert wal_identity(d)==before
    return before
def replay(d,want_seq,applied,final_amount):
    proof=invoke(d,'fault-recover')
    assert proof['reopened']['snapshot_seq']==want_seq and proof['next_seq']==want_seq,proof
    assert [p['amount'] for p in proof['reopened']['players']]==final_amount,proof
    assert [row['seq'] for row in proof['applied']]==applied,proof
    again=invoke(d,'fault-inspect')
    assert not again['pending'] and again['state']==proof['reopened'],again
    repeated=invoke(d,'fault-recover')
    assert repeated['applied']==[] and repeated['reopened']==again['state'],repeated
    return proof['reopened']
def replay_then_next(d,state):
    accepted=invoke(d,'fault-write','next')
    assert accepted['confirmed'] and accepted['seq']==13 and accepted['amount']==231,accepted
    return replay(d,14,[13],[121,231])
def ack12(d):
    accepted=invoke(d,'fault-write','accept')
    assert accepted['confirmed'] and accepted['seq']==12 and accepted['amount']==121,accepted
    assert wal(d,12).stat().st_size==accepted['bytes']
    return accepted['bytes']

d,state=fixture('a-actual-sigkill')
child=subprocess.Popen([binary,'fault-write','kill'],cwd=d,stdout=subprocess.PIPE,stderr=subprocess.PIPE,
    text=False,bufsize=0)
try:
    lines=[]
    deadline=time.monotonic()+5
    for _ in range(3):
        assert select.select([child.stdout],[],[],max(0,deadline-time.monotonic()))[0],'own fixture paused without marker'
        lines.append(child.stdout.readline().decode().strip())
    replies=list(map(json.loads,lines[:2]))
    assert [r['seq'] for r in replies]==[12,13] and all(r['confirmed'] for r in replies)
    assert lines[2]=='before-redb-checkpoint:paused' and child.poll() is None
    child.kill()
    child.wait(timeout=5)
    assert child.returncode==-signal.SIGKILL
finally:
    if child.poll() is None:
        child.kill()
        child.wait(timeout=5)
before=frozen(d,state,['1','2'])
reopened=replay(d,14,[12,13],[121,219])
note('SIGKILL 杀掉仅自身写入子进程：两笔已确认、未入 Redb 检查点的操作完整恢复',
     exit=child.returncode, confirmed=[12,13], before=state['snapshot_seq'], after=reopened['snapshot_seq'], wal=before)
d,state=fixture('b-actual-enospc')
last=ack12(d)
filler=mount/'disposable-capacity-reservation'
with filler.open('xb',buffering=0) as f:
    block=b'\x19'*65536
    while f.tell() <= 24 * 1024 * 1024:
        try:
            written=f.write(block)
            assert written and written<=len(block)
        except OSError as ex:
            assert ex.errno==errno.ENOSPC
            break
    else:
        raise RuntimeError("Private volume did not reach the configured limit; stopped.")
    f.truncate(f.tell()-os.statvfs(mount).f_frsize)
    os.fsync(f.fileno())
try:
    remaining=os.statvfs(mount).f_bavail*os.statvfs(mount).f_frsize
    assert 0<remaining<=4096,remaining
    report=invoke(d,'fault-write','enospc')
    fail_lengths=wal_identity(d)
    assert report=={'confirmed':False,'errno':errno.ENOSPC,'seq_before':13,'seq_after':13,'closed_after_error':True},report
    assert wal(d,12).stat().st_size==last and 0<wal(d,13).stat().st_size<48*1024,fail_lengths
finally:
    if filler.is_file(): filler.unlink()
before=frozen(d,state,['1'])
assert before==fail_lengths
reopened=replay(d,13,[12],[121,200])
assert any(size==0 for size,_ in wal_identity(d).values())
retry=replay_then_next(d,reopened)
note('独享 24 MiB 盘真实耗尽：半截后 ENOSPC=28，不确认失败操作，关闭写入器，恢复后按原序号重试',
     filesystem_limit=24*1024*1024, bytes_free_before_failed_write=remaining,
     half_record_bytes=before['wal-13.log'][0], refused_seq=13, retry_checkpoint=retry['snapshot_seq'])
d,state=fixture('c-short-write-signal')
last=ack12(d)
limit=37
partial=subprocess.Popen([binary,'fault-write','partial'],cwd=d,stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=False,bufsize=0,restore_signals=True)
try:
    assert select.select([partial.stdout],[],[],5)[0]
    assert partial.stdout.readline().decode().strip()=='before-limited-append:paused'
    assert wal(d,13).stat().st_size==0 and partial.poll() is None
    resource.prlimit(partial.pid,resource.RLIMIT_FSIZE,(limit,limit))
    out,err=partial.communicate(b'go\n',timeout=5)
    assert partial.returncode==-signal.SIGXFSZ and not out,(partial.returncode,out,err)
finally:
    if partial.poll() is None:
        partial.kill()
        partial.wait(timeout=5)
assert wal(d,12).stat().st_size==last and wal(d,13).stat().st_size==limit
before=frozen(d,state,['1'])
reopened=replay(d,13,[12],[121,200])
retry=replay_then_next(d,reopened)
note('离线写入被内核在 37 字节处打断：SIGXFSZ 真半帧，未确认，不回放，重试只应用一次',
     exit=partial.returncode, half_record_bytes=before['wal-13.log'][0], last_confirmed=12,
     retained_before_retry=reopened['snapshot_seq'], retry_checkpoint=retry['snapshot_seq'])
d,state=fixture('d-fully-written-corruption')
last=ack12(d)
p=wal(d,12)
body=p.read_bytes()
assert len(body)==last and body.startswith(b'DTL3')
with p.open('r+b') as f:
    f.seek(-1,os.SEEK_END)
    f.write(bytes([body[-1]^1]))
    f.flush()
    os.fsync(f.fileno())
before=wal_identity(d)
r=launch(d,'fault-recover')
assert r.returncode!=0 and 'invalid WAL CRC' in r.stderr and not r.stdout
assert wal_identity(d)==before
note('完整帧内容损坏与可修复半截区分：CRC 错误明确拒绝，不悄悄截断', length=last)
note('完成独立故障演练', scenarios=len(counts), same_harness_reopened=True, scope='Linux Redb + 原始 DTL3 WAL + 合成回放与确认，不等同真实客户端');
