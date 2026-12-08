"""Extract the base64 tar.gz that the lane workflow prints between =====BEGIN RESULTS N===== and =====END RESULTS=====."""
import re, sys, base64, io, tarfile
log, dest = sys.argv[1], sys.argv[2]
lines = open(log, errors="ignore").read().splitlines()
strip = lambda l: l.split(" ", 1)[1] if re.match(r"^\d{4}-\d\d-\d\dT", l) else l
i = max(k for k, l in enumerate(lines) if re.search(r"^=====BEGIN RESULTS \d+=====$", strip(l)))
j = next(k for k in range(i, len(lines)) if strip(lines[k]).startswith("=====END RESULTS"))
raw = base64.b64decode("".join(strip(l).strip() for l in lines[i + 1:j]))
n = int(re.search(r"(\d+)", strip(lines[i])).group(1))
assert len(raw) == n, (len(raw), n)
tf = tarfile.open(fileobj=io.BytesIO(raw)); tf.extractall(dest)
print(dest, len(raw), "bytes:", ", ".join(tf.getnames()))
