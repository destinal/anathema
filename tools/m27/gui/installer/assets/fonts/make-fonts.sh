#!/bin/sh
# Rebuilds the font files in this folder: Inter 4.1 (SIL Open Font License 1.1, see OFL.txt), cut down to the
# scripts the installer can show. Needs curl, unzip and fonttools (pyftsubset).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -sSL -o "$tmp/inter.zip" https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip
echo "9883fdd4a49d4fb66bd8177ba6625ef9a64aa45899767dde3d36aa425756b11e  $tmp/inter.zip" | sha256sum -c -
unzip -q "$tmp/inter.zip" -d "$tmp/inter"
# Latin, Latin-1, Latin Extended-A/B, Greek, Cyrillic, punctuation, currency, arrows, a few maths signs
ranges="U+0020-007E,U+00A0-024F,U+0370-03FF,U+0400-045F,U+2000-206F,U+20A0-20BF,U+2190-2199,U+2212,U+2260,U+2264,U+2265,U+2026,U+2022,U+00D7"
for f in Inter-Regular Inter-Medium Inter-SemiBold InterDisplay-SemiBold; do
	pyftsubset "$tmp/inter/extras/ttf/$f.ttf" --unicodes="$ranges" --layout-features='kern,liga,calt,tnum,case,ss01,cv11' \
		--no-hinting --desubroutinize --output-file="$here/$f.ttf"
done
cp "$tmp/inter/LICENSE.txt" "$here/OFL.txt"
ls -l "$here"
