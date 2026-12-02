#!/usr/bin/env bash
# Listen to a public KiwiSDR live through `morse stream -`, and optionally keep
# the audio as a WAV + JSON sidecar that morse-real can score.
#
#   scripts/kiwi-listen.sh --host HOST [--port 8073] --freq 7025 [--mode usb|lsb|cw]
#                          [--seconds 120] [--record data/kiwisdr] [-- MORSE-STREAM-ARGS]
#
# kiwirecorder.py (github.com/jks-prv/kiwiclient, not part of this repo)
# streams the receiver's audio to stdout as WAV (about 12 kHz, 16-bit mono);
# morse stream prints its JSON events on stdout and the text on stderr.
# Needs python3 with numpy, a kiwiclient checkout in KIWICLIENT (the
# directory holding kiwirecorder.py), and the morse CLI (MORSE, else `morse`
# on PATH, else target/release/morse). One connection, ended after --seconds
# (at most 1800). Filters (audio offsets from the dial, Hz): usb 300..2700,
# lsb -2700..-300, cw 300..700. See docs/evaluation.md, "Real radio: WebSDR
# and KiwiSDR".
set -euo pipefail

repo=$(cd "$(dirname "$0")/.." && pwd)
host="" port=8073 freq="" mode=usb seconds=120 record=""
usage() { sed -n '5,6p' "$0" | sed 's/^# *//' >&2; exit 2; }
while [ $# -gt 0 ]; do
  case "$1" in
    --host) host=$2; shift 2 ;;
    --port) port=$2; shift 2 ;;
    --freq) freq=$2; shift 2 ;;
    --mode) mode=$2; shift 2 ;;
    --seconds) seconds=$2; shift 2 ;;
    --record) record=$2; shift 2 ;;
    --) shift; break ;;
    -h|--help) usage ;;
    *) echo "kiwi-listen: unknown argument $1" >&2; usage ;;
  esac
done
[ -n "$host" ] && [ -n "$freq" ] || usage
case "$mode" in
  usb) lo=300 hi=2700 ;;
  lsb) lo=-2700 hi=-300 ;;
  cw) lo=300 hi=700 ;;
  *) echo "kiwi-listen: --mode usb, lsb or cw" >&2; exit 2 ;;
esac
if ! [[ "$seconds" =~ ^[0-9]+$ ]] || [ "$seconds" -lt 1 ] || [ "$seconds" -gt 1800 ]; then
  echo "kiwi-listen: --seconds 1..1800" >&2; exit 2
fi

kc=${KIWICLIENT:-}
[ -f "$kc/kiwirecorder.py" ] || { echo "kiwi-listen: set KIWICLIENT to a kiwiclient checkout (git clone https://github.com/jks-prv/kiwiclient)" >&2; exit 2; }
morse=${MORSE:-}
if [ -z "$morse" ]; then
  if command -v morse >/dev/null; then morse=morse; else morse="$repo/target/release/morse"; fi
fi

# kiwirecorder imports its bundled libsamplerate wrapper first; the library
# shipped there does not load everywhere (e.g. arm64 macOS). Native-rate
# output needs no resampling, so hide the module and kiwirecorder falls back.
kiwi() {
  python3 -c 'import os, runpy, sys
sys.modules["samplerate"] = None
sys.argv = sys.argv[1:]
sys.path.insert(0, os.path.dirname(os.path.abspath(sys.argv[0])))
runpy.run_path(sys.argv[0], run_name="__main__")' \
    "$kc/kiwirecorder.py" -s "$host" -p "$port" -f "$freq" -m "$mode" -L "$lo" -H "$hi" \
    --nc --nc-wav --tlimit "$seconds" --connect-retries 1 --busy-retries 1 -u morse-rs --log warn
}

now=$(date -u +%Y%m%dT%H%M%SZ)
start="${now:0:4}-${now:4:2}-${now:6:2}T${now:9:2}:${now:11:2}:${now:13:2}Z"
echo "kiwi-listen: $host:$port $freq kHz $mode for $seconds s" >&2
if [ -z "$record" ]; then
  kiwi | "$morse" stream "$@" -
  exit
fi

mkdir -p "$record"
id="$now-$freq-$mode"
wav="$record/$id.wav"
kiwi | tee "$wav" | "$morse" stream "$@" -

# The streamed WAV header has placeholder sizes; write the real ones, then the
# sidecar. Drop the clip when it holds no audio.
python3 - "$wav" "$record/$id.json" "$id" "$host:$port" "$start" "$freq" "$mode" "$lo" "$hi" <<'PY'
import json, os, struct, sys
wav, meta, cid, url, start, freq, mode, lo, hi = sys.argv[1:]
size = os.path.getsize(wav)
with open(wav, "r+b") as f:
    head = f.read(44)
    if size <= 44 or head[:4] != b"RIFF" or head[36:40] != b"data":
        f.close(); os.remove(wav)
        sys.exit("kiwi-listen: no audio received, nothing kept")
    sr, = struct.unpack("<I", head[24:28])
    data = (size - 44) // 2 * 2
    f.seek(4); f.write(struct.pack("<I", 36 + data))
    f.seek(40); f.write(struct.pack("<I", data))
    f.truncate(44 + data)
    f.seek(44); pcm = f.read()
if not any(pcm):
    os.remove(wav)
    sys.exit("kiwi-listen: only silence received, nothing kept")
m = {"id": cid, "source": "kiwisdr", "url": "http://" + url, "start_utc": start, "dial_khz": float(freq),
     "mode": mode.upper(), "filter_khz": [int(lo) / 1000, int(hi) / 1000], "seconds": data / 2 / sr, "sr": sr,
     "note": "kiwirecorder.py --nc-wav audio; start_utc is when the connection was opened (a few seconds early); tone = RF - dial for USB/CW, dial - RF for LSB."}
with open(meta, "w") as f:
    json.dump(m, f, indent=1); f.write("\n")
print(f"kiwi-listen: kept {wav} ({m['seconds']:.1f} s) and {os.path.basename(meta)}", file=sys.stderr)
PY
