import argparse
import datetime
import hashlib
import json
import os
import platform
import shutil
import subprocess
from pathlib import Path

parser = argparse.ArgumentParser()
parser.add_argument("binary", type=Path)
parser.add_argument("render", type=Path)
parser.add_argument("destination", type=Path)
parser.add_argument("--compiler", required=True)
args = parser.parse_args()
def command(*argv):
    result = subprocess.run(argv, capture_output=True, text=True)
    return (result.stdout or result.stderr).strip().splitlines()
def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()
data = {
    "commit":"3f7423ed2c012cfa410c42a412e7d10e384d4a30",
    "build":"cargo build --release --locked --bin ytt --example tui_render_perf",
    "rustc":args.compiler,
    "ytt_sha256":digest(args.binary), "ytt_bytes":args.binary.stat().st_size,
    "render_sha256":digest(args.render),
    "utc":datetime.datetime.now(datetime.timezone.utc).isoformat(),
    "kernel":platform.release(), "arch":platform.machine(), "logical_cpus":os.cpu_count(),
    "load_1m_5m_15m":os.getloadavg(), "python":platform.python_version(),
    "versions":{x:command(x, flag)[0] for x,flag in [("mpv","--version"),("yt-dlp","--version"),("tmux","-V"),("ffmpeg","-version")] if shutil.which(x)}
}
if platform.system()=="Darwin":
    data.update(cpu=command("sysctl","-n","machdep.cpu.brand_string")[0],
                os="macOS "+platform.mac_ver()[0],
                memory_bytes=int(command("sysctl","-n","hw.memsize")[0]),
                power=command("pmset","-g","batt")[0])
else:
    data.update(cpu=next(v.split(":",1)[1].strip() for v in Path("/proc/cpuinfo").read_text().splitlines() if v.startswith("model name")),
                os=platform.freedesktop_os_release()["PRETTY_NAME"],
                memory_bytes=int(Path("/proc/meminfo").read_text().split()[1])*1024,
                governor=sorted({p.read_text().strip() for p in Path("/sys/devices/system/cpu").glob("cpu[0-9]*/cpufreq/scaling_governor")}),
                power={p.parent.name: p.read_text().strip() for p in Path("/sys/class/power_supply").glob("*/online")})
args.destination.write_text(json.dumps(data,indent=2)+"\n")
