import argparse,os,subprocess,selectors,time,shutil,tempfile,select,json,secrets
from pathlib import Path
parser=argparse.ArgumentParser(description="Boot the runtime workload and check services, DHCP, persistence and ACPI across kernel profiles")
parser.add_argument("--project",type=Path,required=True,help="built runtime-check project directory")
parser.add_argument("--kernel",type=Path,required=True)
parser.add_argument("--extra-kernel",type=Path,action="append",default=[],help="also boot this profile and check persistence, DHCP and ACPI")
parser.add_argument("--log",type=Path,help="serial diagnostic log outside the release assets")
parser.add_argument("--summary",type=Path,help="append test phase markers without guest output or paths")
args=parser.parse_args()


def note(message):
    if args.summary is not None:
        with args.summary.open("a", encoding="utf-8") as report:
            print(message, file=report)


note("Preparing QEMU and a disposable data disk.")

VA=args.project.resolve()
KERNEL=args.kernel.resolve()
QEMU=os.environ.get("QEMU") or shutil.which("qemu-system-x86_64")
if not QEMU:raise SystemExit("QEMU is required; set QEMU=/path/to/qemu-system-x86_64")
work=tempfile.TemporaryDirectory(prefix="appliance-qemu-check-")
disk=Path(work.name)/"check-data.raw"
with disk.open("wb") as f:f.truncate(128*1024*1024)
subprocess.run(["mke2fs","-q","-t","ext4","-F",str(disk)],check=True)
log=open(args.log or VA/".appliance/qemu-check.log","wb")
password=secrets.token_urlsafe(24).encode()
def public(data):
 if password in data:raise RuntimeError("guest echoed a test credential")
 return data
