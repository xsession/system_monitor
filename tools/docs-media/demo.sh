#!/bin/bash
# demo.sh FOLDER PROGRAM: System Monitor on port 8661 in a sandbox, with stand-in programs and folders.
#
# Nothing of the real PC shows but its sensors: the sandbox has its own process list and its own /home.
# front.py on port 8660 adds what a stand-in cannot have: example drives and memory on the graphics cards.
# Needs bubblewrap, gcc and python3 on Linux. Stop it with Ctrl+C.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; work="$(realpath -m "$1")"; monitor="$(realpath "$2")"
home="$work/home"; bin="$home/.bin"
mkdir -p "$bin" "$work/data" "$home/ComfyUI" "$home/projects/classifier"
gcc -O2 -o "$bin/worker" "$here/worker.c" -lm -lpthread
for name in browser video-editor photo-editor music-player mail; do cp "$bin/worker" "$bin/$name"; done
cp "$monitor" "$bin/system-monitor"; cp "$(realpath "$(command -v python3)")" "$bin/ollama"
cp "$here/models.py" "$home/ComfyUI/main.py"; cp "$here/models.py" "$bin/models.py"
cat > "$home/projects/classifier/train.py" <<'P'
import time
held = [bytearray(b"x") * (420 << 20)]
while True:
    t = time.time()
    while time.time() - t < (0.8 if int(t) % 90 < 40 else 0.1): sum(range(2000))
    time.sleep(0.25)
P
printf 'data_dir = "/home/demo/.data"\nwatch_network = true\n' > "$home/.monitor.toml"
cat > "$home/.start" <<'P'
#!/bin/bash
cd /home/demo; export PATH=/home/demo/.bin:/usr/bin
if [ $# -gt 0 ]; then exec "$@"; fi
browser 620 45 40 & browser 340 22 25 & browser 260 12 50 & browser 150 2 30 & browser 90 1 20 &
photo-editor 780 14 70 & mail 210 1 60 & music-player 95 2 15 &
(cd projects/classifier && exec python3 train.py) &
PYTHONHOME=/usr ollama .bin/models.py ollama &
system-monitor --config .monitor.toml serve --no-open --port 8661 &
sleep "${LATE:-150}"
video-editor 1500 85 75 4 &
(cd ComfyUI && exec python3 main.py comfyui) &
wait
P
chmod +x "$home/.start"
shift 2
exec bwrap --unshare-pid --unshare-uts --unshare-ipc --hostname demo --die-with-parent \
  --ro-bind /usr /usr --symlink usr/bin /bin --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/sbin /sbin \
  --ro-bind /etc /etc --ro-bind /sys /sys --dev-bind /dev /dev --proc /proc --ro-bind-try /run/udev /run/udev \
  --tmpfs /tmp --tmpfs /var --bind "$home" /home/demo --bind "$work/data" /home/demo/.data \
  --clearenv --setenv HOME /home/demo --setenv USER demo --setenv LANG C.UTF-8 --setenv LATE "${LATE:-150}" \
  /home/demo/.start "$@"
