# GRUB's entries in the order that was chosen in System Monitor. The scripts below are switched off
# (not executable) and run from here instead. To undo by hand: delete this file, make them
# executable again, and run update-grub.
set -e
dir=${0%/*}
out=$(mktemp)
trap 'rm -f "$out"' EXIT
for s in $scripts; do
  f=$dir/$s
  # An executable one is run by grub-mkconfig itself.
  if [ ! -f "$f" ] || [ -x "$f" ]; then continue; fi
  echo "# system-monitor script $s"
  $(sed -n '1s/^#! *//p' "$f") "$f"
done > "$out"
export order
awk '
function name(l) {
  if (match(l, /menuentry_id_option \047[^\047]*\047/)) return substr(l, RSTART + 21, RLENGTH - 22)
  if (match(l, /\047[^\047]*\047/) || match(l, /"[^"]*"/)) return substr(l, RSTART + 1, RLENGTH - 2)
  return l
}
function add(id, text) { if (!(id in body)) units[++n] = id; body[id] = body[id] text }
function finish() {
  if (s == "") return
  if (nested && !blocks) add("script:" s, "# system-monitor script " s "\n" before)
  else { pre = pre before; post = post after }
  before = after = ""; nested = blocks = inside = 0
}
/^# system-monitor script / { finish(); s = $4; next }
!inside && /^(menuentry|submenu) / { inside = 1; blocks++; id = name($0); add(id, "# system-monitor script " s "\n") }
inside { body[id] = body[id] $0 "\n"; if ($0 ~ /^}/) inside = 0; next }
/^[ \t]+(menuentry|submenu) / { nested = 1 }
{ if (blocks) after = after $0 "\n"; else before = before $0 "\n" }
END {
  finish()
  printf "%s", pre
  w = split(ENVIRON["order"], want, "\n")
  for (i = 1; i <= w; i++) if (want[i] in body && !(want[i] in done)) { printf "%s", body[want[i]]; done[want[i]] = 1 }
  for (i = 1; i <= n; i++) if (!(units[i] in done)) printf "%s", body[units[i]]
  printf "%s", post
}' "$out"
