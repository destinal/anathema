"""Find the InstallAssistant.pkg for BUILD in Apple's public catalog; print url, size, integrity url as JSON."""
import gzip, json, plistlib, re, sys, urllib.request
CAT = ('https://swscan.apple.com/content/catalogs/others/index-27-26-15-14-13-12-10.16-10.15-10.14-10.13-10.12-'
       '10.11-10.10-10.9-mountainlion-lion-snowleopard-leopard.merged-1.sucatalog.gz')
def get(u):
    return urllib.request.urlopen(urllib.request.Request(u, headers={'User-Agent': 'stream-poc/0.1'}), timeout=60).read()
build = sys.argv[1]
raw = get(CAT)
cat = plistlib.loads(gzip.decompress(raw) if raw[:2] == b'\x1f\x8b' else raw)
for pid, p in reversed(list(cat['Products'].items())):
    pk = [x for x in p.get('Packages', []) if x.get('URL', '').endswith('/InstallAssistant.pkg')]
    d = p.get('Distributions', {}).get('English')
    if not pk or not d:
        continue
    t = get(d).decode('utf-8', 'replace')
    m = re.search(r'<key>BUILD</key>\s*<string>([^<]+)</string>', t)
    if m and m.group(1) == build:
        out = {'product': pid, 'url': pk[0]['URL'], 'size': pk[0].get('Size'), 'integrity': pk[0].get('IntegrityDataURL'),
               'packages': [{'url': x['URL'], 'size': x.get('Size')} for x in p['Packages']]}
        print(json.dumps(out, indent=1)); break
else:
    sys.exit('not found')