class Guest:
 def __init__(self,kernel=KERNEL,enroll=False):
  log.write(('\nBOOT '+kernel.name+'\n').encode());log.flush()
  self.qmp=Path(work.name)/'qmp'
  for suffix in ['.in','.out']:
   path=Path(str(self.qmp)+suffix);path.unlink(missing_ok=True);os.mkfifo(path)
  self.qmp_in=os.open(str(self.qmp)+'.in',os.O_RDWR|os.O_NONBLOCK)
  self.qmp_out=os.open(str(self.qmp)+'.out',os.O_RDWR|os.O_NONBLOCK)
  self.qmp_buffer=b''
  self.enroll=enroll
  boot="console=ttyS0,115200 tsc=nowatchdog rdinit=/init loglevel=4"
  if enroll:boot+=" appliance.enroll=admin"
  self.p=subprocess.Popen([QEMU,'-machine','accel=tcg','-m','256','-smp','2','-kernel',str(kernel),'-initrd',str(VA/'.appliance/initramfs.cpio.gz'),'-append',boot,'-drive',f'file={disk},format=raw,if=virtio','-netdev','user,id=net0','-device','virtio-net-pci,netdev=net0','-display','none','-serial','stdio','-monitor','none','-qmp',f'pipe:{self.qmp}','-no-reboot'],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
  self.sel=selectors.DefaultSelector();self.sel.register(self.p.stdout,selectors.EVENT_READ);self.buffer=b''
 def wait(self,word,timeout=40):
  end=time.monotonic()+timeout
  while word not in self.buffer:
   if time.monotonic()>end:raise RuntimeError(f'timeout waiting for {word!r}: {public(self.buffer)[-3000:]!r}')
   if self.sel.select(.2):
    chunk=os.read(self.p.stdout.fileno(),65536)
    if not chunk:raise RuntimeError('QEMU exited: '+repr(public(self.buffer)[-3000:]))
    self.buffer+=chunk
  stop=self.buffer.index(word)+len(word)
  data=public(self.buffer[:stop]);self.buffer=self.buffer[stop:]
  log.write(data);log.flush()
  return data.decode(errors='replace')
 def login(self):
  if self.enroll:
   for marker in (b'New password:',b'Confirm password:'):
    self.wait(marker)
    self.p.stdin.write(password+b'\n');self.p.stdin.flush()
   self.wait(b'Enrolled admin')
  self.wait(b'runtime-check login:')
  self.p.stdin.write(b'admin\n');self.p.stdin.flush()
  self.wait(b'Password:')
  self.p.stdin.write(password+b'\n');self.p.stdin.flush()
  self.wait(b'$ ')
 def command(self,text,tag):
  self.p.stdin.write((text+f'; echo __DONE_"{tag}"\n').encode());self.p.stdin.flush()
  return self.wait(('__DONE_'+tag+'\r\n').encode())
 def close(self):
  if self.p.poll() is None:self.p.terminate()
  try:self.p.wait(timeout=10)
  except subprocess.TimeoutExpired:self.p.kill();self.p.wait(timeout=10)
  self.sel.close()
  self.p.stdin.close();self.p.stdout.close()
  os.close(self.qmp_in);os.close(self.qmp_out)
 def qmp_reply(self):
  end=time.monotonic()+5
  while b'\n' not in self.qmp_buffer:
   if time.monotonic()>end:raise RuntimeError('QMP reply timeout')
   if select.select([self.qmp_out],[],[],.2)[0]:
    self.qmp_buffer+=os.read(self.qmp_out,65536)
  line,self.qmp_buffer=self.qmp_buffer.split(b'\n',1)
  return json.loads(line)
 def acpi_poweroff(self):
  assert 'QMP' in self.qmp_reply()
  for command in ['qmp_capabilities','system_powerdown']:
   os.write(self.qmp_in,(json.dumps({'execute':command})+'\n').encode())
   while True:
    reply=self.qmp_reply()
    if 'error' in reply:raise RuntimeError(reply)
    if 'return' in reply:break
  text=self.wait(b'Power down',timeout=15);print(text)
  assert 'ACPI power button pressed' in text
  assert 'stopping services before shutdown' in text
  assert 'persistent storage remounted read-only' in text
  assert self.p.wait(timeout=10)==0
  checked=subprocess.run(['e2fsck','-fn',str(disk)],stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
  print(checked.stdout.decode(errors='replace'));log.write(checked.stdout);log.flush()
  checked.check_returncode()
  return text
note("Primary profile: enrollment, services, networking and shutdown.")
g=Guest(enroll=True)
try:
 g.login()
 text=g.command('sleep 2; appliance-hello control status worker; cat /var/log/worker.log; cat /var/log/identity.log; cat /var/log/platform.log; cat /opt/platform/state/seed.txt','INITIAL');print(text);assert 'WORKER_OK env=hello with spaces cwd=/srv' in text;assert 'running' in text;assert '65534' in text;assert 'PLATFORM_IO_OK' in text
 assert 'OBSERVABILITY_DENIED' in text
 text=g.command('appliance-observe journal --service leaf','JOURNAL');print(text)
 assert 'info stdout leaf "DEPENDENCIES_READY"' in text and 'warn stderr leaf "LEAF_STDERR"' in text
 text=g.command('appliance-observe journal --service leaf --severity warn','FILTER');print(text)
 assert 'warn stderr leaf "LEAF_STDERR"' in text and 'DEPENDENCIES_READY' not in text
 text=g.command('appliance-observe journal --service leaf --since 18446744073709551615','TIME_FILTER')
 assert 'LEAF_STDERR' not in text
 text=g.command('appliance-observe metrics system; appliance-observe metrics service leaf','METRICS');print(text)
 assert 'cpu_total_ticks: Some(' in text and 'memory_total_bytes: Some(' in text and 'network_rx_bytes: Some(' in text
 assert 'phase: Ready' in text and 'resident_bytes: Some(' in text
 g.p.stdin.write(b'appliance-hello control stop worker\n');g.p.stdin.flush();time.sleep(.5)
 text=g.command('appliance-hello control status worker','STOP');print(text);assert 'stopped' in text
 text=g.command('appliance-hello control start worker; sleep 1; appliance-hello control status worker','START');print(text);assert 'running' in text
 text=g.command('appliance-hello control restart prepare; sleep 1; appliance-hello control status prepare; appliance-observe journal --service prepare','ONCE');print(text);assert 'stopped' in text;assert 'PREPARE_OK' in text
 text=g.command('appliance-hello control stop stubborn; sleep 6; appliance-hello control status stubborn','FORCE_STOP');print(text);assert 'stopped' in text
 text=g.command('appliance-observe metrics service health-watch','HEALTH');print(text)
 assert 'phase: Failed' in text and 'restarts: 1' in text
 text=g.command('echo persisted > /opt/platform/state/check.txt; sync; appliance-net status','NETWORK');print(text);assert '10.0.2.15' in text
 if (VA/'.appliance/rootfs/usr/bin/zerocopy-bench').is_file():
  text=g.command('zerocopy-bench','BENCH');print(text);assert 'buffered:' in text and 'sendfile:' in text
 text=g.acpi_poweroff()
 assert text.index('service leaf exited') < text.index('service gate-a exited')
 assert text.index('service leaf exited') < text.index('service gate-b exited')
finally:g.close()
note("Primary profile: verifying persistence after restart.")
g=Guest()
try:
 g.login()
 text=g.command('appliance-observe journal --service leaf','JOURNAL_PERSIST')
 assert 'shutdown stop' in text
 text=g.command('cat /opt/platform/state/check.txt; cat /srv/migration-count','PERSIST');print(text);assert 'persisted\r\n' in text;assert text.count('applied\r\n')==1
 # No explicit sync: the ACPI shutdown path must flush this write.
 text=g.command('echo acpi-persisted > /opt/platform/state/acpi.txt','ACPI_WRITE');print(text)
 g.acpi_poweroff()
finally:g.close()
note("Primary profile: verifying data after ACPI shutdown.")
g=Guest()
try:
 g.login()
 text=g.command('cat /opt/platform/state/acpi.txt; cat /srv/migration-count','ACPI_PERSIST');print(text);assert 'acpi-persisted\r\n' in text;assert text.count('applied\r\n')==1
 g.acpi_poweroff()
finally:g.close()
note("Primary profile passed.")
for index,kernel in enumerate(args.extra_kernel,1):
 note(f"Additional profile {index}: boot, persistence, networking and shutdown.")
 g=Guest(kernel.resolve())
 try:
  g.login()
  text=g.command('sleep 2; cat /opt/platform/state/acpi.txt; cat /srv/migration-count; appliance-net status','PROFILE');print(kernel.name,text)
  assert 'acpi-persisted\r\n' in text and text.count('applied\r\n')==1
  assert '10.0.2.15' in text
  g.acpi_poweroff()
 finally:g.close()
 note(f"Additional profile {index} passed.")
log.close();work.cleanup()
print('QEMU integration passed: services, DHCP, persistence, migrations, ACPI shutdown and data after restart.')
