# Third-party code in compat/

None. Every file in compat/ is written for Anathema from the documented semantics of the Linux kernel API
(MIT, see each file's SPDX line); no Linux source was copied, paraphrased or consulted, and nothing was ported
from FreeBSD's LinuxKPI yet.

If a file is ported later (only from BSD-licensed sources such as FreeBSD sys/compat/linuxkpi, after checking that
file's own licence header), keep its notice and add a row here:

| File | Origin (URL + commit) | Licence |
|---|---|---|
