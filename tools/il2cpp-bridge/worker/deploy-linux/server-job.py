import argparse,json,re,subprocess,time
from pathlib import Path

parser=argparse.ArgumentParser()
parser.add_argument('--unit',required=True)
parser.add_argument('--report',required=True,type=Path)
parser.add_argument('args',nargs=argparse.REMAINDER)
args=parser.parse_args()
assert re.fullmatch(r'ark-native-[a-z0-9-]{1,100}',args.unit)
assert not args.report.exists() and args.report.parent.is_dir()
argv=args.args[1:] if args.args[:1]==['--'] else args.args
assert argv
cg=Path('/sys/fs/cgroup/system.slice')/(args.unit+'.service')
assert not cg.exists()
client=args.report.with_suffix('.client.log')
assert not client.exists()
record={'unit':args.unit,'status':'running','snapshots':[],'args':argv}
started=time.perf_counter()
with client.open('xb') as output:
    process=subprocess.Popen(['/opt/ark-native-worker/20261115/run-limited',args.unit,*argv],stdout=output,stderr=subprocess.STDOUT)
    while process.poll() is None:
        sample={'elapsedSeconds':time.perf_counter()-started}
        for name in ('memory.current','memory.peak','memory.swap.current','memory.swap.peak','memory.stat','memory.events','cpu.stat','memory.pressure'):
            try:
                value=(cg/name).read_text()
                if name in ('memory.current','memory.peak','memory.swap.current','memory.swap.peak'):sample[name]=int(value.strip())
                elif name!='memory.pressure':sample[name]={line.split()[0]:int(line.split()[1]) for line in value.splitlines()}
                else:sample[name]=value.strip()
            except (FileNotFoundError,ValueError):pass
        if len(sample)>1:record['snapshots'].append(sample)
        if time.perf_counter()-started>175:
            subprocess.run(['systemctl','stop',args.unit+'.service'],timeout=15,check=False)
            process.wait(timeout=15)
            record['stoppedOwnTimedOutUnit']=True
            break
        time.sleep(0.5)
record.update(exitCode=process.returncode,wallSeconds=time.perf_counter()-started,status='completed' if process.returncode==0 else 'failed')
for field in ('memory.current','memory.peak','memory.swap.current','memory.swap.peak'):
    record[field+'MaxObserved']=max((row.get(field,0) for row in record['snapshots']),default=0)
record['serviceLog']='/var/lib/ark-native-worker/logs/'+args.unit+'.log'
args.report.write_text(json.dumps(record,indent=2)+'\n',encoding='utf8')
print(json.dumps({key:value for key,value in record.items() if key!='snapshots'}),flush=True)
raise SystemExit(process.returncode or 0)
