#!/usr/bin/env bash
# Export the project's gopass secrets to ONE symmetric-encrypted file, to move
# them to another machine (tools/secrets-import.sh there). Values are read
# with `gopass cat` (exact, multi-line) and never written in clear.
#   tools/secrets-export.sh <out.json.gpg>      (passphrase asked by gpg,
#   or WGD_EXPORT_PASSPHRASE in the environment)
# Entries: wagudesk/** and the westixy/* entries named in wagudesk.toml.
set -euo pipefail
out=${1:?output file (.json.gpg)}
[ -e "$out" ] && { echo "$out exists" >&2; exit 1; }
here=$(cd "$(dirname "$0")/.." && pwd)
extra=$(sed -nE 's/^(token_gopass|api_key_gopass) *= *"([^"]+)".*/\2/p' "$here/wagudesk.toml")
prefix=$(sed -nE '/^\[gopass\]/,/^\[/ s/^prefix *= *"([^"]+)".*/\1/p' "$here/wagudesk.toml")
paths=$( { gopass ls --flat | grep -E "^${prefix}/" || true; printf '%s\n' $extra; } | sort -u)
umask 077
python3 - "$out" $paths <<'PY'
import json, os, subprocess, sys
out, paths = sys.argv[1], sys.argv[2:]
# stdin MUST be /dev/null: with a non-terminal stdin, `gopass cat` WRITES
# stdin into the secret (it emptied every entry once).
data = {p: subprocess.run(["gopass", "cat", p], check=True, capture_output=True, stdin=subprocess.DEVNULL).stdout.decode() for p in paths}
empty = [p for p, v in data.items() if not v]
if empty:
    sys.exit(f"refusing to export empty secrets: {empty}")
blob = json.dumps({"format": "wagudesk-secrets/1", "secrets": data}).encode()
cmd = ["gpg", "--batch", "--yes", "--symmetric", "--cipher-algo", "AES256", "--output", out]
pp = os.environ.get("WGD_EXPORT_PASSPHRASE")
if pp is not None:
    r, w = os.pipe()
    os.write(w, pp.encode()); os.close(w)
    cmd[1:1] = ["--pinentry-mode", "loopback", "--passphrase-fd", str(r)]
    subprocess.run(cmd, input=blob, check=True, pass_fds=(r,))
else:
    cmd.remove("--batch")
    subprocess.run(cmd, input=blob, check=True)
print(f"{len(data)} secrets -> {out}")
for p in sorted(data):
    print(f"  {p}")
PY
