#!/usr/bin/env bash
# Import a file made by tools/secrets-export.sh into this machine's gopass
# (overwrites existing entries of the same name). gpg asks the passphrase,
# or WGD_EXPORT_PASSPHRASE. Values go to `gopass insert -f` on stdin.
#   tools/secrets-import.sh <in.json.gpg>
set -euo pipefail
in=${1:?input file (.json.gpg)}
python3 - "$in" <<'PY'
import json, os, subprocess, sys
src = sys.argv[1]
cmd = ["gpg", "--quiet", "--decrypt", src]
pp = os.environ.get("WGD_EXPORT_PASSPHRASE")
if pp is not None:
    r, w = os.pipe()
    os.write(w, pp.encode()); os.close(w)
    cmd[1:1] = ["--batch", "--pinentry-mode", "loopback", "--passphrase-fd", str(r)]
    blob = subprocess.run(cmd, check=True, capture_output=True, pass_fds=(r,)).stdout
else:
    blob = subprocess.run(cmd, check=True, capture_output=True).stdout
doc = json.loads(blob)
assert doc.get("format") == "wagudesk-secrets/1", "not a wagudesk secrets export"
for path, value in sorted(doc["secrets"].items()):
    subprocess.run(["gopass", "insert", "-f", path], input=value.encode(), check=True, capture_output=True)
    print(f"  imported {path}")
print(f"{len(doc['secrets'])} secrets imported")
PY
