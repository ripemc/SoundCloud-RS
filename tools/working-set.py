"""Windows x64. Classify resident pages without reading process contents."""
import collections
import csv
import ctypes as c
import os
import sys

kernel = c.WinDLL("kernel32", use_last_error=True)
psapi = c.WinDLL("psapi", use_last_error=True)
kernel.OpenProcess.restype = c.c_void_p
proc = c.c_void_p(kernel.OpenProcess(0x410, False, int(sys.argv[1])))
if not proc:
    raise c.WinError(c.get_last_error())
pages = (c.c_uint64 * (1024 * 1024))()
if not psapi.QueryWorkingSet(proc, pages, c.sizeof(pages)):
    raise c.WinError(c.get_last_error())
info = (c.c_uint64 * 6)()
path = c.create_unicode_buffer(1024)
end = 0
total, private, ranges = (collections.Counter() for _ in range(3))
shared = collections.Counter()
for entry in sorted(pages[1:pages[0]+1]):
    address = entry & ~4095
    if address >= end:
        ptr = c.c_void_p(address)
        if not kernel.VirtualQueryEx(proc, ptr, info, c.sizeof(info)):
            continue
        end = info[0] + info[3]
        kind = info[5] & 0xffffffff
        label = "private regions"
        if kind != 0x20000:
            label = "mapped"
            if psapi.GetMappedFileNameW(proc, ptr, path, len(path)):
                label = os.path.basename(path.value).lower()
    total[label] += 4
    if not entry & 256:
        private[label] += 4
    elif (entry >> 5) & 7 > 1:
        shared[label] += 4
    if label == "private regions":
        ranges[info[1]] += 4
# Walk virtual regions separately. Zero resident bytes do not imply that
# the allocation is unused, or that its commit charge can be reclaimed.
committed = collections.Counter()
addr = 0
while kernel.VirtualQueryEx(proc, c.c_void_p(addr), info, c.sizeof(info)):
    base, region, _, size, state, kind = info
    if state & 0x1000 and kind & 0xffffffff == 0x20000:
        committed[region] += size // 1024
    addr = base + size
kernel.CloseHandle(proc)
if len(sys.argv) == 3:
    # PSAPI_WORKING_SET_BLOCK: Shared bit denotes shareable pages.
    # ShareCount > 1 means they were resident in multiple processes.
    with open(sys.argv[2], "w", newline="", encoding="utf-8") as output:
        writer = csv.writer(output, lineterminator="\n")
        writer.writerow(["module", "totalKiB", "privateKiB", "shareableSoloKiB", "sharedKiB"])
        for label, size in total.most_common():
            writer.writerow([label, size, private[label],
                             size - private[label] - shared[label], shared[label]])
print("WS_KiB Private_KiB Module")
for label, size in total.most_common(18):
    print(size, private[label], label)
print(sum(total.values()), sum(private.values()), "total")
print("Largest private allocations by resident KiB", sorted(ranges.values(), reverse=True)[:20])
print("Largest private regions (commit KiB, resident KiB)", [(size, ranges[base]) for base, size in committed.most_common(10)])
