#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# One time: python-matter-server (Apache-2.0) in a venv under LAB/matter. Needs uv (or python3.12 + pip) and bwrap.
set -euo pipefail
LAB=${XHV_LAB:-$HOME/xhv-lab}
D=$LAB/matter
mkdir -p "$D"
if command -v uv >/dev/null; then
	uv venv -q -p 3.12 "$D/venv"
	VIRTUAL_ENV=$D/venv uv pip install -q "python-matter-server[server]"
else
	python3.12 -m venv "$D/venv"
	"$D/venv/bin/pip" install -q "python-matter-server[server]"
fi
command -v bwrap >/dev/null || echo "note: install bubblewrap (bwrap); the server runs inside it"
echo "installed in $D"
