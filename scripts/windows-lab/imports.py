"""Windows 的執行檔要哪些 DLL 才跑得起來（讀它的匯入表），其中不能有 C 執行期：剛裝好的 Windows 沒有 VCRUNTIME140.dll，執行檔就一聲不響地結束。
用法：python imports.py <exe>…（哪裡都能跑，只用標準函式庫）。結束碼 1 = 有一個要那種 DLL。規則在 .cargo/config.toml。

Which DLLs a Windows executable needs to start (read from its import tables), none of which may be the C runtime: a freshly
installed Windows has no VCRUNTIME140.dll, and the program ends without a word. Usage: python imports.py <exe>… (runs anywhere,
the standard library only). Exit code 1 = one of them needs such a DLL. The rule is in .cargo/config.toml."""

import struct
import sys

# 不是每台 Windows 都有的：Visual C++ 的執行期。`api-ms-win-crt-*` / `ucrtbase` 是 Windows 10 起內建的，但靜態連結之後也不該出現，
# 出現就表示設定沒生效。/ What not every Windows has: the Visual C++ runtime. `api-ms-win-crt-*` / `ucrtbase` come with Windows since 10,
# yet linked statically they should be gone too: one of them here means the setting did not take.
NOT_THERE = ("vcruntime", "msvcp", "msvcr", "concrt", "vcomp", "api-ms-win-crt-", "ucrtbase")


def imports(data):
    """匯入表與延遲載入表裡的 DLL 名稱。/ The DLL names of the import table and of the delay-load table."""
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    assert data[pe : pe + 4] == b"PE\0\0", "not a Windows executable"
    sections, optional_size = struct.unpack_from("<H", data, pe + 6)[0], struct.unpack_from("<H", data, pe + 20)[0]
    optional = pe + 24
    plus = struct.unpack_from("<H", data, optional)[0] == 0x20B
    directories = optional + (112 if plus else 96)
    there = struct.unpack_from("<I", data, directories - 4)[0]  # 檔案裡實際有幾個目錄 / how many directories the file really has
    table = optional + optional_size
    spans = [struct.unpack_from("<IIII", data, table + 40 * i + 8) for i in range(sections)]  # (virtual size, rva, raw size, raw offset)

    def at(rva):
        for size, start, raw_size, raw in spans:
            if start <= rva < start + max(size, raw_size):
                return raw + rva - start
        raise AssertionError(f"no section holds {rva:#x}")

    def name(rva):
        begin = at(rva)
        return data[begin : data.index(b"\0", begin)].decode("ascii", "replace")

    found = []
    # (哪一個目錄, 一筆多大, 名稱在第幾個位元組) / (which directory, the size of an entry, where its name is)
    for index, size, where in ((1, 20, 12), (13, 32, 4)):
        rva, length = struct.unpack_from("<II", data, directories + 8 * index) if index < there else (0, 0)
        entry = at(rva) if rva and length else None
        while entry is not None and any(data[entry : entry + size]):
            found.append(name(struct.unpack_from("<I", data, entry + where)[0]))
            entry += size
    return found


def main():
    wrong = 0
    for path in sys.argv[1:]:
        with open(path, "rb") as f:
            needs = imports(f.read())
        missing = [dll for dll in needs if dll.lower().startswith(NOT_THERE)]
        wrong += bool(missing)
        print(f"{path}: {', '.join(needs)}" + (f"\n  NOT ON EVERY WINDOWS: {', '.join(missing)}" if missing else ""))
    sys.exit(1 if wrong else 0)


if __name__ == "__main__":
    main()
